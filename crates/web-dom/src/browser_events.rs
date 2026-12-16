//! Disposable browser DOM event listeners with Korean/CJK IME guard, wheel negation,
//! and pointer capture for drag interactions (`canvas`, sliders, splitters, 3D viewports).

use crate::backend::{DomEventCallback, DomEventKind, ListenerId};
use krui_ui_types::{
    scope_prevent_default_key, scope_prevent_default_wheel, Mods, PointerButton, PointerEvent,
    WheelEvent,
};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;

type PtrPosMap = Rc<RefCell<HashMap<i32, (f32, f32)>>>;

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
    Pointer(Closure<dyn FnMut(web_sys::PointerEvent)>),
    Wheel(Closure<dyn FnMut(web_sys::WheelEvent)>),
    Keyboard(Closure<dyn FnMut(web_sys::KeyboardEvent)>),
    Composition(Closure<dyn FnMut(web_sys::CompositionEvent)>),
}

impl ListenerClosure {
    pub(crate) fn as_js_fn(&self) -> &js_sys::Function {
        match self {
            Self::Event(c) => c.as_ref().unchecked_ref(),
            Self::Pointer(c) => c.as_ref().unchecked_ref(),
            Self::Wheel(c) => c.as_ref().unchecked_ref(),
            Self::Keyboard(c) => c.as_ref().unchecked_ref(),
            Self::Composition(c) => c.as_ref().unchecked_ref(),
        }
    }
}

impl Drop for RegisteredListener {
    fn drop(&mut self) {
        let _ = self
            .target
            .remove_event_listener_with_callback(self.event_name, self.listener.as_js_fn());
        for (name, extra) in &self.extra_closures {
            let _ = self
                .target
                .remove_event_listener_with_callback(name, extra.as_js_fn());
        }
    }
}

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

pub(crate) fn read_local_xy(target: &web_sys::Node, client_x: f32, client_y: f32) -> (f32, f32) {
    let Some(el) = target.dyn_ref::<web_sys::Element>() else {
        return (client_x, client_y);
    };
    let rect = el.get_bounding_client_rect();
    (client_x - rect.left() as f32, client_y - rect.top() as f32)
}

pub(crate) fn mods_from_pointer(ev: &web_sys::PointerEvent) -> Mods {
    Mods {
        ctrl: ev.ctrl_key(),
        alt: ev.alt_key(),
        shift: ev.shift_key(),
        super_key: ev.meta_key(),
    }
}

pub(crate) fn mods_from_mouse(ev: &web_sys::MouseEvent) -> Mods {
    Mods {
        ctrl: ev.ctrl_key(),
        alt: ev.alt_key(),
        shift: ev.shift_key(),
        super_key: ev.meta_key(),
    }
}

const DOUBLE_TAP_WINDOW_MS: f64 = 300.0;
const DOUBLE_TAP_MAX_DIST_PX: f32 = 24.0;

fn resolve_pointer_click_count(
    last_tap: &Cell<(f64, f32, f32, u8)>,
    kind: DomEventKind,
    ev: &web_sys::PointerEvent,
) -> u8 {
    if kind != DomEventKind::PointerDown {
        return ev.detail().clamp(1, 255) as u8;
    }
    let detail = ev.detail();
    let now_ms = ev.time_stamp();
    let x = ev.client_x() as f32;
    let y = ev.client_y() as f32;
    let count = if detail >= 2 {
        detail.clamp(1, 255) as u8
    } else {
        let (prev_ms, px, py, prev_cnt) = last_tap.get();
        let elapsed = now_ms - prev_ms;
        if elapsed >= 0.0
            && elapsed <= DOUBLE_TAP_WINDOW_MS
            && (x - px).hypot(y - py) <= DOUBLE_TAP_MAX_DIST_PX
        {
            prev_cnt.saturating_add(1).max(2)
        } else {
            1
        }
    };
    last_tap.set((now_ms, x, y, count));
    count
}

fn to_pointer_event_with_deltas(
    target: &web_sys::Node,
    ev: &web_sys::PointerEvent,
    delta_xy: (f32, f32),
    click_count: u8,
) -> PointerEvent {
    let x = ev.client_x() as f32;
    let y = ev.client_y() as f32;
    let (local_x, local_y) = read_local_xy(target, x, y);
    let button = PointerButton::from_code(ev.button().clamp(0, 4) as u8).unwrap_or_default();
    PointerEvent {
        x,
        y,
        local_x,
        local_y,
        delta_x: delta_xy.0,
        delta_y: delta_xy.1,
        button,
        buttons: ev.buttons() as u8,
        click_count,
        mods: mods_from_pointer(ev),
        pointer_locked: false,
    }
}

