//! Disposable browser DOM event listeners with Korean/CJK IME guard, wheel negation,
//! and pointer capture for drag interactions (`canvas`, sliders, splitters, 3D viewports).

pub(crate) mod dom_listener;
mod gestures;
mod pointer;

use crate::backend::{DomEventCallback, DomEventKind, ListenerId};
pub(crate) use dom_listener::RegisteredListener;
use dom_listener::{
    ListenerClosure, mods_from_keyboard, mods_from_mouse, read_local_xy, wheel_delta_scale,
};
use krui_ui_types::{KeyEvent, WheelEvent, scope_prevent_default_key, scope_prevent_default_wheel};
use pointer::attach_pointer;
pub(crate) use pointer::{INITIAL_TAP_STATE, TapState};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

#[derive(Clone, Default)]
pub(crate) struct ImeNodeState {
    pub(crate) is_composing: Rc<Cell<bool>>,
    pub(crate) pending_value: Rc<RefCell<Option<String>>>,
    pub(crate) consumed_pending: Rc<Cell<bool>>,
    pub(crate) just_ended_composition: Rc<Cell<bool>>,
    pub(crate) comp_start_value: Rc<RefCell<Option<String>>>,
}

fn schedule_clear_just_ended(flag: Rc<Cell<bool>>) {
    wasm_bindgen_futures::spawn_local(async move {
        flag.set(false);
    });
}

fn read_element_text_value(node: &web_sys::Node) -> String {
    if let Some(el) = node.dyn_ref::<web_sys::HtmlInputElement>() {
        let ty = el.type_();
        if ty.eq_ignore_ascii_case("checkbox") || ty.eq_ignore_ascii_case("radio") {
            return if el.checked() {
                "true".to_owned()
            } else {
                "false".to_owned()
            };
        }
        el.value()
    } else if let Some(el) = node.dyn_ref::<web_sys::HtmlTextAreaElement>() {
        el.value()
    } else if let Some(el) = node.dyn_ref::<web_sys::HtmlSelectElement>() {
        el.value()
    } else {
        node.text_content().unwrap_or_default()
    }
}

pub(crate) fn set_input_value_preserving_caret(
    document: &web_sys::Document,
    node: &web_sys::Node,
    value: &str,
) {
    let is_active = document
        .active_element()
        .is_some_and(|active| active.as_ref() as &web_sys::Node == node);
    if let Some(inp) = node.dyn_ref::<web_sys::HtmlInputElement>() {
        if inp.value() != value {
            let sel = is_active.then(|| {
                (
                    inp.selection_start().ok().flatten(),
                    inp.selection_end().ok().flatten(),
                )
            });
            inp.set_value(value);
            if let Some((Some(s), Some(e))) = sel {
                let max_len = value.encode_utf16().count() as u32;
                drop(inp.set_selection_range(s.min(max_len), e.min(max_len)));
            }
        }
    } else if let Some(ta) = node.dyn_ref::<web_sys::HtmlTextAreaElement>() {
        if ta.value() != value {
            let sel = is_active.then(|| {
                (
                    ta.selection_start().ok().flatten(),
                    ta.selection_end().ok().flatten(),
                )
            });
            ta.set_value(value);
            if let Some((Some(s), Some(e))) = sel {
                let max_len = value.encode_utf16().count() as u32;
                drop(ta.set_selection_range(s.min(max_len), e.min(max_len)));
            }
        }
    } else if let Some(sel) = node.dyn_ref::<web_sys::HtmlSelectElement>()
        && sel.value() != value
    {
        sel.set_value(value);
    }
}

