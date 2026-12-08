//! Runtime `use:<action>` directive handle (`DirectiveContext` / `ElementHandle`),
//! reactive option update dispatch, pointer capture helpers, and unmount cleanup.

use crate::view_tree::{NodeId, PointerEvent, ViewTree, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_signals::{untracked, Computed, Effect, Resource, Scope, Signal};
use krui_ui_types::{DirectiveControl, IntoDirectiveControl, InvokeBareDirective};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Lightweight host-element handle passed into `use:<action>` directive functions.
#[derive(Clone)]
pub struct DirectiveContext {
    tree_weak: Weak<RefCell<ViewTreeInner>>,
    node_id: NodeId,
    directive_scope: Scope,
    transform_override: Rc<Cell<Option<(f32, f32, f32)>>>,
    reapplier_installed: Rc<Cell<bool>>,
}

/// Alias matching [`DirectiveContext`] ergonomics when authoring custom element actions.
pub type ElementHandle = DirectiveContext;

/// Autoref probe unwrapping reactive `Signal`/`Computed`/`Resource` options or cloning plain values.
pub struct DirectiveArgProbe<'a, T: ?Sized>(pub &'a T);

impl<T: Clone + 'static> DirectiveArgProbe<'_, Signal<T>> {
    /// Reads and tracks `Signal<T>` inside reactive `use:*` directive bindings.
    #[inline]
    pub fn eval_directive_arg(&self) -> T {
        self.0.get()
    }
}

impl<T: Clone + 'static> DirectiveArgProbe<'_, Computed<T>> {
    /// Reads and tracks `Computed<T>` inside reactive `use:*` directive bindings.
    #[inline]
    pub fn eval_directive_arg(&self) -> T {
        self.0.get()
    }
}

impl<T: Clone + 'static> DirectiveArgProbe<'_, Resource<T>> {
    /// Reads and tracks `Resource<T>` inside reactive `use:*` directive bindings.
    #[inline]
    pub fn eval_directive_arg(&self) -> Option<T> {
        self.0.get()
    }
}

/// Fallback trait cloning plain (non-signal) directive option values.
pub trait FallbackDirectiveArg<T> {
    /// Clones a plain directive option value.
    fn eval_directive_arg(&self) -> T;
}

impl<T: Clone> FallbackDirectiveArg<T> for DirectiveArgProbe<'_, T> {
    #[inline]
    fn eval_directive_arg(&self) -> T {
        self.0.clone()
    }
}

impl DirectiveContext {
    /// Returns the generational [`NodeId`] (`ViewId`) of the element carrying this directive.
    #[must_use]
    pub const fn node_id(&self) -> NodeId {
        self.node_id
    }

    /// Returns the host element [`NodeId`] (`view_id` alias).
    #[must_use]
    pub const fn view_id(&self) -> NodeId {
        self.node_id
    }

    fn with_tree(&self, f: impl FnOnce(&mut ViewTree)) {
        if let Some(rc) = self.tree_weak.upgrade() {
            let mut tree = ViewTree { inner: rc };
            f(&mut tree);
        }
    }

    /// Queries the host element's latest computed Taffy layout rectangle, if live.
    #[must_use]
    pub fn layout_rect(&self) -> Option<LayoutRect> {
        let rc = self.tree_weak.upgrade()?;
        let tree = ViewTree { inner: rc };
        tree.node_layout(self.node_id)
    }

    /// Queries the host element's effective composited paint style (if live).
    #[must_use]
    pub fn effective_paint(&self) -> Option<krui_style::PaintStyle> {
        let rc = self.tree_weak.upgrade()?;
        let tree = ViewTree { inner: rc };
        tree.node_effective_paint(self.node_id)
    }

    /// Binds a `pointerdown` listener onto this directive's host element.
    pub fn on_pointer_down(&self, handler: impl Fn(PointerEvent) + 'static) {
        self.with_tree(|tree| tree.set_on_pointer_down_event(self.node_id, handler));
    }

