//! `requestAnimationFrame`-coalesced `<canvas>` redraw scheduler for `krui-web`.

use crate::backend::DomNodeId;
use crate::tree::WebDomTree;
use krui_ui_types::{CanvasContext2D, CanvasRedrawMode};
use std::rc::Rc;

impl WebDomTree {
    pub(crate) fn redraw_canvas_tracked(&self, id: DomNodeId) {
        if self.has_pending_dom_batch() {
            let _ = self.flush_dom_batch();
        }
        let (draw, size, token_gen) = {
            let mut guard = self.inner.borrow_mut();
            let size = guard.backend.canvas_logical_size(id);
            let Some(meta) = guard.nodes.get_mut(&id) else {
                return;
            };
            let token_gen = match &meta.canvas.mode {
                CanvasRedrawMode::Token(tok) => Some(tok.generation()),
                CanvasRedrawMode::Reactive | CanvasRedrawMode::PerFrame => None,
            };
            meta.canvas.dirty = false;
            let Some(draw) = meta.canvas.draw.clone() else {
                return;
            };
            (draw, size, token_gen)
        };
        let mut ctx = CanvasContext2D::with_size(size.width, size.height);
        draw.draw(&mut ctx, size);
        {
            let mut guard = self.inner.borrow_mut();
            let Some(meta) = guard.nodes.get_mut(&id) else {
                return;
            };
            if let Some(g) = token_gen {
                meta.canvas.last_token_gen = g;
            }
        }
        if self.has_pending_dom_batch() {
            let _ = self.flush_dom_batch();
        }
        self.run_backend_unborrowed(|backend| {
            backend.submit_canvas_commands(id, size, ctx.commands());
        });
    }

    /// Marks a bound `<canvas>` node dirty and schedules a coalesced browser `rAF` redraw.
    pub fn mark_canvas_dirty(&self, id: DomNodeId) {
        #[cfg(target_arch = "wasm32")]
        if is_browser_backend(self) {
            let weak = Rc::downgrade(&self.inner);
            wasm_raf::schedule_node_dirty(&weak, id);
            return;
        }
        let should_redraw_now = {
            let mut guard = self.inner.borrow_mut();
            if let Some(meta) = guard.nodes.get_mut(&id) {
                meta.canvas.dirty = true;
                !guard.backend.has_pending_batch()
            } else {
                false
            }
        };
        if should_redraw_now {
            self.redraw_canvas_tracked(id);
        }
    }

    /// Redraws every dirty `<canvas>` node synchronously for single-`rAF` lockstep frames.
    /// Returns `true` when at least one live `PerFrame` canvas requires another `rAF` tick (`#12`).
    pub fn flush_dirty_canvases(&self) -> bool {
        let dirty_ids: Vec<DomNodeId> = self
            .inner
            .borrow()
            .nodes
            .iter()
            .filter_map(|(&id, m)| {
                let token_dirty = matches!(
                    &m.canvas.mode,
                    CanvasRedrawMode::Token(tok) if tok.generation() != m.canvas.last_token_gen
                );
                let per_frame = matches!(m.canvas.mode, CanvasRedrawMode::PerFrame);
                (m.canvas.draw.is_some() && (m.canvas.dirty || per_frame || token_dirty))
                    .then_some(id)
            })
            .collect();
        for id in dirty_ids {
            self.redraw_canvas_tracked(id);
        }
        self.inner
            .borrow()
            .nodes
            .values()
            .any(|m| m.canvas.draw.is_some() && matches!(m.canvas.mode, CanvasRedrawMode::PerFrame))
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_raf {
    use crate::backend::DomNodeId;
    use crate::tree::{WebDomInner, WebDomTree};
    use std::cell::{Cell, RefCell};
    use std::rc::Weak;
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    thread_local! {
        static RAF_PENDING: Cell<bool> = const { Cell::new(false) };
        static RAF_TREES: RefCell<Vec<Weak<RefCell<WebDomInner>>>> = const { RefCell::new(Vec::new()) };
        static RAF_CB: RefCell<Option<Closure<dyn FnMut()>>> = const { RefCell::new(None) };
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
        // [Domain Why]: Reuse the unified `web_launch` rAF loop when active so DOM flushes and
        // canvas redraws execute in strict lockstep within a single frame callback (`I11`).
        if crate::browser_launch::is_browser_raf_loop_active() {
            crate::browser_launch::schedule_browser_raf_turn();
            return;
        }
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
            if let Some(cb) = cell.as_ref()
                && win
                    .request_animation_frame(cb.as_ref().unchecked_ref())
                    .is_err()
            {
                RAF_PENDING.with(|p| p.set(false));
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
            let tree = WebDomTree { inner: rc };
            if tree.flush_dirty_canvases() {
                enqueue_raf(&w);
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn is_browser_backend(tree: &WebDomTree) -> bool {
    (crate::browser_launch::is_browser_raf_loop_active()
        || tree.inner.borrow().backend.as_any().is_some_and(|a| {
            a.downcast_ref::<crate::browser_backend::BrowserDomBackend>()
                .is_some()
                || a.downcast_ref::<crate::batched_backend::BatchedDomBackend<
                    crate::browser_backend::BrowserDomBackend,
                >>()
                .is_some()
        }))
        && web_sys::window().is_some()
}

/// Attaches ResizeObserver + VSync-coalesced (browser) or immediate (mock) canvas updates.
pub(crate) fn bind_canvas_observer(tree: &mut WebDomTree, id: DomNodeId, attach_observer: bool) {
    if attach_observer {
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
                    t.redraw_canvas_tracked(id);
                }),
            );
    }
    tree.mark_canvas_dirty(id);
}