/// Attaches compositionstart/compositionend tracking on every `<input>`/`<textarea>` even without `@input` (`E8`).
pub(crate) fn attach_base_ime_tracker(
    node: &web_sys::Node,
    ime: ImeNodeState,
) -> Option<RegisteredListener> {
    let target: web_sys::EventTarget = node.clone().dyn_into().ok()?;
    let node_start = node.clone();
    let ime_start = ime.clone();
    let on_start = Closure::wrap(Box::new(move |_: web_sys::CompositionEvent| {
        ime_start.is_composing.set(true);
        ime_start.consumed_pending.set(false);
        *ime_start.comp_start_value.borrow_mut() = Some(read_element_text_value(&node_start));
    }) as Box<dyn FnMut(web_sys::CompositionEvent)>);
    let node_end = node.clone();
    let on_end = Closure::wrap(Box::new(move |_: web_sys::CompositionEvent| {
        ime.is_composing.set(false);
        ime.just_ended_composition.set(true);
        schedule_clear_just_ended(Rc::clone(&ime.just_ended_composition));
        if let Some(pending) = ime.pending_value.borrow_mut().take() {
            ime.consumed_pending.set(true);
            if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
                set_input_value_preserving_caret(&doc, &node_end, &pending);
            }
        } else {
            ime.consumed_pending.set(false);
        }
    }) as Box<dyn FnMut(web_sys::CompositionEvent)>);
    drop(
        target.add_event_listener_with_callback(
            "compositionstart",
            on_start.as_ref().unchecked_ref(),
        ),
    );
    drop(
        target.add_event_listener_with_callback("compositionend", on_end.as_ref().unchecked_ref()),
    );
    Some(RegisteredListener {
        id: ListenerId(0),
        target,
        event_name: "compositionstart",
        listener: ListenerClosure::Composition(on_start),
        extra_closures: vec![("compositionend", ListenerClosure::Composition(on_end))],
        _cleanup: None,
    })
}

fn read_element_checked(node: &web_sys::Node) -> bool {
    node.dyn_ref::<web_sys::HtmlInputElement>()
        .map(|el| el.checked())
        .unwrap_or(false)
}

pub(crate) type PointerListenerState = (Rc<RefCell<HashMap<i32, (f32, f32)>>>, Rc<Cell<TapState>>);

/// Attaches a DOM event listener on `node` and returns a disposable [`RegisteredListener`].
pub(crate) fn attach_listener(
    id: ListenerId,
    node: &web_sys::Node,
    ime: ImeNodeState,
    pointer_state: PointerListenerState,
    kind: DomEventKind,
    (handler, (root_el, doc)): (DomEventCallback, (web_sys::Element, web_sys::Document)),
) -> Option<RegisteredListener> {
    let target: web_sys::EventTarget = node.clone().dyn_into().ok()?;
    match (kind, handler) {
        (DomEventKind::Input, DomEventCallback::Text(cb)) => {
            attach_ime_input(id, node, target, ime, cb)
        }
        (DomEventKind::Wheel, DomEventCallback::Wheel(cb)) => attach_wheel(id, node, target, cb),
        (DomEventKind::Swipe, DomEventCallback::Swipe(cb)) => {
            gestures::attach_swipe_listener(id, node, target, cb)
        }
        (DomEventKind::Pinch, DomEventCallback::Pinch(cb)) => {
            gestures::attach_pinch_listener(id, node, target, cb)
        }
        (DomEventKind::LongPress, DomEventCallback::LongPress(cb)) => {
            gestures::attach_long_press_listener(id, node, target, cb)
        }
        (DomEventKind::KeyDown, DomEventCallback::Text(cb)) => {
            attach_keydown(id, node, target, ime, (root_el, doc), cb)
        }
        (DomEventKind::KeyDown, DomEventCallback::Key(cb)) => {
            attach_keydown_event(id, node, target, ime, (root_el, doc), cb)
        }
        (DomEventKind::KeyUp, DomEventCallback::Key(cb)) => {
            attach_keyup_event(id, node, target, ime, (root_el, doc), cb)
        }
        (DomEventKind::DblClick, DomEventCallback::Pointer(cb)) => {
            pointer::attach_dblclick(id, node, target, cb)
        }
        (
            DomEventKind::PointerDown
            | DomEventKind::PointerUp
            | DomEventKind::PointerMove
            | DomEventKind::PointerCancel
            | DomEventKind::ContextMenu
            | DomEventKind::ContextMenuPrevent,
            DomEventCallback::Pointer(cb),
        ) => attach_pointer(id, node, target, kind, cb, pointer_state),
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
    ime: ImeNodeState,
    cb: Rc<dyn Fn(String)>,
) -> Option<RegisteredListener> {
    let node_ref = node.clone();
    let ime_input = ime.clone();
    let cb_input = Rc::clone(&cb);
    let on_input = Closure::wrap(Box::new(move |ev: web_sys::Event| {
        if ime_input.is_composing.get() {
            return;
        }
        if let Some(ie) = ev.dyn_ref::<web_sys::InputEvent>()
            && ie.is_composing()
        {
            return;
        }
        if ime_input.just_ended_composition.replace(false) {
            return;
        }
        cb_input(read_element_text_value(&node_ref));
    }) as Box<dyn FnMut(web_sys::Event)>);

    let node_end = node.clone();
    let ime_end = ime;
    let on_comp_end = Closure::wrap(Box::new(move |_: web_sys::CompositionEvent| {
        ime_end.is_composing.set(false);
        ime_end.just_ended_composition.set(true);
        schedule_clear_just_ended(Rc::clone(&ime_end.just_ended_composition));
        let start = ime_end.comp_start_value.borrow_mut().take();
        if ime_end.consumed_pending.replace(false) {
            return;
        }
        if let Some(pending) = ime_end.pending_value.borrow_mut().take() {
            if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
                set_input_value_preserving_caret(&doc, &node_end, &pending);
            }
            return;
        }
        let val = read_element_text_value(&node_end);
        if let Some(s) = start
            && s != val
        {
            cb(val);
        }
    }) as Box<dyn FnMut(web_sys::CompositionEvent)>);

    drop(target.add_event_listener_with_callback("input", on_input.as_ref().unchecked_ref()));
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
        extra_closures: vec![("compositionend", ListenerClosure::Composition(on_comp_end))],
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
    node: &web_sys::Node,
    target: web_sys::EventTarget,
    ime: ImeNodeState,
    roots: (web_sys::Element, web_sys::Document),
    cb: Rc<dyn Fn(String)>,
) -> Option<RegisteredListener> {
    let wrapped: Rc<dyn Fn(KeyEvent)> = Rc::new(move |ev: KeyEvent| cb(ev.key));
    attach_keydown_event(id, node, target, ime, roots, wrapped)
}