    /// Binds a `pointermove` listener onto this directive's host element.
    pub fn on_pointer_move(&self, handler: impl Fn(PointerEvent) + 'static) {
        self.with_tree(|tree| tree.set_on_pointer_move_event(self.node_id, handler));
    }

    /// Binds a `pointerup` listener onto this directive's host element.
    pub fn on_pointer_up(&self, handler: impl Fn(PointerEvent) + 'static) {
        self.with_tree(|tree| tree.set_on_pointer_up_event(self.node_id, handler));
    }

    /// Acquires pointer capture for this host element so pointer-move/up events route directly to it.
    pub fn set_pointer_capture(&self) -> bool {
        let Some(rc) = self.tree_weak.upgrade() else {
            return false;
        };
        let mut tree = ViewTree { inner: rc };
        tree.set_node_pointer_capture(self.node_id)
    }

    /// Releases pointer capture if currently held by this host element.
    pub fn release_pointer_capture(&self) -> bool {
        let Some(rc) = self.tree_weak.upgrade() else {
            return false;
        };
        let mut tree = ViewTree { inner: rc };
        tree.release_node_pointer_capture(self.node_id)
    }

    /// Applies an inline CSS declaration string onto this host element.
    pub fn set_inline_style(&self, css: &str) {
        self.with_tree(|tree| tree.set_inline_style(self.node_id, css));
    }

    /// Injects a compositor fast-path `translate3d(x, y, z)` offset onto this element with 0 relayouts.
    pub fn set_translate3d(&self, x: f32, y: f32, z: f32) {
        if !(x.is_finite() && y.is_finite() && z.is_finite()) {
            return;
        }
        let Some(rc) = self.tree_weak.upgrade() else {
            return;
        };
        self.transform_override.set(Some((x, y, z)));
        let mut inner = rc.borrow_mut();
        if !self.reapplier_installed.get() && inner.node(self.node_id).is_some() {
            let slot = Rc::clone(&self.transform_override);
            let reapplier: Rc<dyn Fn(&mut krui_style::PaintStyle)> = Rc::new(move |paint| {
                if let Some((ox, oy, oz)) = slot.get() {
                    paint.transform.translate_x = ox;
                    paint.transform.translate_y = oy;
                    paint.transform.translate_z = oz;
                }
            });
            inner
                .dom
                .sparse_mut()
                .paint_slot_reappliers
                .entry(self.node_id)
                .or_default()
                .push(Rc::clone(&reapplier));
            let tree_cleanup = Weak::clone(&self.tree_weak);
            let nid_cleanup = self.node_id;
            self.directive_scope.on_cleanup(move || {
                let Some(tree_rc) = tree_cleanup.upgrade() else {
                    return;
                };
                let Ok(mut tree_inner) = tree_rc.try_borrow_mut() else {
                    return;
                };
                let map = &mut tree_inner.dom.sparse_mut().paint_slot_reappliers;
                let Some(list) = map.get_mut(&nid_cleanup) else {
                    return;
                };
                list.retain(|entry| !Rc::ptr_eq(entry, &reapplier));
                if list.is_empty() {
                    map.remove(&nid_cleanup);
                }
            });
            self.reapplier_installed.set(true);
        }
        if let Some(node) = inner.node_mut(self.node_id) {
            node.style.paint.transform.translate_x = x;
            node.style.paint.transform.translate_y = y;
            node.style.paint.transform.translate_z = z;
        } else {
            return;
        }
        inner.mark_unbounded_visual_upward(self.node_id);
        inner.mark_node_paint_only_dirty(self.node_id);
    }

    /// Clears any transform override set via [`Self::set_translate3d`] and marks for restyle/repaint.
    pub fn clear_transform_override(&self) {
        self.transform_override.set(None);
        let Some(rc) = self.tree_weak.upgrade() else {
            return;
        };
        let mut inner = rc.borrow_mut();
        if let Some(node) = inner.node_mut(self.node_id) {
            node.style.paint.transform.translate_x = 0.0;
            node.style.paint.transform.translate_y = 0.0;
            node.style.paint.transform.translate_z = 0.0;
            inner.mark_node_paint_only_dirty(self.node_id);
            inner.mark_restyle_pending();
            inner.style.mark_stylo_dirty();
        }
    }

