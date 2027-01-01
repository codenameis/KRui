//! DOM event, SVG vector, and 2D `<canvas>` bindings on [`WebDomTree`].

use crate::backend::{DomEventCallback, DomEventKind, DomNodeId};
use crate::tree::WebDomTree;
use krui_ui_types::{
    CanvasDraw, CanvasRedrawMode, KeyEvent, PointerEvent, SvgVectorTemplate, WheelEvent,
};
use std::rc::Rc;

impl WebDomTree {
    fn rebind_listener(&mut self, id: DomNodeId, kind: DomEventKind, cb: DomEventCallback) {
        let mut inner = self.inner.borrow_mut();
        let pair_kind = match kind {
            DomEventKind::Click => Some(DomEventKind::ClickStop),
            DomEventKind::ClickStop => Some(DomEventKind::Click),
            DomEventKind::ContextMenu => Some(DomEventKind::ContextMenuPrevent),
            DomEventKind::ContextMenuPrevent => Some(DomEventKind::ContextMenu),
            _ => None,
        };
        let prev = inner.nodes.get_mut(&id).and_then(|meta| {
            let old = meta.listeners.remove(&kind);
            let old_pair = pair_kind.and_then(|pk| meta.listeners.remove(&pk));
            (old, old_pair).0.or(old_pair)
        });
        if let Some(old_lid) = prev {
            inner.backend.remove_event_listener(id, old_lid);
        }
        let lid = inner.backend.add_event_listener(id, kind, cb);
        if let Some(meta) = inner.nodes.get_mut(&id) {
            meta.listeners.insert(kind, lid);
        }
    }

    /// Attaches a `click` handler on `id`.
    pub fn set_on_click(&mut self, id: DomNodeId, handler: impl Fn() + 'static) {
        self.set_on_click_with_stop(id, false, handler);
    }

    /// Attaches a `click` handler on `id`, optionally stopping DOM bubbling.
    pub fn set_on_click_with_stop(
        &mut self,
        id: DomNodeId,
        stop_propagation: bool,
        handler: impl Fn() + 'static,
    ) {
        let kind = if stop_propagation {
            DomEventKind::ClickStop
        } else {
            DomEventKind::Click
        };
        self.rebind_listener(id, kind, DomEventCallback::Notify(Rc::new(handler)));
    }

    /// Attaches an IME-guarded `input` handler on `id`.
    pub fn set_on_input(&mut self, id: DomNodeId, handler: impl Fn(String) + 'static) {
        self.rebind_listener(
            id,
            DomEventKind::Input,
            DomEventCallback::Text(Rc::new(handler)),
        );
    }

    /// Attaches a `change` handler on `id`.
    pub fn set_on_change(&mut self, id: DomNodeId, handler: impl Fn(String) + 'static) {
        self.rebind_listener(
            id,
            DomEventKind::Change,
            DomEventCallback::Text(Rc::new(handler)),
        );
    }

    /// Attaches a `keydown` handler on `id`.
    pub fn set_on_keydown(&mut self, id: DomNodeId, handler: impl Fn(String) + 'static) {
        self.rebind_listener(
            id,
            DomEventKind::KeyDown,
            DomEventCallback::Text(Rc::new(handler)),
        );
    }

    /// Attaches a typed `keydown` handler (`KeyEvent`) on `id`.
    pub fn set_on_keydown_event(&mut self, id: DomNodeId, handler: impl Fn(KeyEvent) + 'static) {
        self.rebind_listener(
            id,
            DomEventKind::KeyDown,
            DomEventCallback::Key(Rc::new(handler)),
        );
    }

    /// Attaches a typed `keyup` handler (`KeyEvent`) on `id`.
    pub fn set_on_keyup_event(&mut self, id: DomNodeId, handler: impl Fn(KeyEvent) + 'static) {
        self.rebind_listener(
            id,
            DomEventKind::KeyUp,
            DomEventCallback::Key(Rc::new(handler)),
        );
    }

    /// Attaches a `pointerdown` handler on `id`.
    pub fn set_on_pointer_down(&mut self, id: DomNodeId, handler: impl Fn(PointerEvent) + 'static) {
        self.rebind_listener(
            id,
            DomEventKind::PointerDown,
            DomEventCallback::Pointer(Rc::new(handler)),
        );
    }

    /// Attaches a `pointermove` handler on `id`.
    pub fn set_on_pointer_move(&mut self, id: DomNodeId, handler: impl Fn(PointerEvent) + 'static) {
        self.rebind_listener(
            id,
            DomEventKind::PointerMove,
            DomEventCallback::Pointer(Rc::new(handler)),
        );
    }