fn update_pointer_delta(
    positions: &PtrPosMap,
    kind: DomEventKind,
    ev: &web_sys::PointerEvent,
) -> (f32, f32) {
    let pid = ev.pointer_id();
    let x = ev.client_x() as f32;
    let y = ev.client_y() as f32;
    let mut map = positions.borrow_mut();
    match kind {
        DomEventKind::PointerDown => {
            map.insert(pid, (x, y));
            (0.0, 0.0)
        }
        DomEventKind::PointerMove => {
            let prev = map.insert(pid, (x, y));
            let mx = ev.movement_x() as f32;
            let my = ev.movement_y() as f32;
            if mx == 0.0 && my == 0.0 {
                prev.map_or((0.0, 0.0), |(px, py)| (x - px, y - py))
            } else {
                (mx, my)
            }
        }
        DomEventKind::PointerUp => {
            map.remove(&pid);
            (0.0, 0.0)
        }
        _ => (ev.movement_x() as f32, ev.movement_y() as f32),
    }
}

/// Attaches a DOM event listener on `node` and returns a disposable [`RegisteredListener`].
pub(crate) fn attach_listener(
    id: ListenerId,
    node: &web_sys::Node,
    is_composing: Rc<Cell<bool>>,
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
        ) => attach_pointer(id, node, target, kind, cb),
        (DomEventKind::Change, DomEventCallback::Bool(cb)) => {
            attach_checked_change(id, node, target, cb)
        }
        (DomEventKind::Change, DomEventCallback::Text(cb)) => {
            attach_value_change(id, node, target, cb)
        }
        (
            DomEventKind::Click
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

    let _ = target.add_event_listener_with_callback("input", on_input.as_ref().unchecked_ref());
    let _ = target.add_event_listener_with_callback(
        "compositionstart",
        on_comp_start.as_ref().unchecked_ref(),
    );
    let _ = target
        .add_event_listener_with_callback("compositionend", on_comp_end.as_ref().unchecked_ref());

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

pub(crate) fn wheel_delta_scale(ev: &web_sys::WheelEvent) -> f32 {
    match ev.delta_mode() {
        1 => 16.0,
        2 => 800.0,
        _ => 1.0,
    }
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
    let _ = target.add_event_listener_with_callback_and_add_event_listener_options(
        "wheel",
        closure.as_ref().unchecked_ref(),
        &opts,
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
    let _ = target.add_event_listener_with_callback("keydown", closure.as_ref().unchecked_ref());
    Some(RegisteredListener {
        id,
        target,
        event_name: "keydown",
        listener: ListenerClosure::Keyboard(closure),
        extra_closures: Vec::new(),
        _cleanup: None,
    })
}

fn attach_pointer(
    id: ListenerId,
    node: &web_sys::Node,
    target: web_sys::EventTarget,
    kind: DomEventKind,
    cb: Rc<dyn Fn(PointerEvent)>,
) -> Option<RegisteredListener> {
    let event_name = match kind {
        DomEventKind::PointerDown => "pointerdown",
        DomEventKind::PointerUp => "pointerup",
        DomEventKind::PointerMove => "pointermove",
        DomEventKind::ContextMenu => "contextmenu",
        _ => return None,
    };
    let node_ref = node.clone();
    let cb_main = Rc::clone(&cb);
    let positions: PtrPosMap = Rc::new(RefCell::new(HashMap::new()));
    let positions_main = Rc::clone(&positions);
    let last_tap = Rc::new(Cell::new((f64::NEG_INFINITY, 0.0_f32, 0.0_f32, 0_u8)));
    let closure = Closure::wrap(Box::new(move |ev: web_sys::PointerEvent| {
        if kind == DomEventKind::PointerDown {
            if let Some(el) = node_ref.dyn_ref::<web_sys::Element>() {
                let _ = el.set_pointer_capture(ev.pointer_id());
            }
        } else if kind == DomEventKind::PointerUp {
            if let Some(el) = node_ref.dyn_ref::<web_sys::Element>() {
                if el.has_pointer_capture(ev.pointer_id()) {
                    let _ = el.release_pointer_capture(ev.pointer_id());
                }
            }
        } else if kind == DomEventKind::ContextMenu {
            ev.prevent_default();
        }
        let dxy = update_pointer_delta(&positions_main, kind, &ev);
        let click_count = resolve_pointer_click_count(&last_tap, kind, &ev);
        cb_main(to_pointer_event_with_deltas(
            &node_ref,
            &ev,
            dxy,
            click_count,
        ));
    }) as Box<dyn FnMut(web_sys::PointerEvent)>);
    let _ = target.add_event_listener_with_callback(event_name, closure.as_ref().unchecked_ref());
    let extra_closures = attach_pointer_companion(node, &target, kind, cb, positions);
    Some(RegisteredListener {
        id,
        target,
        event_name,
        listener: ListenerClosure::Pointer(closure),
        extra_closures,
        _cleanup: None,
    })
}

fn attach_pointer_companion(
    node: &web_sys::Node,
    target: &web_sys::EventTarget,
    kind: DomEventKind,
    cb: Rc<dyn Fn(PointerEvent)>,
    positions: PtrPosMap,
) -> Vec<(&'static str, ListenerClosure)> {
    let mut extra = Vec::new();
    let node_ref = node.clone();
    if kind == DomEventKind::PointerMove {
        let pos_leave = positions;
        let leave_cb = Closure::wrap(Box::new(move |ev: web_sys::PointerEvent| {
            pos_leave.borrow_mut().remove(&ev.pointer_id());
            if ev.buttons() == 0 {
                let mut out = to_pointer_event_with_deltas(
                    &node_ref,
                    &ev,
                    (0.0, 0.0),
                    ev.detail().clamp(1, 255) as u8,
                );
                out.local_x = -1.0;
                out.local_y = -1.0;
                out.buttons = 0;
                cb(out);
            }
        }) as Box<dyn FnMut(web_sys::PointerEvent)>);
        let _ = target
            .add_event_listener_with_callback("pointerleave", leave_cb.as_ref().unchecked_ref());
        extra.push(("pointerleave", ListenerClosure::Pointer(leave_cb)));
    } else if kind == DomEventKind::PointerUp {
        let pos_cancel = positions;
        let cancel_cb = Closure::wrap(Box::new(move |ev: web_sys::PointerEvent| {
            pos_cancel.borrow_mut().remove(&ev.pointer_id());
            if let Some(el) = node_ref.dyn_ref::<web_sys::Element>() {
                if el.has_pointer_capture(ev.pointer_id()) {
                    let _ = el.release_pointer_capture(ev.pointer_id());
                }
            }
            cb(to_pointer_event_with_deltas(
                &node_ref,
                &ev,
                (0.0, 0.0),
                ev.detail().clamp(1, 255) as u8,
            ));
        }) as Box<dyn FnMut(web_sys::PointerEvent)>);
        let _ = target
            .add_event_listener_with_callback("pointercancel", cancel_cb.as_ref().unchecked_ref());
        extra.push(("pointercancel", ListenerClosure::Pointer(cancel_cb)));
    }
    extra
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
    let _ = target.add_event_listener_with_callback("change", closure.as_ref().unchecked_ref());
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
    let _ = target.add_event_listener_with_callback("change", closure.as_ref().unchecked_ref());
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
        DomEventKind::Click => "click",
        DomEventKind::Focus => "focus",
        DomEventKind::Blur => "blur",
        DomEventKind::Scroll => "scroll",
        DomEventKind::Submit => "submit",
        DomEventKind::Reset => "reset",
        _ => return None,
    };
    let prevent = matches!(kind, DomEventKind::Submit | DomEventKind::Reset);
    let closure = Closure::wrap(Box::new(move |ev: web_sys::Event| {
        if prevent {
            ev.prevent_default();
        }
        cb();
    }) as Box<dyn FnMut(web_sys::Event)>);
    let _ = target.add_event_listener_with_callback(event_name, closure.as_ref().unchecked_ref());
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
        let host = raw_target
            .closest("button, a, [role='button']")
            .ok()
            .flatten()
            .unwrap_or(raw_target);
        let rect = host.get_bounding_client_rect();
        let lx = ev.client_x() as f32 - rect.left() as f32;
        let ly = ev.client_y() as f32 - rect.top() as f32;
        if let Some(html) = host.dyn_ref::<web_sys::HtmlElement>() {
            let style = html.style();
            let _ = style.set_property("--krui-pointer-x", &format!("{lx:.2}px"));
            let _ = style.set_property("--krui-pointer-y", &format!("{ly:.2}px"));
        }
    }) as Box<dyn FnMut(web_sys::PointerEvent)>);
    let _ =
        target.add_event_listener_with_callback("pointerdown", closure.as_ref().unchecked_ref());
    Some(RegisteredListener {
        id: ListenerId(0),
        target,
        event_name: "pointerdown",
        listener: ListenerClosure::Pointer(closure),
        extra_closures: Vec::new(),
        _cleanup: None,
    })
}