    /// Toggles `class_name` on this host element and notifies Stylo cascade restyling.
    pub fn set_class(&self, class_name: &str, enabled: bool) {
        if class_name.is_empty() {
            return;
        }
        let Some(rc) = self.tree_weak.upgrade() else {
            return;
        };
        let mut inner = rc.borrow_mut();
        if inner.node(self.node_id).is_none() {
            return;
        }
        let mut next_classes = inner
            .dom
            .sparse()
            .classes
            .get(&self.node_id)
            .cloned()
            .unwrap_or_default();
        if enabled {
            if !next_classes.iter().any(|c| c == class_name) {
                next_classes.push(class_name.to_string());
            }
        } else {
            next_classes.retain(|c| c != class_name);
        }
        let refs: Vec<&str> = next_classes.iter().map(String::as_str).collect();
        crate::view_tree::sync::set_element_classes_inner(&mut inner, self.node_id, &refs);
    }

    /// Registers a one-shot cleanup callback run when this directive unmounts or re-runs on update.
    pub fn on_cleanup(&self, f: impl FnOnce() + 'static) {
        self.directive_scope.on_cleanup(f);
    }
}

struct ActiveDirectiveEntry<T: 'static> {
    instance_scope: Scope,
    control: DirectiveControl<T>,
}

fn new_directive_context(
    tree_weak: &Weak<RefCell<ViewTreeInner>>,
    node_id: NodeId,
    directive_scope: Scope,
) -> DirectiveContext {
    DirectiveContext {
        tree_weak: Weak::clone(tree_weak),
        node_id,
        directive_scope,
        transform_override: Rc::new(Cell::new(None)),
        reapplier_installed: Rc::new(Cell::new(false)),
    }
}

fn register_capture_release_on_cleanup(
    scope: Scope,
    tree_weak: Weak<RefCell<ViewTreeInner>>,
    node_id: NodeId,
) {
    scope.on_cleanup(move || {
        if let Some(rc) = tree_weak.upgrade() {
            let mut tree = ViewTree { inner: rc };
            let _ = tree.release_node_pointer_capture(node_id);
        }
    });
}

impl ViewTree {
    /// Marks `node_id` as participating in keyed `<for>` FLIP reorder animations.
    pub fn set_node_animate_flip(&mut self, node_id: NodeId, enabled: bool) {
        let mut inner = self.inner.borrow_mut();
        if let Some(node) = inner.node_mut(node_id) {
            node.set_animate_flip(enabled);
        }
    }

    /// Acquires pointer capture for `node_id` if alive.
    pub fn set_node_pointer_capture(&mut self, node_id: NodeId) -> bool {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_none() {
            return false;
        }
        inner.interaction.set_pointer_capture(Some(node_id));
        inner.interaction.set_pointer_inside_captured(true);
        true
    }

    /// Releases pointer capture if currently held by `node_id`.
    pub fn release_node_pointer_capture(&mut self, node_id: NodeId) -> bool {
        let mut inner = self.inner.borrow_mut();
        if inner.interaction.pointer_capture() != Some(node_id) {
            return false;
        }
        inner.interaction.clear_pointer_capture_state();
        true
    }

