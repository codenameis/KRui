//! DOM event, SVG vector, and 2D `<canvas>` bindings on [`WebDomTree`].

use crate::backend::{DomEventCallback, DomEventKind, DomNodeId};
use crate::tree::WebDomTree;
use krui_ui_types::{CanvasDraw, CanvasRedrawMode, SvgVectorTemplate};
use std::rc::Rc;

impl WebDomTree {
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
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            kind,
            DomEventCallback::Notify(Rc::new(handler)),
        );
    }

    /// Attaches an IME-guarded `input` handler on `id`.
    pub fn set_on_input(&mut self, id: DomNodeId, handler: impl Fn(String) + 'static) {
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::Input,
            DomEventCallback::Text(Rc::new(handler)),
        );
    }

    /// Attaches a `change` handler on `id`.
    pub fn set_on_change(&mut self, id: DomNodeId, handler: impl Fn(String) + 'static) {
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::Change,
            DomEventCallback::Text(Rc::new(handler)),
        );
    }

    /// Attaches a `keydown` handler on `id`.
    pub fn set_on_keydown(&mut self, id: DomNodeId, handler: impl Fn(String) + 'static) {
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::KeyDown,
            DomEventCallback::Text(Rc::new(handler)),
        );
    }

    /// Attaches a `focus` handler on `id`.
    pub fn set_on_focus(&mut self, id: DomNodeId, handler: impl Fn() + 'static) {
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::Focus,
            DomEventCallback::Notify(Rc::new(handler)),
        );
    }

    /// Attaches a `blur` handler on `id`.
    pub fn set_on_blur(&mut self, id: DomNodeId, handler: impl Fn() + 'static) {
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::Blur,
            DomEventCallback::Notify(Rc::new(handler)),
        );
    }

    /// Attaches a `<form>` `submit` handler on `id`.
    pub fn set_on_submit(&mut self, id: DomNodeId, handler: impl Fn() + 'static) {
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::Submit,
            DomEventCallback::Notify(Rc::new(handler)),
        );
    }

    /// Attaches a `<form>` `reset` handler on `id`.
    pub fn set_on_reset(&mut self, id: DomNodeId, handler: impl Fn() + 'static) {
        self.inner.borrow_mut().backend.add_event_listener(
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
