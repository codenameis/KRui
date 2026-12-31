//! Viewport pointer button capture, `oncontextmenu`, `onwheel`, and OS pointer-lock dispatch.

mod dispatch;
pub(crate) use self::dispatch::find_pointer_move_handler_node;
use crate::view_tree::key_routing::{KeydownOutcome, Mods};
use crate::view_tree::style_bridge::world_geom::effective_node_world_matrix_and_rect;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
pub(crate) use krui_ui_reactive::{
    LongPressTarget, PinchTarget, PointerTarget, SwipeTarget, WheelTarget,
};
pub(crate) use krui_ui_types::{
    LongPressEvent, LongPressHandler, PinchEvent, PinchHandler, PointerButton, PointerEvent,
    PointerHandler, SwipeEvent, SwipeHandler, WheelEvent, WheelHandler,
};
use std::rc::Rc;

pub(super) type PointerCallback = (Rc<dyn Fn(PointerEvent)>, PointerEvent);
pub(super) type WheelCallback = (Rc<dyn Fn(WheelEvent) -> bool>, WheelEvent);

pub(crate) fn compute_node_local_coords(
    inner: &ViewTreeInner,
    nid: NodeId,
    x: f32,
    y: f32,
) -> (f32, f32) {
    let (aff, rect) = effective_node_world_matrix_and_rect(inner, nid);
    if let Some((lx, ly)) = aff.inverse().map(|inv| inv.transform_point(x, y)) {
        (lx - rect.x, ly - rect.y)
    } else {
        (x - rect.x, y - rect.y)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct PointerEventMeta {
    pub(crate) button: PointerButton,
    pub(crate) click_count: u8,
    pub(crate) mods: Mods,
}

pub(crate) fn build_pointer_event_for_node(
    inner: &ViewTreeInner,
    nid: NodeId,
    (x, y): (f32, f32),
    delta: (f32, f32),
    meta: PointerEventMeta,
) -> PointerEvent {
    let PointerEventMeta {
        button,
        click_count,
        mods,
    } = meta;
    let (local_x, local_y) = compute_node_local_coords(inner, nid, x, y);
    PointerEvent {
        x,
        y,
        local_x,
        local_y,
        delta_x: delta.0,
        delta_y: delta.1,
        button,
        buttons: inner.interaction.held_buttons(),
        click_count,
        mods,
        pointer_locked: inner.interaction.pointer_lock() == Some(nid),
    }
}

impl ViewTree {
    /// Attaches an event-receiving `onpointerdown` handler (`Fn(PointerEvent)`).
    pub fn set_on_pointer_down_event(
        &mut self,
        node_id: NodeId,
        callback: impl Fn(PointerEvent) + 'static,
    ) {
        self.set_on_pointer_down(node_id, PointerHandler::new(callback));
    }

    /// Attaches an event-receiving `onpointerup` handler (`Fn(PointerEvent)`).
    pub fn set_on_pointer_up_event(
        &mut self,
        node_id: NodeId,
        callback: impl Fn(PointerEvent) + 'static,
    ) {
        self.set_on_pointer_up(node_id, PointerHandler::new(callback));
    }

    /// Attaches an event-receiving `onpointermove` handler (`Fn(PointerEvent)`).
    pub fn set_on_pointer_move_event(
        &mut self,
        node_id: NodeId,
        callback: impl Fn(PointerEvent) + 'static,
    ) {
        self.set_on_pointer_move(node_id, PointerHandler::new(callback));
    }

    /// Attaches an event-receiving `onpointercancel` handler (`Fn(PointerEvent)`).
    pub fn set_on_pointer_cancel_event(
        &mut self,
        node_id: NodeId,
        callback: impl Fn(PointerEvent) + 'static,
    ) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_pointer_cancel = Some(Rc::new(callback));
        }
    }

    /// Attaches an event-receiving `ondblclick` handler (`Fn(PointerEvent)`).
    pub fn set_on_dblclick_event(
        &mut self,
        node_id: NodeId,
        callback: impl Fn(PointerEvent) + 'static,
    ) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_dblclick = Some(Rc::new(callback));
        }
    }

    /// Attaches an `oncontextmenu` callback (`PointerHandler` or `Callback<()>` / zero-arg closure) to `node_id`.
    pub fn set_on_context_menu(&mut self, node_id: NodeId, callback: impl PointerTarget) {
        let cb = callback.into_pointer_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_context_menu = Some(cb);
        }
    }

    /// Attaches an event-receiving `oncontextmenu` handler (`Fn(PointerEvent)`).
    pub fn set_on_context_menu_event(
        &mut self,
        node_id: NodeId,
        callback: impl Fn(PointerEvent) + 'static,
    ) {
        self.set_on_context_menu(node_id, PointerHandler::new(callback));
    }

    /// Attaches an `onwheel` callback (`WheelHandler` or `Callback<()>` / zero-arg closure) to `node_id`.
    pub fn set_on_wheel(&mut self, node_id: NodeId, callback: impl WheelTarget) {
        let cb = callback.into_wheel_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_wheel = Some(cb);
        }
    }

    /// Attaches an event-receiving `onwheel` handler (`Fn(WheelEvent) -> R`).
    pub fn set_on_wheel_event<F, R>(&mut self, node_id: NodeId, callback: F)
    where
        F: Fn(WheelEvent) -> R + 'static,
        R: KeydownOutcome + 'static,
    {
        self.set_on_wheel(node_id, WheelHandler::new(callback));
    }

    /// Attaches an `onswipe` callback (`SwipeHandler` or zero-arg closure) to `node_id`.
    pub fn set_on_swipe(&mut self, node_id: NodeId, callback: impl SwipeTarget) {
        let cb = callback.into_swipe_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_swipe = Some(cb);
        }
    }

    /// Attaches an event-receiving `onswipe` handler (`Fn(SwipeEvent) -> R`).
    pub fn set_on_swipe_event<F, R>(&mut self, node_id: NodeId, callback: F)
    where
        F: Fn(SwipeEvent) -> R + 'static,
        R: KeydownOutcome + 'static,
    {
        self.set_on_swipe(node_id, SwipeHandler::new(callback));
    }

    /// Attaches an `onpinch` callback (`PinchHandler` or zero-arg closure) to `node_id`.
    pub fn set_on_pinch(&mut self, node_id: NodeId, callback: impl PinchTarget) {
        let cb = callback.into_pinch_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_pinch = Some(cb);
        }
    }

    /// Attaches an event-receiving `onpinch` handler (`Fn(PinchEvent) -> R`).
    pub fn set_on_pinch_event<F, R>(&mut self, node_id: NodeId, callback: F)
    where
        F: Fn(PinchEvent) -> R + 'static,
        R: KeydownOutcome + 'static,
    {
        self.set_on_pinch(node_id, PinchHandler::new(callback));
    }

    /// Attaches an `onlongpress` callback (`LongPressHandler` or zero-arg closure) to `node_id`.
    pub fn set_on_long_press(&mut self, node_id: NodeId, callback: impl LongPressTarget) {
        let cb = callback.into_long_press_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_long_press = Some(cb);
        }
    }

    /// Attaches an event-receiving `onlongpress` handler (`Fn(LongPressEvent) -> R`).
    pub fn set_on_long_press_event<F, R>(&mut self, node_id: NodeId, callback: F)
    where
        F: Fn(LongPressEvent) -> R + 'static,
        R: KeydownOutcome + 'static,
    {
        self.set_on_long_press(node_id, LongPressHandler::new(callback));
    }

    /// Requests OS pointer lock routing relative motion deltas exclusively to `node_id`.
    pub fn request_pointer_lock(&mut self, node_id: NodeId) -> bool {
        let mut inner = self.inner.borrow_mut();
        if inner
            .node(node_id)
            .is_none_or(|n| n.is_anchor() || n.is_disabled())
        {
            return false;
        }
        inner.interaction.set_pointer_lock(Some(node_id));
        true
    }

    /// Releases any active OS pointer lock.
    pub fn exit_pointer_lock(&mut self) -> bool {
        self.inner
            .borrow_mut()
            .interaction
            .take_pointer_lock()
            .is_some()
    }

    /// Returns the node currently holding pointer lock, if any.
    #[must_use]
    pub fn pointer_lock_node(&self) -> Option<NodeId> {
        self.inner.borrow().interaction.pointer_lock()
    }

    /// Dispatches a mouse button transition (`Primary`/`Middle`/`Secondary`/`Back`/`Forward`) with modifiers.
    pub fn dispatch_pointer_button(
        &mut self,
        (x, y): (f32, f32),
        button: PointerButton,
        pressed: bool,
        mods: Mods,
        timestamp_ms: u64,
    ) -> bool {
        {
            let mut inner = self.inner.borrow_mut();
            inner.interaction.set_held_button(button.mask(), pressed);
        }
        if button == PointerButton::Primary {
            return if pressed {
                crate::view_tree::pointer_capture::run_pointer_down(
                    self,
                    x,
                    y,
                    mods,
                    Some(timestamp_ms),
                )
            } else {
                self.dispatch_pointer_up_with_mods(x, y, mods)
            };
        }
        if pressed {
            self.dispatch_aux_button_down(x, y, button, mods)
        } else {
            self.dispatch_aux_button_up(x, y, button, mods)
        }
    }
}