fn attach_key_doc_fallback(
    event_name: &'static str,
    node: &web_sys::Node,
    root_el: web_sys::Element,
    doc: web_sys::Document,
    mut on_ev: impl FnMut(&web_sys::KeyboardEvent) + 'static,
) -> Box<dyn std::any::Any> {
    // [Domain Why]: Check root-child status dynamically at dispatch time so `BatchedDomBackend`
    // mount order (listener attached before queued `append_child`) never drops unfocused keys (#4).
    let node_check = node.clone();
    let root_node: web_sys::Node = root_el.unchecked_into();
    let doc_target: web_sys::EventTarget = doc.clone().unchecked_into();
    let doc_closure = Closure::wrap(Box::new(move |ev: web_sys::KeyboardEvent| {
        let unfocused = doc.active_element().is_none_or(|a| {
            let tag = a.tag_name();
            tag.eq_ignore_ascii_case("body") || tag.eq_ignore_ascii_case("html")
        });
        if !unfocused
            || ev.is_composing()
            || ev.key_code() == 229
            || node_check.parent_node().as_ref() != Some(&root_node)
        {
            return;
        }
        on_ev(&ev);
    }) as Box<dyn FnMut(web_sys::KeyboardEvent)>);
    drop(
        doc_target
            .add_event_listener_with_callback(event_name, doc_closure.as_ref().unchecked_ref()),
    );
    struct DocKeyGuard {
        event_name: &'static str,
        target: web_sys::EventTarget,
        closure: Closure<dyn FnMut(web_sys::KeyboardEvent)>,
    }
    impl Drop for DocKeyGuard {
        fn drop(&mut self) {
            drop(self.target.remove_event_listener_with_callback(
                self.event_name,
                self.closure.as_ref().unchecked_ref(),
            ));
        }
    }
    Box::new(DocKeyGuard {
        event_name,
        target: doc_target,
        closure: doc_closure,
    })
}