    /// Attaches a `pointerup` handler on `id`.
    pub fn set_on_pointer_up(&mut self, id: DomNodeId, handler: impl Fn(PointerEvent) + 'static) {
        self.rebind_listener(
            id,
            DomEventKind::PointerUp,
            DomEventCallback::Pointer(Rc::new(handler)),
        );
    }

    /// Attaches a `pointercancel` handler on `id`.
    pub fn set_on_pointer_cancel(
        &mut self,
        id: DomNodeId,
        handler: impl Fn(PointerEvent) + 'static,
    ) {
        self.rebind_listener(
            id,
            DomEventKind::PointerCancel,
            DomEventCallback::Pointer(Rc::new(handler)),
        );
    }

    /// Attaches a `dblclick` handler on `id`.
    pub fn set_on_dblclick(&mut self, id: DomNodeId, handler: impl Fn(PointerEvent) + 'static) {
        self.rebind_listener(
            id,
            DomEventKind::DblClick,
            DomEventCallback::Pointer(Rc::new(handler)),
        );
    }

    /// Attaches a `contextmenu` handler on `id`, optionally preventing the browser menu.
    pub fn set_on_context_menu_with_prevent(
        &mut self,
        id: DomNodeId,
        prevent_default: bool,
        handler: impl Fn(PointerEvent) + 'static,
    ) {
        let kind = if prevent_default {
            DomEventKind::ContextMenuPrevent
        } else {
            DomEventKind::ContextMenu
        };
        self.rebind_listener(id, kind, DomEventCallback::Pointer(Rc::new(handler)));
    }

    /// Attaches a `wheel` handler on `id`.
    pub fn set_on_wheel(&mut self, id: DomNodeId, handler: impl Fn(WheelEvent) -> bool + 'static) {
        self.rebind_listener(
            id,
            DomEventKind::Wheel,
            DomEventCallback::Wheel(Rc::new(handler)),
        );
    }

    /// Attaches a `focus` handler on `id`.
    pub fn set_on_focus(&mut self, id: DomNodeId, handler: impl Fn() + 'static) {
        self.rebind_listener(
            id,
            DomEventKind::Focus,
            DomEventCallback::Notify(Rc::new(handler)),
        );
    }

    /// Attaches a `blur` handler on `id`.
    pub fn set_on_blur(&mut self, id: DomNodeId, handler: impl Fn() + 'static) {
        self.rebind_listener(
            id,
            DomEventKind::Blur,
            DomEventCallback::Notify(Rc::new(handler)),
        );
    }

    /// Attaches a `<form>` `submit` handler on `id`.
    pub fn set_on_submit(&mut self, id: DomNodeId, handler: impl Fn() + 'static) {
        self.rebind_listener(
            id,
            DomEventKind::Submit,
            DomEventCallback::Notify(Rc::new(handler)),
        );
    }

    /// Attaches a `<form>` `reset` handler on `id`.
    pub fn set_on_reset(&mut self, id: DomNodeId, handler: impl Fn() + 'static) {
        self.rebind_listener(
            id,
            DomEventKind::Reset,
            DomEventCallback::Notify(Rc::new(handler)),
        );
    }

    /// Populates `<svg>` element `id` with browser vector primitives from `template`.
    pub fn set_node_svg_template(&mut self, id: DomNodeId, template: SvgVectorTemplate) {
        self.run_backend_unborrowed(|backend| backend.set_svg_template(id, &template));
    }

    /// Sets a static `<svg src="...">` resource path or URL on `id`.
    pub fn set_node_svg_src(&mut self, id: DomNodeId, src: &str) {
        self.run_backend_unborrowed(|backend| backend.set_svg_src(id, src));
    }

    /// Binds a 2D [`CanvasDraw`] closure to `<canvas>` element `id`.
    pub fn set_canvas_draw(&mut self, id: DomNodeId, draw: impl Into<CanvasDraw>) {
        self.set_canvas_draw_with_mode(id, CanvasRedrawMode::Reactive, draw);
    }

    /// Binds a 2D [`CanvasDraw`] closure and explicit [`CanvasRedrawMode`] to `<canvas>` `id`.
    pub fn set_canvas_draw_with_mode(
        &mut self,
        id: DomNodeId,
        mode: CanvasRedrawMode,
        draw: impl Into<CanvasDraw>,
    ) {
        let draw = draw.into();
        let needs_observer = {
            let mut guard = self.inner.borrow_mut();
            if let Some(meta) = guard.nodes.get_mut(&id) {
                let first = meta.canvas.draw.is_none();
                meta.canvas.draw = Some(draw);
                meta.canvas.mode = mode;
                meta.canvas.dirty = true;
                meta.canvas.last_token_gen = 0;
                first
            } else {
                false
            }
        };
        crate::canvas_raf::bind_canvas_observer(self, id, needs_observer);
    }
}