    /// Attaches a bare `use:<action>` directive (without `={expr}`) onto `node_id`.
    pub fn attach_bare_directive<F, M>(&mut self, node_id: NodeId, mut action: F)
    where
        F: InvokeBareDirective<DirectiveContext, M> + 'static,
    {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let dir_scope = Scope::new();
        self.inner
            .borrow_mut()
            .dom
            .push_directive_scope(node_id, dir_scope);
        let tree_weak = Rc::downgrade(&self.inner);
        let ctx = new_directive_context(&tree_weak, node_id, dir_scope);
        let control = dir_scope.run(|| action.invoke_bare(ctx));
        let control_cell = RefCell::new(Some(control));
        dir_scope.on_cleanup(move || {
            if let Some(ctrl) = control_cell.borrow_mut().take() {
                ctrl.destroy();
            }
        });
        register_capture_release_on_cleanup(dir_scope, tree_weak, node_id);
    }

    /// Attaches a parameterized `use:<action>={expr}` directive onto `node_id`, re-running or calling
    /// `DirectiveControl::on_update` whenever `opts_fn()` updates reactively.
    pub fn attach_directive<T, OptsFn, F, R>(&mut self, node_id: NodeId, opts_fn: OptsFn, action: F)
    where
        T: 'static,
        OptsFn: Fn() -> T + 'static,
        F: FnMut(DirectiveContext, T) -> R + 'static,
        R: IntoDirectiveControl<T> + 'static,
    {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let owner_scope = Scope::new();
        self.inner
            .borrow_mut()
            .dom
            .push_directive_scope(node_id, owner_scope);
        let tree_weak = Rc::downgrade(&self.inner);
        let active: Rc<RefCell<Option<ActiveDirectiveEntry<T>>>> = Rc::new(RefCell::new(None));
        let action_cell = Rc::new(RefCell::new(action));

        let active_cleanup = Rc::clone(&active);
        owner_scope.on_cleanup(move || {
            if let Some(prev) = active_cleanup.borrow_mut().take() {
                prev.control.destroy();
                prev.instance_scope.dispose();
            }
        });
        register_capture_release_on_cleanup(owner_scope, Weak::clone(&tree_weak), node_id);

        let effect = owner_scope.run(|| {
            Effect::new(move || {
                let next_opts = opts_fn();
                untracked(|| {
                    update_or_remount_directive(
                        owner_scope,
                        &tree_weak,
                        node_id,
                        &active,
                        &action_cell,
                        next_opts,
                    );
                });
            })
        });
        self.inner.borrow_mut().push_effect(node_id, effect);
    }
}

fn update_or_remount_directive<T, F, R>(
    owner_scope: Scope,
    tree_weak: &Weak<RefCell<ViewTreeInner>>,
    node_id: NodeId,
    active: &Rc<RefCell<Option<ActiveDirectiveEntry<T>>>>,
    action: &Rc<RefCell<F>>,
    next_opts: T,
) where
    T: 'static,
    F: FnMut(DirectiveContext, T) -> R + 'static,
    R: IntoDirectiveControl<T> + 'static,
{
    let existing = active.try_borrow_mut().ok().and_then(|mut g| g.take());
    if let Some(mut entry) = existing {
        if entry.control.has_update() {
            entry.control.call_update(next_opts);
            if krui_signals::is_scope_alive(owner_scope.id()) {
                if let Ok(mut g) = active.try_borrow_mut() {
                    *g = Some(entry);
                    return;
                }
            }
            entry.control.destroy();
            entry.instance_scope.dispose();
            return;
        }
        entry.control.destroy();
        entry.instance_scope.dispose();
    }
    if !krui_signals::is_scope_alive(owner_scope.id()) {
        return;
    }
    let instance_scope = owner_scope.run(Scope::new);
    let ctx = new_directive_context(tree_weak, node_id, instance_scope);
    let Ok(mut action_ref) = action.try_borrow_mut() else {
        instance_scope.dispose();
        return;
    };
    let control = instance_scope.run(|| (*action_ref)(ctx, next_opts).into_directive_control());
    drop(action_ref);
    if krui_signals::is_scope_alive(owner_scope.id()) {
        if let Ok(mut g) = active.try_borrow_mut() {
            *g = Some(ActiveDirectiveEntry {
                instance_scope,
                control,
            });
            return;
        }
    }
    control.destroy();
    instance_scope.dispose();
}
