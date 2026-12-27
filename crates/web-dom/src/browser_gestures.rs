//! Browser DOM pointer + trackpad gesture bridge backed by shared [`MultiTouchRecognizer`].

use super::browser_events::dom_listener::{
    mods_from_mouse, mods_from_pointer, read_local_xy, wheel_delta_scale, ListenerClosure,
    RegisteredListener,
};
use crate::backend::ListenerId;
use krui_ui_types::{
    GesturePhase, LongPressEvent, Mods, MultiTouchRecognizer, PinchEvent, RecognizedGesture,
    SwipeEvent,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;

type SwipeCb = Rc<dyn Fn(SwipeEvent) -> bool>;
type PinchCb = Rc<dyn Fn(PinchEvent) -> bool>;
type LongPressCb = Rc<dyn Fn(LongPressEvent) -> bool>;

#[derive(Clone)]
enum GestureCallback {
    Swipe(SwipeCb),
    Pinch(PinchCb),
    LongPress(LongPressCb),
}

struct TimerCleanup {
    handle: Rc<Cell<Option<i32>>>,
    _cb: Option<Rc<Closure<dyn FnMut()>>>,
}

impl TimerCleanup {
    fn clear_now(&self) {
        if let Some(id) = self.handle.take() {
            if let Some(w) = web_sys::window() {
                w.clear_timeout_with_handle(id);
            }
        }
    }
}

impl Drop for TimerCleanup {
    fn drop(&mut self) {
        self.clear_now();
    }
}

pub(crate) fn attach_swipe_listener(
    id: ListenerId,
    node: &web_sys::Node,
    target: web_sys::EventTarget,
    cb: SwipeCb,
) -> Option<RegisteredListener> {
    attach_pointer_gesture(id, node, target, GestureCallback::Swipe(cb))
}

pub(crate) fn attach_pinch_listener(
    id: ListenerId,
    node: &web_sys::Node,
    target: web_sys::EventTarget,
    cb: PinchCb,
) -> Option<RegisteredListener> {
    attach_pointer_gesture(id, node, target, GestureCallback::Pinch(cb))
}

pub(crate) fn attach_long_press_listener(
    id: ListenerId,
    node: &web_sys::Node,
    target: web_sys::EventTarget,
    cb: LongPressCb,
) -> Option<RegisteredListener> {
    attach_pointer_gesture(id, node, target, GestureCallback::LongPress(cb))
}

fn dispatch_recognized(
    node: &web_sys::Node,
    cb: &GestureCallback,
    gesture: RecognizedGesture,
) -> bool {
    match (cb, gesture) {
        (GestureCallback::Swipe(f), RecognizedGesture::Swipe(mut ev)) => {
            let (lx, ly) = read_local_xy(node, ev.x, ev.y);
            ev.local_x = lx;
            ev.local_y = ly;
            f(ev)
        }
        (GestureCallback::Pinch(f), RecognizedGesture::Pinch(mut ev)) => {
            let (lx, ly) = read_local_xy(node, ev.center_x, ev.center_y);
            ev.local_center_x = lx;
            ev.local_center_y = ly;
            f(ev)
        }
        (GestureCallback::LongPress(f), RecognizedGesture::LongPress(mut ev)) => {
            let (lx, ly) = read_local_xy(node, ev.x, ev.y);
            ev.local_x = lx;
            ev.local_y = ly;
            f(ev)
        }
        _ => false,
    }
}

fn attach_pointer_gesture(
    id: ListenerId,
    node: &web_sys::Node,
    target: web_sys::EventTarget,
    cb: GestureCallback,
) -> Option<RegisteredListener> {
    let recognizer = Rc::new(RefCell::new(MultiTouchRecognizer::default()));
    let timer_handle = Rc::new(Cell::new(None));
    let last_mods = Rc::new(Cell::new(Mods::default()));
    let timer_cb = build_long_press_timer_closure(
        node,
        &recognizer,
        &timer_handle,
        &last_mods,
        matches!(cb, GestureCallback::LongPress(_)).then(|| cb.clone()),
    );

    let down_cl = build_down_closure(
        node,
        &recognizer,
        &timer_handle,
        &last_mods,
        timer_cb.as_ref(),
        &cb,
    );
    let move_cl = build_move_closure(node, &recognizer, &timer_handle, &last_mods, &cb);
    let up_cl = build_up_closure(node, &recognizer, &timer_handle, &cb, false);
    let cancel_cl = build_up_closure(node, &recognizer, &timer_handle, &cb, true);

    drop(target.add_event_listener_with_callback("pointerdown", down_cl.as_ref().unchecked_ref()));
    drop(target.add_event_listener_with_callback("pointermove", move_cl.as_ref().unchecked_ref()));
    drop(target.add_event_listener_with_callback("pointerup", up_cl.as_ref().unchecked_ref()));
    drop(
        target
            .add_event_listener_with_callback("pointercancel", cancel_cl.as_ref().unchecked_ref()),
    );

    let mut extra = vec![
        ("pointermove", ListenerClosure::Pointer(move_cl)),
        ("pointerup", ListenerClosure::Pointer(up_cl)),
        ("pointercancel", ListenerClosure::Pointer(cancel_cl)),
    ];
    if let GestureCallback::Pinch(ref pinch_cb) = cb {
        extra.push((
            "wheel",
            ListenerClosure::Wheel(build_ctrl_wheel_pinch(node, &target, pinch_cb)),
        ));
    }

    Some(RegisteredListener {
        id,
        target,
        event_name: "pointerdown",
        listener: ListenerClosure::Pointer(down_cl),
        extra_closures: extra,
        _cleanup: Some(Box::new(TimerCleanup {
            handle: timer_handle,
            _cb: timer_cb,
        })),
    })
}

fn monotonic_now_ms() -> u64 {
    let ms = web_sys::window()
        .and_then(|w| w.performance())
        .map_or(0.0, |p| p.now());
    if ms.is_finite() && ms >= 0.0 {
        ms as u64
    } else {
        0
    }
}

fn build_long_press_timer_closure(
    node: &web_sys::Node,
    recognizer: &Rc<RefCell<MultiTouchRecognizer>>,
    timer_handle: &Rc<Cell<Option<i32>>>,
    last_mods: &Rc<Cell<Mods>>,
    cb_opt: Option<GestureCallback>,
) -> Option<Rc<Closure<dyn FnMut()>>> {
    let cb = cb_opt?;
    let node_ref = node.clone();
    let rec = Rc::clone(recognizer);
    let th = Rc::clone(timer_handle);
    let mods = Rc::clone(last_mods);
    Some(Rc::new(Closure::wrap(Box::new(move || {
        th.set(None);
        let lp = rec
            .borrow_mut()
            .poll_long_press(monotonic_now_ms(), mods.get());
        if let Some(g) = lp {
            let _ = dispatch_recognized(&node_ref, &cb, g);
        }
    }) as Box<dyn FnMut()>)))
}

fn clear_pending_timer(th: &Cell<Option<i32>>) {
    if let Some(id) = th.take() {
        if let Some(w) = web_sys::window() {
            w.clear_timeout_with_handle(id);
        }
    }
}

fn build_down_closure(
    node: &web_sys::Node,
    recognizer: &Rc<RefCell<MultiTouchRecognizer>>,
    timer_handle: &Rc<Cell<Option<i32>>>,
    last_mods: &Rc<Cell<Mods>>,
    timer_cb: Option<&Rc<Closure<dyn FnMut()>>>,
    cb: &GestureCallback,
) -> Closure<dyn FnMut(web_sys::PointerEvent)> {
    let node_ref = node.clone();
    let rec = Rc::clone(recognizer);
    let th = Rc::clone(timer_handle);
    let mods_cell = Rc::clone(last_mods);
    let tcb = timer_cb.cloned();
    let cb = cb.clone();
    Closure::wrap(Box::new(move |ev: web_sys::PointerEvent| {
        let now_ms = monotonic_now_ms();
        let mods = mods_from_pointer(&ev);
        mods_cell.set(mods);
        let g = rec.borrow_mut().pointer_down(
            ev.pointer_id() as u64,
            ev.client_x() as f32,
            ev.client_y() as f32,
            now_ms,
            mods,
        );
        if rec.borrow().active_count() > 1 {
            clear_pending_timer(&th);
        } else if let Some(ref hold_cb) = tcb {
            clear_pending_timer(&th);
            let delay = rec
                .borrow()
                .config()
                .long_press_duration_ms
                .min(i32::MAX as u64) as i32;
            if let Some(w) = web_sys::window() {
                if let Ok(hid) = w.set_timeout_with_callback_and_timeout_and_arguments_0(
                    (**hold_cb).as_ref().unchecked_ref(),
                    delay,
                ) {
                    th.set(Some(hid));
                }
            }
        }
        if let Some(gesture) = g {
            if dispatch_recognized(&node_ref, &cb, gesture) {
                ev.prevent_default();
            }
        }
    }) as Box<dyn FnMut(web_sys::PointerEvent)>)
}

fn build_move_closure(
    node: &web_sys::Node,
    recognizer: &Rc<RefCell<MultiTouchRecognizer>>,
    timer_handle: &Rc<Cell<Option<i32>>>,
    last_mods: &Rc<Cell<Mods>>,
    cb: &GestureCallback,
) -> Closure<dyn FnMut(web_sys::PointerEvent)> {
    let node_ref = node.clone();
    let rec = Rc::clone(recognizer);
    let th = Rc::clone(timer_handle);
    let mods_cell = Rc::clone(last_mods);
    let cb = cb.clone();
    Closure::wrap(Box::new(move |ev: web_sys::PointerEvent| {
        let mods = mods_from_pointer(&ev);
        mods_cell.set(mods);
        let g = rec.borrow_mut().pointer_move(
            ev.pointer_id() as u64,
            ev.client_x() as f32,
            ev.client_y() as f32,
            monotonic_now_ms(),
            mods,
        );
        if let Some(gesture) = g {
            clear_pending_timer(&th);
            if dispatch_recognized(&node_ref, &cb, gesture) {
                ev.prevent_default();
            }
        }
    }) as Box<dyn FnMut(web_sys::PointerEvent)>)
}

fn build_up_closure(
    node: &web_sys::Node,
    recognizer: &Rc<RefCell<MultiTouchRecognizer>>,
    timer_handle: &Rc<Cell<Option<i32>>>,
    cb: &GestureCallback,
    is_cancel: bool,
) -> Closure<dyn FnMut(web_sys::PointerEvent)> {
    let node_ref = node.clone();
    let rec = Rc::clone(recognizer);
    let th = Rc::clone(timer_handle);
    let cb = cb.clone();
    Closure::wrap(Box::new(move |ev: web_sys::PointerEvent| {
        clear_pending_timer(&th);
        let pid = ev.pointer_id() as u64;
        let mods = mods_from_pointer(&ev);
        let g = if is_cancel {
            rec.borrow_mut().pointer_cancel(pid, mods)
        } else {
            rec.borrow_mut().pointer_up(
                pid,
                ev.client_x() as f32,
                ev.client_y() as f32,
                monotonic_now_ms(),
                mods,
            )
        };
        if let Some(gesture) = g {
            if dispatch_recognized(&node_ref, &cb, gesture) {
                ev.prevent_default();
            }
        }
    }) as Box<dyn FnMut(web_sys::PointerEvent)>)
}

fn build_ctrl_wheel_pinch(
    node: &web_sys::Node,
    target: &web_sys::EventTarget,
    cb: &PinchCb,
) -> Closure<dyn FnMut(web_sys::WheelEvent)> {
    let node_ref = node.clone();
    let cb = Rc::clone(cb);
    let closure = Closure::wrap(Box::new(move |ev: web_sys::WheelEvent| {
        if !ev.ctrl_key() {
            return;
        }
        let scale = wheel_delta_scale(&ev);
        let dy_px = (ev.delta_y() as f32) * scale;
        let delta_scale = (1.0 - dy_px * 0.004).clamp(0.5, 2.0);
        let x = ev.client_x() as f32;
        let y = ev.client_y() as f32;
        let (lx, ly) = read_local_xy(&node_ref, x, y);
        let payload = PinchEvent {
            phase: GesturePhase::Update,
            scale: delta_scale,
            delta_scale,
            center_x: x,
            center_y: y,
            local_center_x: lx,
            local_center_y: ly,
            delta_x: 0.0,
            delta_y: 0.0,
            mods: mods_from_mouse(ev.unchecked_ref()),
        };
        if cb(payload) {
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
    closure
}
