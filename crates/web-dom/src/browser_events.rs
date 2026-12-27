//! Disposable browser DOM event listeners with Korean/CJK IME guard, wheel negation,
//! and pointer capture for drag interactions (`canvas`, sliders, splitters, 3D viewports).

pub(crate) mod dom_listener;
mod pointer;

use crate::backend::{DomEventCallback, DomEventKind, ListenerId};
pub(crate) use dom_listener::RegisteredListener;
use dom_listener::{mods_from_mouse, read_local_xy, wheel_delta_scale, ListenerClosure};
use krui_ui_types::{scope_prevent_default_key, scope_prevent_default_wheel, WheelEvent};
use pointer::attach_pointer;
pub(crate) use pointer::{TapState, INITIAL_TAP_STATE};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;

fn read_element_text_value(node: &web_sys::Node) -> String {
    if let Some(el) = node.dyn_ref::<web_sys::HtmlInputElement>() {
        el.value()
    } else if let Some(el) = node.dyn_ref::<web_sys::HtmlTextAreaElement>() {
        el.value()
    } else if let Some(el) = node.dyn_ref::<web_sys::HtmlSelectElement>() {
        el.value()
    } else {
        node.text_content().unwrap_or_default()
    }
}

fn read_element_checked(node: &web_sys::Node) -> bool {
    node.dyn_ref::<web_sys::HtmlInputElement>()
        .map(|el| el.checked())
        .unwrap_or(false)
}

/// Attaches a DOM event listener on `node` and returns a disposable [`RegisteredListener`].
pub(crate) fn attach_listener(
    id: ListenerId,
    node: &web_sys::Node,
    is_composing: Rc<Cell<bool>>,
    pointer_positions: Rc<RefCell<HashMap<i32, (f32, f32)>>>,
    last_tap: Rc<Cell<TapState>>,
    kind: DomEventKind,
    handler: DomEventCallback,
) -> Option<RegisteredListener> {
    let target: web_sys::EventTarget = node.clone().dyn_into().ok()?;
    match (kind, handler) {
        (DomEventKind::Input, DomEventCallback::Text(cb)) => {
            attach_ime_input(id, node, target, is_composing, cb)
        }
        (DomEventKind::Wheel, DomEventCallback::Wheel(cb)) => attach_wheel(id, node, target, cb),
        (DomEventKind::Swipe, DomEventCallback::Swipe(cb)) => {
            super::browser_gestures::attach_swipe_listener(id, node, target, cb)
        }
        (DomEventKind::Pinch, DomEventCallback::Pinch(cb)) => {
            super::browser_gestures::attach_pinch_listener(id, node, target, cb)
        }
        (DomEventKind::LongPress, DomEventCallback::LongPress(cb)) => {
            super::browser_gestures::attach_long_press_listener(id, node, target, cb)
        }
        (DomEventKind::KeyDown, DomEventCallback::Text(cb)) => attach_keydown(id, target, cb),
        (
            DomEventKind::PointerDown
            | DomEventKind::PointerUp
            | DomEventKind::PointerMove
            | DomEventKind::ContextMenu,
            DomEventCallback::Pointer(cb),
        ) => attach_pointer(id, node, target, kind, cb, pointer_positions, last_tap),
        (DomEventKind::Change, DomEventCallback::Bool(cb)) => {
            attach_checked_change(id, node, target, cb)
        }
        (DomEventKind::Change, DomEventCallback::Text(cb)) => {
            attach_value_change(id, node, target, cb)
        }
        (
            DomEventKind::Click
            | DomEventKind::ClickStop
            | DomEventKind::Focus
            | DomEventKind::Blur
            | DomEventKind::Scroll
            | DomEventKind::Submit
            | DomEventKind::Reset,
            DomEventCallback::Notify(cb),
        ) => attach_notify(id, target, kind, cb),
        _ => None,
    }
}

