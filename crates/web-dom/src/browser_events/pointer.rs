//! Browser pointer event listener attachment, delta tracking, and double-tap detection.

use super::dom_listener::{
    ListenerClosure, RegisteredListener, mods_from_mouse, mods_from_pointer, read_local_xy,
    read_local_xy_for_pointer,
};
use crate::backend::{DomEventKind, ListenerId};
use krui_ui_types::{PointerButton, PointerEvent};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

type PtrPosMap = Rc<RefCell<HashMap<i32, (f32, f32)>>>;

const DOUBLE_TAP_WINDOW_MS: f64 = 300.0;
const DOUBLE_TAP_MAX_DIST_PX: f32 = 24.0;

pub(crate) type TapState = (i32, i16, f64, f32, f32, u8);
pub(crate) const INITIAL_TAP_STATE: TapState = (0_i32, -1_i16, f64::NEG_INFINITY, 0.0, 0.0, 0_u8);

fn resolve_pointer_click_count(
    last_tap: &Cell<TapState>,
    kind: DomEventKind,
    ev: &web_sys::PointerEvent,
) -> u8 {
    if kind != DomEventKind::PointerDown {
        return ev.detail().clamp(1, 255) as u8;
    }
    let detail = ev.detail();
    let pid = ev.pointer_id();
    let btn = ev.button();
    let now_ms = ev.time_stamp();
    let x = ev.client_x() as f32;
    let y = ev.client_y() as f32;
    let count = if detail >= 2 {
        detail.clamp(1, 255) as u8
    } else {
        let (prev_pid, prev_btn, prev_ms, px, py, prev_cnt) = last_tap.get();
        let elapsed = now_ms - prev_ms;
        if prev_pid == pid
            && prev_btn == btn
            && (0.0..=DOUBLE_TAP_WINDOW_MS).contains(&elapsed)
            && (x - px).hypot(y - py) <= DOUBLE_TAP_MAX_DIST_PX
        {
            prev_cnt.saturating_add(1).max(2)
        } else {
            1
        }
    };
    last_tap.set((pid, btn, now_ms, x, y, count));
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
    let (local_x, local_y) = read_local_xy_for_pointer(target, ev);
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

pub(super) fn attach_pointer(
    id: ListenerId,
    node: &web_sys::Node,
    target: web_sys::EventTarget,
    kind: DomEventKind,
    cb: Rc<dyn Fn(PointerEvent)>,
    (positions, last_tap): (PtrPosMap, Rc<Cell<TapState>>),
) -> Option<RegisteredListener> {
    let event_name = match kind {
        DomEventKind::PointerDown => "pointerdown",
        DomEventKind::PointerUp => "pointerup",
        DomEventKind::PointerMove => "pointermove",
        DomEventKind::PointerCancel => "pointercancel",
        DomEventKind::ContextMenu | DomEventKind::ContextMenuPrevent => "contextmenu",
        _ => return None,
    };
    let node_ref = node.clone();
    let cb_main = Rc::clone(&cb);
    let positions_main = Rc::clone(&positions);
    let last_tap_main = Rc::clone(&last_tap);
    let closure = Closure::wrap(Box::new(move |ev: web_sys::PointerEvent| {
        if kind == DomEventKind::PointerDown {
            if let Some(el) = node_ref.dyn_ref::<web_sys::Element>() {
                drop(el.set_pointer_capture(ev.pointer_id()));
            }
        } else if matches!(kind, DomEventKind::PointerUp | DomEventKind::PointerCancel) {
            if let Some(el) = node_ref.dyn_ref::<web_sys::Element>()
                && el.has_pointer_capture(ev.pointer_id())
            {
                drop(el.release_pointer_capture(ev.pointer_id()));
            }
            if kind == DomEventKind::PointerCancel {
                positions_main.borrow_mut().remove(&ev.pointer_id());
                last_tap_main.set(INITIAL_TAP_STATE);
            }
        } else if kind == DomEventKind::ContextMenuPrevent {
            ev.prevent_default();
        }
        let dxy = update_pointer_delta(&positions_main, kind, &ev);
        let click_count = resolve_pointer_click_count(&last_tap_main, kind, &ev);
        cb_main(to_pointer_event_with_deltas(
            &node_ref,
            &ev,
            dxy,
            click_count,
        ));
    }) as Box<dyn FnMut(web_sys::PointerEvent)>);
    drop(target.add_event_listener_with_callback(event_name, closure.as_ref().unchecked_ref()));
    let extra_closures = attach_pointer_companion(node, &target, kind, cb, positions, last_tap);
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
    last_tap: Rc<Cell<TapState>>,
) -> Vec<(&'static str, ListenerClosure)> {
    let mut extra = Vec::new();
    let node_ref = node.clone();
    if kind == DomEventKind::PointerMove {
        let pos_leave = positions;
        let leave_cb = Closure::wrap(Box::new(move |ev: web_sys::PointerEvent| {
            if ev.buttons() == 0 {
                pos_leave.borrow_mut().remove(&ev.pointer_id());
                let button =
                    PointerButton::from_code(ev.button().clamp(0, 4) as u8).unwrap_or_default();
                cb(PointerEvent {
                    x: ev.client_x() as f32,
                    y: ev.client_y() as f32,
                    local_x: -1.0,
                    local_y: -1.0,
                    delta_x: 0.0,
                    delta_y: 0.0,
                    button,
                    buttons: 0,
                    click_count: ev.detail().clamp(1, 255) as u8,
                    mods: mods_from_pointer(&ev),
                    pointer_locked: false,
                });
            }
        }) as Box<dyn FnMut(web_sys::PointerEvent)>);
        drop(
            target.add_event_listener_with_callback(
                "pointerleave",
                leave_cb.as_ref().unchecked_ref(),
            ),
        );
        extra.push(("pointerleave", ListenerClosure::Pointer(leave_cb)));
    } else if kind == DomEventKind::PointerUp {
        let pos_cancel = positions;
        let cancel_cb = Closure::wrap(Box::new(move |ev: web_sys::PointerEvent| {
            pos_cancel.borrow_mut().remove(&ev.pointer_id());
            last_tap.set((0, -1, f64::NEG_INFINITY, 0.0, 0.0, 0));
            if let Some(el) = node_ref.dyn_ref::<web_sys::Element>()
                && el.has_pointer_capture(ev.pointer_id())
            {
                drop(el.release_pointer_capture(ev.pointer_id()));
            }
        }) as Box<dyn FnMut(web_sys::PointerEvent)>);
        drop(
            target.add_event_listener_with_callback(
                "pointercancel",
                cancel_cb.as_ref().unchecked_ref(),
            ),
        );
        extra.push(("pointercancel", ListenerClosure::Pointer(cancel_cb)));
    }
    extra
}

pub(super) fn attach_dblclick(
    id: ListenerId,
    node: &web_sys::Node,
    target: web_sys::EventTarget,
    cb: Rc<dyn Fn(PointerEvent)>,
) -> Option<RegisteredListener> {
    let node_ref = node.clone();
    let closure = Closure::wrap(Box::new(move |ev: web_sys::MouseEvent| {
        let x = ev.client_x() as f32;
        let y = ev.client_y() as f32;
        let (local_x, local_y) = read_local_xy(&node_ref, x, y);
        let button = PointerButton::from_code(ev.button().clamp(0, 4) as u8).unwrap_or_default();
        cb(PointerEvent {
            x,
            y,
            local_x,
            local_y,
            delta_x: 0.0,
            delta_y: 0.0,
            button,
            buttons: ev.buttons() as u8,
            click_count: 2,
            mods: mods_from_mouse(&ev),
            pointer_locked: false,
        });
    }) as Box<dyn FnMut(web_sys::MouseEvent)>);
    drop(target.add_event_listener_with_callback("dblclick", closure.as_ref().unchecked_ref()));
    Some(RegisteredListener {
        id,
        target,
        event_name: "dblclick",
        listener: ListenerClosure::Mouse(closure),
        extra_closures: Vec::new(),
        _cleanup: None,
    })
}
