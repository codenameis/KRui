//! Core browser DOM listener wrapper types and pointer/mouse/wheel event helpers.

use crate::backend::ListenerId;
use krui_ui_types::Mods;
use std::any::Any;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};

pub(crate) struct RegisteredListener {
    pub(crate) id: ListenerId,
    pub(crate) target: web_sys::EventTarget,
    pub(crate) event_name: &'static str,
    pub(crate) listener: ListenerClosure,
    pub(crate) extra_closures: Vec<(&'static str, ListenerClosure)>,
    pub(crate) _cleanup: Option<Box<dyn Any>>,
}

pub(crate) enum ListenerClosure {
    Event(Closure<dyn FnMut(web_sys::Event)>),
    Mouse(Closure<dyn FnMut(web_sys::MouseEvent)>),
    Pointer(Closure<dyn FnMut(web_sys::PointerEvent)>),
    Wheel(Closure<dyn FnMut(web_sys::WheelEvent)>),
    Keyboard(Closure<dyn FnMut(web_sys::KeyboardEvent)>),
    Composition(Closure<dyn FnMut(web_sys::CompositionEvent)>),
}

impl ListenerClosure {
    pub(crate) fn as_js_fn(&self) -> &js_sys::Function {
        match self {
            Self::Event(c) => c.as_ref().unchecked_ref(),
            Self::Mouse(c) => c.as_ref().unchecked_ref(),
            Self::Pointer(c) => c.as_ref().unchecked_ref(),
            Self::Wheel(c) => c.as_ref().unchecked_ref(),
            Self::Keyboard(c) => c.as_ref().unchecked_ref(),
            Self::Composition(c) => c.as_ref().unchecked_ref(),
        }
    }
}

impl Drop for RegisteredListener {
    fn drop(&mut self) {
        drop(
            self.target
                .remove_event_listener_with_callback(self.event_name, self.listener.as_js_fn()),
        );
        for (name, extra) in &self.extra_closures {
            drop(
                self.target
                    .remove_event_listener_with_callback(name, extra.as_js_fn()),
            );
        }
    }
}

pub(crate) fn read_local_xy(target: &web_sys::Node, client_x: f32, client_y: f32) -> (f32, f32) {
    let Some(el) = target.dyn_ref::<web_sys::Element>() else {
        return (client_x, client_y);
    };
    let rect = el.get_bounding_client_rect();
    (client_x - rect.left() as f32, client_y - rect.top() as f32)
}

/// Uses `offsetX/Y + clientLeft/Top` on direct hits to align to border-box without `DOMRect` allocation.
pub(crate) fn read_local_xy_for_pointer(
    target: &web_sys::Node,
    ev: &web_sys::PointerEvent,
) -> (f32, f32) {
    if ev
        .target()
        .is_some_and(|t| t.as_ref() as &JsValue == target.as_ref() as &JsValue)
        && let Some(el) = target.dyn_ref::<web_sys::Element>()
    {
        return (
            ev.offset_x() as f32 + el.client_left() as f32,
            ev.offset_y() as f32 + el.client_top() as f32,
        );
    }
    read_local_xy(target, ev.client_x() as f32, ev.client_y() as f32)
}

pub(crate) fn mods_from_pointer(ev: &web_sys::PointerEvent) -> Mods {
    Mods::NONE
        .with_ctrl(ev.ctrl_key())
        .with_alt(ev.alt_key())
        .with_shift(ev.shift_key())
        .with_super(ev.meta_key())
}

pub(crate) fn mods_from_mouse(ev: &web_sys::MouseEvent) -> Mods {
    Mods::NONE
        .with_ctrl(ev.ctrl_key())
        .with_alt(ev.alt_key())
        .with_shift(ev.shift_key())
        .with_super(ev.meta_key())
}

pub(crate) fn mods_from_keyboard(ev: &web_sys::KeyboardEvent) -> Mods {
    Mods::NONE
        .with_ctrl(ev.ctrl_key())
        .with_alt(ev.alt_key())
        .with_shift(ev.shift_key())
        .with_super(ev.meta_key())
}

pub(crate) fn wheel_delta_scale(ev: &web_sys::WheelEvent) -> f32 {
    match ev.delta_mode() {
        1 => 16.0,
        2 => 800.0,
        _ => 1.0,
    }
}
