//! DOM event, SVG vector icon, 2D `<canvas>`, and dynamic `<img>` bindings on [`WebDomTree`].

use crate::backend::{DomEventCallback, DomEventKind, DomNodeId};
use crate::tree::WebDomTree;
use krui_signals::{Effect, ReactiveSession};
use krui_ui_reactive::{
    ClickBinding, ClickTarget, InputTarget, LongPressTarget, PinchTarget, PointerTarget,
    SwipeTarget, WheelTarget,
};
use krui_ui_types::{
    CanvasDraw, KeydownOutcome, LongPressEvent, LongPressHandler, PinchEvent, PinchHandler,
    SvgVectorTemplate, SwipeEvent, SwipeHandler,
};
use std::rc::Rc;

fn session_of(tree: &WebDomTree) -> ReactiveSession {
    tree.inner.borrow().session.clone()
}

fn wrap_notify(session: ReactiveSession, f: Rc<dyn Fn()>) -> DomEventCallback {
    DomEventCallback::Notify(Rc::new(move || {
        let cb = Rc::clone(&f);
        session.enter(move || cb());
    }))
}

fn wrap_text(session: ReactiveSession, f: Rc<dyn Fn(String)>) -> DomEventCallback {
    DomEventCallback::Text(Rc::new(move |s| {
        let cb = Rc::clone(&f);
        session.enter(move || cb(s));
    }))
}

impl WebDomTree {
    /// Attaches a click callback (and optional `can_execute` reactive `:disabled` guard).
    pub fn bind_click(&mut self, id: DomNodeId, binding: impl Into<ClickBinding>) {
        let binding = binding.into();
        if let Some(can_exec) = binding.can_execute {
            self.bind_disabled(id, move || !can_exec.get());
        }
        self.set_on_click(id, binding.action);
    }

    /// Attaches a `click` handler using [`ClickTarget`].
    pub fn set_on_click(&mut self, id: DomNodeId, handler: impl ClickTarget) {
        self.set_on_click_with_stop(id, false, handler);
    }