fn attach_ime_input(
    id: ListenerId,
    node: &web_sys::Node,
    target: web_sys::EventTarget,
    is_composing: Rc<Cell<bool>>,
    cb: Rc<dyn Fn(String)>,
) -> Option<RegisteredListener> {
    let node_ref = node.clone();
    let comp_flag = Rc::clone(&is_composing);
    let cb_input = Rc::clone(&cb);
    let on_input = Closure::wrap(Box::new(move |ev: web_sys::Event| {
        if comp_flag.get() {
            return;
        }
        if let Some(ie) = ev.dyn_ref::<web_sys::InputEvent>() {
            if ie.is_composing() {
                return;
            }
        }
        cb_input(read_element_text_value(&node_ref));
    }) as Box<dyn FnMut(web_sys::Event)>);

    let comp_start_flag = Rc::clone(&is_composing);
    let on_comp_start = Closure::wrap(Box::new(move |_: web_sys::CompositionEvent| {
        comp_start_flag.set(true);
    }) as Box<dyn FnMut(web_sys::CompositionEvent)>);

    let node_end = node.clone();
    let comp_end_flag = is_composing;
    let on_comp_end = Closure::wrap(Box::new(move |_: web_sys::CompositionEvent| {
        comp_end_flag.set(false);
        cb(read_element_text_value(&node_end));
    }) as Box<dyn FnMut(web_sys::CompositionEvent)>);

    drop(target.add_event_listener_with_callback("input", on_input.as_ref().unchecked_ref()));
    drop(target.add_event_listener_with_callback(
        "compositionstart",
        on_comp_start.as_ref().unchecked_ref(),
    ));
    drop(
        target.add_event_listener_with_callback(
            "compositionend",
            on_comp_end.as_ref().unchecked_ref(),
        ),
    );

    Some(RegisteredListener {
        id,
        target,
        event_name: "input",
        listener: ListenerClosure::Event(on_input),
        extra_closures: vec![
            (
                "compositionstart",
                ListenerClosure::Composition(on_comp_start),
            ),
            ("compositionend", ListenerClosure::Composition(on_comp_end)),
        ],
        _cleanup: None,
    })
}

fn attach_wheel(
    id: ListenerId,
    node: &web_sys::Node,
    target: web_sys::EventTarget,
    cb: Rc<dyn Fn(WheelEvent) -> bool>,
) -> Option<RegisteredListener> {
    let node_ref = node.clone();
    let closure = Closure::wrap(Box::new(move |ev: web_sys::WheelEvent| {
        let x = ev.client_x() as f32;
        let y = ev.client_y() as f32;
        let (local_x, local_y) = read_local_xy(&node_ref, x, y);
        let scale = wheel_delta_scale(&ev);
        // Browser WheelEvent: deltaY < 0 is scroll UP; KRui WheelEvent: delta_y > 0 is scroll UP.
        let payload = WheelEvent {
            x,
            y,
            local_x,
            local_y,
            delta_x: (ev.delta_x() as f32) * scale,
            delta_y: -((ev.delta_y() as f32) * scale),
            mods: mods_from_mouse(ev.unchecked_ref()),
        };
        let (ret, flag_prevented) = scope_prevent_default_wheel(|| cb(payload));
        if ret || flag_prevented {
            ev.prevent_default();
        }
    }) as Box<dyn FnMut(web_sys::WheelEvent)>);

    let opts = web_sys::AddEventListenerOptions::new();
    opts.set_passive(false);
    drop(
        target.add_event_listener_with_callback_and_add_event_listener_options(
            "wheel",
            closure.as_ref().unchecked_ref(),
            &opts,
        ),
    );
    Some(RegisteredListener {
        id,
        target,
        event_name: "wheel",
        listener: ListenerClosure::Wheel(closure),
        extra_closures: Vec::new(),
        _cleanup: None,
    })
}

fn attach_keydown(
    id: ListenerId,
    target: web_sys::EventTarget,
    cb: Rc<dyn Fn(String)>,
) -> Option<RegisteredListener> {
    let closure = Closure::wrap(Box::new(move |ev: web_sys::KeyboardEvent| {
        if ev.is_composing() {
            return;
        }
        let (_, prevented) = scope_prevent_default_key(|| cb(ev.key()));
        if prevented {
            ev.prevent_default();
        }
    }) as Box<dyn FnMut(web_sys::KeyboardEvent)>);
    drop(target.add_event_listener_with_callback("keydown", closure.as_ref().unchecked_ref()));
    Some(RegisteredListener {
        id,
        target,
        event_name: "keydown",
        listener: ListenerClosure::Keyboard(closure),
        extra_closures: Vec::new(),
        _cleanup: None,
    })
}