fn attach_keydown_event(
    id: ListenerId,
    node: &web_sys::Node,
    target: web_sys::EventTarget,
    ime: ImeNodeState,
    (root_el, doc): (web_sys::Element, web_sys::Document),
    cb: Rc<dyn Fn(KeyEvent)>,
) -> Option<RegisteredListener> {
    let cb_local = Rc::clone(&cb);
    let ime_local = ime.clone();
    let closure = Closure::wrap(Box::new(move |ev: web_sys::KeyboardEvent| {
        let key_raw = ev.key();
        if ev.is_composing()
            || ev.key_code() == 229
            || (ime_local.just_ended_composition.get() && key_raw == "Enter")
        {
            return;
        }
        let Some(norm_key) = krui_ui_types::normalize_keydown_key(&key_raw) else {
            return;
        };
        let payload = KeyEvent {
            key: norm_key,
            mods: mods_from_keyboard(&ev),
            repeat: ev.repeat(),
        };
        let (_, prevented) = scope_prevent_default_key(|| cb_local(payload));
        if prevented {
            ev.prevent_default();
        }
    }) as Box<dyn FnMut(web_sys::KeyboardEvent)>);
    drop(target.add_event_listener_with_callback("keydown", closure.as_ref().unchecked_ref()));
    let extra_cleanup = attach_key_doc_fallback("keydown", node, root_el, doc, move |ev| {
        let Some(norm_key) = krui_ui_types::normalize_keydown_key(&ev.key()) else {
            return;
        };
        let payload = KeyEvent {
            key: norm_key,
            mods: mods_from_keyboard(ev),
            repeat: ev.repeat(),
        };
        let (_, prevented) = scope_prevent_default_key(|| cb(payload));
        if prevented {
            ev.prevent_default();
        }
    });
    Some(RegisteredListener {
        id,
        target,
        event_name: "keydown",
        listener: ListenerClosure::Keyboard(closure),
        extra_closures: Vec::new(),
        _cleanup: Some(extra_cleanup),
    })
}

fn attach_keyup_event(
    id: ListenerId,
    node: &web_sys::Node,
    target: web_sys::EventTarget,
    ime: ImeNodeState,
    (root_el, doc): (web_sys::Element, web_sys::Document),
    cb: Rc<dyn Fn(KeyEvent)>,
) -> Option<RegisteredListener> {
    let cb_local = Rc::clone(&cb);
    let ime_local = ime.clone();
    let closure = Closure::wrap(Box::new(move |ev: web_sys::KeyboardEvent| {
        if ev.is_composing() || ev.key_code() == 229 || ime_local.is_composing.get() {
            return;
        }
        let Some(norm_key) = krui_ui_types::normalize_keydown_key(&ev.key()) else {
            return;
        };
        cb_local(KeyEvent {
            key: norm_key,
            mods: mods_from_keyboard(&ev),
            repeat: false,
        });
    }) as Box<dyn FnMut(web_sys::KeyboardEvent)>);
    drop(target.add_event_listener_with_callback("keyup", closure.as_ref().unchecked_ref()));
    let extra_cleanup = attach_key_doc_fallback("keyup", node, root_el, doc, move |ev| {
        if ime.is_composing.get() {
            return;
        }
        let Some(norm_key) = krui_ui_types::normalize_keydown_key(&ev.key()) else {
            return;
        };
        cb(KeyEvent {
            key: norm_key,
            mods: mods_from_keyboard(ev),
            repeat: false,
        });
    });
    Some(RegisteredListener {
        id,
        target,
        event_name: "keyup",
        listener: ListenerClosure::Keyboard(closure),
        extra_closures: Vec::new(),
        _cleanup: Some(extra_cleanup),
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
    let prevent = matches!(kind, DomEventKind::Submit);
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

/// Attaches a delegated `pointerdown` ripple origin handler (`--krui-pointer-x/y`) on root,
/// gated on `has_ripple_css` so non-ripple apps pay zero `closest()` or reflow (`W5`).
pub(crate) fn attach_delegated_ripple_listener(
    root: &web_sys::Element,
    has_ripple_css: Rc<Cell<bool>>,
) -> Option<RegisteredListener> {
    let target: web_sys::EventTarget = root.clone().dyn_into().ok()?;
    let closure = Closure::wrap(Box::new(move |ev: web_sys::PointerEvent| {
        if !has_ripple_css.get() {
            return;
        }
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