    /// Attaches a `click` handler using [`ClickTarget`], optionally stopping DOM bubbling.
    pub fn set_on_click_with_stop(
        &mut self,
        id: DomNodeId,
        stop_propagation: bool,
        handler: impl ClickTarget,
    ) {
        if let Some(can_exec) = handler.can_execute_signal() {
            self.bind_disabled(id, move || !can_exec.get());
        }
        let session = session_of(self);
        let kind = if stop_propagation {
            DomEventKind::ClickStop
        } else {
            DomEventKind::Click
        };
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            kind,
            wrap_notify(session, handler.into_click_fn()),
        );
    }

    /// Attaches an IME-guarded `input` handler on `id`.
    pub fn set_on_input(&mut self, id: DomNodeId, handler: impl InputTarget) {
        let session = session_of(self);
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::Input,
            wrap_text(session, handler.into_input_fn()),
        );
    }

    /// Attaches a `change` handler on `id`.
    pub fn set_on_change(&mut self, id: DomNodeId, handler: impl InputTarget) {
        let session = session_of(self);
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::Change,
            wrap_text(session, handler.into_input_fn()),
        );
    }

    /// Attaches a `keydown` handler on `id`.
    pub fn set_on_keydown(&mut self, id: DomNodeId, handler: impl InputTarget) {
        let session = session_of(self);
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::KeyDown,
            wrap_text(session, handler.into_input_fn()),
        );
    }

    /// Attaches a `focus` handler on `id`.
    pub fn set_on_focus(&mut self, id: DomNodeId, handler: impl ClickTarget) {
        let session = session_of(self);
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::Focus,
            wrap_notify(session, handler.into_click_fn()),
        );
    }

    /// Attaches a `blur` handler on `id`.
    pub fn set_on_blur(&mut self, id: DomNodeId, handler: impl ClickTarget) {
        let session = session_of(self);
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::Blur,
            wrap_notify(session, handler.into_click_fn()),
        );
    }

    /// Attaches a `pointerdown` handler on `id` (with pointer capture for smooth drags).
    pub fn set_on_pointer_down(&mut self, id: DomNodeId, handler: impl PointerTarget) {
        self.add_pointer_listener(id, DomEventKind::PointerDown, handler);
    }

    /// Attaches a `pointerup` handler on `id`.
    pub fn set_on_pointer_up(&mut self, id: DomNodeId, handler: impl PointerTarget) {
        self.add_pointer_listener(id, DomEventKind::PointerUp, handler);
    }

    /// Attaches a `pointermove` handler on `id`.
    pub fn set_on_pointer_move(&mut self, id: DomNodeId, handler: impl PointerTarget) {
        self.add_pointer_listener(id, DomEventKind::PointerMove, handler);
    }

    /// Attaches a `contextmenu` handler on `id`.
    pub fn set_on_context_menu(&mut self, id: DomNodeId, handler: impl PointerTarget) {
        self.add_pointer_listener(id, DomEventKind::ContextMenu, handler);
    }

    fn add_pointer_listener(
        &mut self,
        id: DomNodeId,
        kind: DomEventKind,
        handler: impl PointerTarget,
    ) {
        let session = session_of(self);
        let cb = handler.into_pointer_fn();
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            kind,
            DomEventCallback::Pointer(Rc::new(move |ev| {
                let f = Rc::clone(&cb);
                session.enter(move || f(ev));
            })),
        );
    }

    /// Attaches a non-passive `wheel` handler on `id` (`delta_y > 0` = scroll UP).
    pub fn set_on_wheel(&mut self, id: DomNodeId, handler: impl WheelTarget) {
        let session = session_of(self);
        let cb = handler.into_wheel_fn();
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::Wheel,
            DomEventCallback::Wheel(Rc::new(move |ev| {
                let f = Rc::clone(&cb);
                session.enter(move || f(ev))
            })),
        );
    }

    /// Attaches an `onswipe` gesture handler on `id`.
    pub fn set_on_swipe(&mut self, id: DomNodeId, handler: impl SwipeTarget) {
        let session = session_of(self);
        let cb = handler.into_swipe_fn();
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::Swipe,
            DomEventCallback::Swipe(Rc::new(move |ev| {
                let f = Rc::clone(&cb);
                session.enter(move || f(ev))
            })),
        );
    }

    /// Attaches an event-receiving `onswipe` handler (`Fn(SwipeEvent) -> R`).
    pub fn set_on_swipe_event<F, R>(&mut self, id: DomNodeId, callback: F)
    where
        F: Fn(SwipeEvent) -> R + 'static,
        R: KeydownOutcome + 'static,
    {
        self.set_on_swipe(id, SwipeHandler::new(callback));
    }

    /// Attaches an `onpinch` gesture handler on `id`.
    pub fn set_on_pinch(&mut self, id: DomNodeId, handler: impl PinchTarget) {
        let session = session_of(self);
        let cb = handler.into_pinch_fn();
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::Pinch,
            DomEventCallback::Pinch(Rc::new(move |ev| {
                let f = Rc::clone(&cb);
                session.enter(move || f(ev))
            })),
        );
    }

    /// Attaches an event-receiving `onpinch` handler (`Fn(PinchEvent) -> R`).
    pub fn set_on_pinch_event<F, R>(&mut self, id: DomNodeId, callback: F)
    where
        F: Fn(PinchEvent) -> R + 'static,
        R: KeydownOutcome + 'static,
    {
        self.set_on_pinch(id, PinchHandler::new(callback));
    }

    /// Attaches an `onlongpress` gesture handler on `id`.
    pub fn set_on_long_press(&mut self, id: DomNodeId, handler: impl LongPressTarget) {
        let session = session_of(self);
        let cb = handler.into_long_press_fn();
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::LongPress,
            DomEventCallback::LongPress(Rc::new(move |ev| {
                let f = Rc::clone(&cb);
                session.enter(move || f(ev))
            })),
        );
    }

    /// Attaches an event-receiving `onlongpress` handler (`Fn(LongPressEvent) -> R`).
    pub fn set_on_long_press_event<F, R>(&mut self, id: DomNodeId, callback: F)
    where
        F: Fn(LongPressEvent) -> R + 'static,
        R: KeydownOutcome + 'static,
    {
        self.set_on_long_press(id, LongPressHandler::new(callback));
    }

    /// Attaches a `scroll` handler on `id`.
    pub fn set_on_scroll(&mut self, id: DomNodeId, handler: impl ClickTarget) {
        let session = session_of(self);
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::Scroll,
            wrap_notify(session, handler.into_click_fn()),
        );
    }

    /// Attaches a `<form>` `submit` handler on `id` (calling `preventDefault`).
    pub fn set_on_submit(&mut self, id: DomNodeId, handler: impl ClickTarget) {
        let session = session_of(self);
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::Submit,
            wrap_notify(session, handler.into_click_fn()),
        );
    }

    /// Attaches a `<form>` `reset` handler on `id`.
    pub fn set_on_reset(&mut self, id: DomNodeId, handler: impl ClickTarget) {
        let session = session_of(self);
        self.inner.borrow_mut().backend.add_event_listener(
            id,
            DomEventKind::Reset,
            wrap_notify(session, handler.into_click_fn()),
        );
    }

    /// Populates `<svg>` element `id` with crisp browser vector primitives from `template`.
    pub fn set_node_svg_template(&mut self, id: DomNodeId, template: SvgVectorTemplate) {
        self.inner
            .borrow_mut()
            .backend
            .set_svg_template(id, &template);
    }

    /// No-op on browser DOM (uses native browser `fetch()` for remote assets).
    pub fn set_asset_loader(&mut self, _loader: std::sync::Arc<dyn krui_ui_types::AssetLoader>) {}

    /// Sets a static `<svg src="...">` resource path or external URL on `id`.
    pub fn set_node_svg_src(&mut self, id: DomNodeId, src: &str) {
        self.inner.borrow_mut().backend.set_svg_src(id, src);
    }

    /// Sets `<svg src="...">` on `id` (ignores desktop filesystem `base_dir` on web-dom).
    pub fn set_node_svg_src_in_dir(
        &mut self,
        id: DomNodeId,
        _base_dir: std::path::PathBuf,
        src: &str,
    ) {
        self.set_node_svg_src(id, src);
    }

    /// Reactively binds dynamic `<svg src={expr}>` onto `id`.
    pub fn bind_dynamic_svg_src(&mut self, id: DomNodeId, src_fn: impl Fn() -> String + 'static) {
        let tree = self.clone();
        let eff = Effect::new(move || {
            let src = src_fn();
            if !tree.has_node(id) {
                return;
            }
            tree.inner.borrow_mut().backend.set_svg_src(id, &src);
        });
        self.track_node_effect(id, eff);
    }

    /// Reactively binds dynamic `<svg src={expr}>` onto `id` (uses web-relative paths).
    pub fn bind_dynamic_svg_src_in_dir(
        &mut self,
        id: DomNodeId,
        _base_dir: std::path::PathBuf,
        src_fn: impl Fn() -> String + 'static,
    ) {
        self.bind_dynamic_svg_src(id, src_fn);
    }

    /// Binds a reactive 2D [`CanvasDraw`] closure to `<canvas>` element `id`.
    pub fn set_canvas_draw(&mut self, id: DomNodeId, draw: impl Into<CanvasDraw>) {
        let draw = draw.into();
        let needs_observer = {
            let mut guard = self.inner.borrow_mut();
            if let Some(meta) = guard.nodes.get_mut(&id) {
                let first = meta.canvas.draw.is_none();
                meta.canvas.draw = Some(draw);
                first
            } else {
                false
            }
        };
        crate::canvas_raf::bind_reactive_canvas(self, id, needs_observer);
    }

    /// Reactively binds dynamic `<img>` `src` attribute on `id`.
    pub fn bind_dynamic_image_src(&mut self, id: DomNodeId, src_fn: impl Fn() -> String + 'static) {
        self.bind_dynamic_attr(id, "src", move || Some(src_fn()));
    }

    /// Reactively binds dynamic `<img>` `src` resolved relative to `base_dir` on `id`.
    pub fn bind_dynamic_image_src_in_dir(
        &mut self,
        id: DomNodeId,
        base_dir: std::path::PathBuf,
        src_fn: impl Fn() -> String + 'static,
    ) {
        let base_str = base_dir
            .to_string_lossy()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_string();
        self.bind_dynamic_attr(id, "src", move || {
            let raw = src_fn();
            if raw.starts_with("http://")
                || raw.starts_with("https://")
                || raw.starts_with("data:")
                || raw.starts_with("blob:")
                || raw.starts_with('/')
                || base_str.is_empty()
            {
                Some(raw)
            } else {
                Some(format!("{base_str}/{raw}"))
            }
        });
    }
}