fn attach_checked_change(
    id: ListenerId,
    node: &web_sys::Node,
    target: web_sys::EventTarget,
    cb: Rc<dyn Fn(bool)>,
) -> Option<RegisteredListener> {
    let node_ref = node.clone();
    let closure = Closure::wrap(Box::new(move |_: web_sys::Event| {
        cb(read_element_checked(&node_ref));
    }) as Box<dyn FnMut(web_sys::Event)>);
    drop(target.add_event_listener_with_callback("change", closure.as_ref().unchecked_ref()));
    Some(RegisteredListener {
        id,
        target,
        event_name: "change",
        listener: ListenerClosure::Event(closure),
        extra_closures: Vec::new(),
        _cleanup: None,
    })
}

fn attach_value_change(
    id: ListenerId,
    node: &web_sys::Node,
    target: web_sys::EventTarget,
    cb: Rc<dyn Fn(String)>,
) -> Option<RegisteredListener> {
    let node_ref = node.clone();
    let closure = Closure::wrap(Box::new(move |_: web_sys::Event| {
        cb(read_element_text_value(&node_ref));
    }) as Box<dyn FnMut(web_sys::Event)>);
    drop(target.add_event_listener_with_callback("change", closure.as_ref().unchecked_ref()));
    Some(RegisteredListener {
        id,
        target,
        event_name: "change",
        listener: ListenerClosure::Event(closure),
        extra_closures: Vec::new(),
        _cleanup: None,
    })
}

fn attach_notify(
    id: ListenerId,
    target: web_sys::EventTarget,
    kind: DomEventKind,
    cb: Rc<dyn Fn()>,
) -> Option<RegisteredListener> {
    let event_name = match kind {
        DomEventKind::Click | DomEventKind::ClickStop => "click",
        DomEventKind::Focus => "focus",
        DomEventKind::Blur => "blur",
        DomEventKind::Scroll => "scroll",
        DomEventKind::Submit => "submit",
        DomEventKind::Reset => "reset",
        _ => return None,
    };
    let prevent = matches!(kind, DomEventKind::Submit | DomEventKind::Reset);
    let stop_prop = matches!(kind, DomEventKind::ClickStop);
    let closure = Closure::wrap(Box::new(move |ev: web_sys::Event| {
        if stop_prop {
            ev.stop_propagation();
        }
        if prevent {
            ev.prevent_default();
        }
        cb();
    }) as Box<dyn FnMut(web_sys::Event)>);
    drop(target.add_event_listener_with_callback(event_name, closure.as_ref().unchecked_ref()));
    Some(RegisteredListener {
        id,
        target,
        event_name,
        listener: ListenerClosure::Event(closure),
        extra_closures: Vec::new(),
        _cleanup: None,
    })
}

/// Attaches a delegated `pointerdown` ripple origin handler (`--krui-pointer-x/y`) on root.
pub(crate) fn attach_delegated_ripple_listener(
    root: &web_sys::Element,
) -> Option<RegisteredListener> {
    let target: web_sys::EventTarget = root.clone().dyn_into().ok()?;
    let closure = Closure::wrap(Box::new(move |ev: web_sys::PointerEvent| {
        let Some(raw_target) = ev
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        else {
            return;
        };
        let Some(host) = raw_target
            .closest("button, a, [role='button']")
            .ok()
            .flatten()
        else {
            return;
        };
        let rect = host.get_bounding_client_rect();
        let lx = ev.client_x() as f32 - rect.left() as f32;
        let ly = ev.client_y() as f32 - rect.top() as f32;
        if let Some(html) = host.dyn_ref::<web_sys::HtmlElement>() {
            let style = html.style();
            drop(style.set_property("--krui-pointer-x", &format!("{lx:.2}px")));
            drop(style.set_property("--krui-pointer-y", &format!("{ly:.2}px")));
        }
    }) as Box<dyn FnMut(web_sys::PointerEvent)>);
    drop(target.add_event_listener_with_callback("pointerdown", closure.as_ref().unchecked_ref()));
    Some(RegisteredListener {
        id: ListenerId(0),
        target,
        event_name: "pointerdown",
        listener: ListenerClosure::Pointer(closure),
        extra_closures: Vec::new(),
        _cleanup: None,
    })
}
