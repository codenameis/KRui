//! `requestAnimationFrame`-coalesced `<canvas>` redraw scheduler for `krui-web`.

use crate::backend::DomNodeId;
use crate::tree::WebDomTree;
use krui_signals::Effect;
use krui_ui_types::CanvasContext2D;
use std::rc::Rc;

impl WebDomTree {
    pub(crate) fn redraw_canvas_tracked(&self, id: DomNodeId) {
        let (draw, watcher, size) = {
            let mut guard = self.inner.borrow_mut();
            let size = guard.backend.canvas_logical_size(id);
            let Some(meta) = guard.nodes.get_mut(&id) else {
                return;
            };
            meta.canvas.dirty = false;
            let Some(draw) = meta.canvas.draw.clone() else {
                return;
            };
            (draw, meta.canvas.watcher, size)
        };
        let mut ctx = CanvasContext2D::with_size(size.width, size.height);
        match watcher {
            Some(w) => w.run_tracked(|| draw.draw(&mut ctx, size)),
            None => draw.draw(&mut ctx, size),
        }
        self.inner
            .borrow_mut()
            .backend
            .submit_canvas_commands(id, size, ctx.commands());
    }

    /// Redraws every dirty `<canvas>` node synchronously for single-`rAF` lockstep frames.
    pub fn flush_dirty_canvases(&self) {
        let dirty_ids: Vec<DomNodeId> = self
            .inner
            .borrow()
            .nodes
            .iter()
            .filter_map(|(&id, m)| (m.canvas.dirty && m.canvas.draw.is_some()).then_some(id))
            .collect();
        for id in dirty_ids {
            self.redraw_canvas_tracked(id);
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_raf {
    use crate::backend::DomNodeId;
    use crate::tree::{WebDomInner, WebDomTree};
    use krui_signals::Effect;
    use std::cell::{Cell, RefCell};
    use std::rc::{Rc, Weak};
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::JsCast;

    thread_local! {
        static RAF_PENDING: Cell<bool> = const { Cell::new(false) };
        static RAF_TREES: RefCell<Vec<Weak<RefCell<WebDomInner>>>> = const { RefCell::new(Vec::new()) };
        static RAF_CB: RefCell<Option<Closure<dyn FnMut()>>> = const { RefCell::new(None) };
    }

    pub(super) fn bind_browser_canvas(tree: &mut WebDomTree, id: DomNodeId) {
        let weak = Rc::downgrade(&tree.inner);
        let weak_dirty = Weak::clone(&weak);
        let watcher = Effect::new_deferred(move || {
            schedule_node_dirty(&weak_dirty, id);
        });
        let (prev_watcher, missing) = {
            let mut guard = tree.inner.borrow_mut();
            if let Some(meta) = guard.nodes.get_mut(&id) {
                meta.canvas.dirty = true;
                (meta.canvas.watcher.replace(watcher), None)
            } else {
                (None, Some(watcher))
            }
        };
        if let Some(old) = prev_watcher {
            old.dispose();
        }
        if let Some(unused) = missing {
            unused.dispose();
            return;
        }
        enqueue_raf(&weak);
    }

    pub(super) fn schedule_node_dirty(weak: &Weak<RefCell<WebDomInner>>, id: DomNodeId) {
        let exists = weak.upgrade().is_some_and(|rc| {
            let mut guard = rc.borrow_mut();
            if let Some(meta) = guard.nodes.get_mut(&id) {
                meta.canvas.dirty = true;
                true
            } else {
                false
            }
        });
        if exists {
            enqueue_raf(weak);
        }
    }

    fn enqueue_raf(weak: &Weak<RefCell<WebDomInner>>) {
        let Some(win) = web_sys::window() else {
            return;
        };
        RAF_TREES.with(|list| {
            let mut q = list.borrow_mut();
            if !q.iter().any(|existing| existing.ptr_eq(weak)) {
                q.push(Weak::clone(weak));
            }
        });
        let already = RAF_PENDING.with(|p| p.replace(true));
        if already {
            return;
        }
        RAF_CB.with(|slot| {
            let mut cell = slot.borrow_mut();
            if cell.is_none() {
                *cell = Some(Closure::wrap(
                    Box::new(flush_pending_raf_trees) as Box<dyn FnMut()>
                ));
            }
            if let Some(cb) = cell.as_ref() {
                if win
                    .request_animation_frame(cb.as_ref().unchecked_ref())
                    .is_err()
                {
                    RAF_PENDING.with(|p| p.set(false));
                }
            }
        });
    }

    fn flush_pending_raf_trees() {
        RAF_PENDING.with(|p| p.set(false));
        let trees = RAF_TREES.with(|list| std::mem::take(&mut *list.borrow_mut()));
        for w in trees {
            let Some(rc) = w.upgrade() else {
                continue;
            };
            let session = rc.borrow().session.clone();
            let tree = WebDomTree { inner: rc };
            session.enter(|| tree.flush_dirty_canvases());
        }
    }
}

fn is_browser_backend(tree: &WebDomTree) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        tree.inner
            .borrow()
            .backend
            .as_any()
            .and_then(|a| a.downcast_ref::<crate::browser_backend::BrowserDomBackend>())
            .is_some()
            && web_sys::window().is_some()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = tree;
        false
    }
}

/// Attaches ResizeObserver + VSync-coalesced (browser) or immediate (mock test) reactive canvas updates.
pub(crate) fn bind_reactive_canvas(tree: &mut WebDomTree, id: DomNodeId, attach_observer: bool) {
    if attach_observer {
        let session = tree.inner.borrow().session.clone();
        let weak = Rc::downgrade(&tree.inner);
        tree.inner
            .borrow_mut()
            .backend
            .attach_canvas_resize_observer(
                id,
                Rc::new(move || {
                    let Some(rc) = weak.upgrade() else {
                        return;
                    };
                    let t = WebDomTree { inner: rc };
                    session.enter(move || {
                        krui_signals::untracked(|| t.redraw_canvas_tracked(id));
                    });
                }),
            );
    }
    #[cfg(target_arch = "wasm32")]
    if is_browser_backend(tree) {
        wasm_raf::bind_browser_canvas(tree, id);
        return;
    }
    let _ = is_browser_backend(tree);
    let weak = Rc::downgrade(&tree.inner);
    let eff = Effect::new_deferred(move || {
        let Some(rc) = weak.upgrade() else {
            return;
        };
        let t = WebDomTree { inner: rc };
        if !t.has_node(id) {
            return;
        }
        t.request_canvas_redraw(id);
    });
    let (prev_watcher, missing) = {
        let mut guard = tree.inner.borrow_mut();
        if let Some(meta) = guard.nodes.get_mut(&id) {
            (meta.canvas.watcher.replace(eff), None)
        } else {
            (None, Some(eff))
        }
    };
    if let Some(old) = prev_watcher {
        old.dispose();
    }
    if let Some(unused) = missing {
        unused.dispose();
        return;
    }
    tree.request_canvas_redraw(id);
}
