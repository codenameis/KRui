#![forbid(unsafe_code)]

use krui_signals::{
    Computed, Effect, FrameClock, ReactiveSession, Scope, Signal, debug_stats,
    register_async_poller, reset_reactive_runtime, wake_ui_loop,
};
use krui_ui_reactive::{
    ClickBinding, InputTarget, PointerTarget, WheelTarget, set_session_ui_waker, set_ui_waker,
    shake_transform,
};
use krui_ui_types::{
    KeydownOutcome, PointerButton, PointerEvent, PointerHandler, UiWaker, WheelEvent, WheelHandler,
    clear_prevent_default_key, prevent_default_key, take_prevent_default_key,
};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct CountingUiWaker(AtomicUsize);

impl UiWaker for CountingUiWaker {
    fn wake(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn event_targets_and_prevent_default_work_without_core() {
    clear_prevent_default_key();
    let cb = (|_: String| -> bool { true }).into_input_fn();
    cb("Enter".to_string());
    assert!(take_prevent_default_key());
    assert!(!take_prevent_default_key());

    prevent_default_key();
    assert!(take_prevent_default_key());

    let binding = ClickBinding::from(|| {});
    (binding.action)();
    assert!(binding.can_execute.is_none());

    let ptr = PointerHandler::new(|ev: PointerEvent| {
        assert_eq!(ev.button, PointerButton::Primary);
    });
    (ptr.into_pointer_fn())(PointerEvent::default());

    let wh = WheelHandler::new(|ev: WheelEvent| ev.delta_y > 0.0);
    assert!((wh.into_wheel_fn())(WheelEvent {
        delta_y: 12.0,
        ..WheelEvent::default()
    }));
    assert!(!().into_prevent_default());
}

#[test]
fn frame_clock_shake_and_scope_disposal_return_all_counts_to_baseline() {
    reset_reactive_runtime();
    let mut clock = FrameClock::new();
    let root_sig = Signal::new(10_i32);
    let baseline = debug_stats();

    let scope = Scope::new();
    let (scoped_sig, run_count) = scope.run(|| {
        let s = Signal::new(100_i32);
        let (shake_tx, trigger) = shake_transform(&mut clock, 12.0, 20.0, 0.25);
        trigger.set(true);
        let _ = shake_tx.get();
        let _sp = clock.spring_to(0.0, Signal::new(10.0), 180.0, 20.0);
        let comp = Computed::new(move || root_sig.get() + s.get());
        let runs = Rc::new(Cell::new(0));
        let runs_c = runs.clone();
        let _eff = Effect::new(move || {
            let _ = comp.get();
            runs_c.set(runs_c.get() + 1);
        });
        register_async_poller(|| true);
        (s, runs)
    });

    assert_eq!(run_count.get(), 1);
    assert!(clock.active_callback_count() >= 2);
    let _ = clock.tick(0.05);

    scope.dispose();
    clock.prune_disposed_scopes();
    assert!(!scoped_sig.is_alive());
    assert_eq!(scoped_sig.try_get(), None);
    assert_eq!(clock.active_callback_count(), 0);
    assert_eq!(debug_stats(), baseline);

    root_sig.set(20);
    assert_eq!(run_count.get(), 1);
    root_sig.with(|val| root_sig.set(*val + 1));
    assert_eq!(root_sig.get(), 21);
}

#[test]
fn frame_clock_shake_nan_and_negative_duration_do_not_spin() {
    reset_reactive_runtime();
    let mut clock = FrameClock::new();
    let (tx, trigger) = shake_transform(&mut clock, f32::NAN, f32::INFINITY, -5.0);
    trigger.set(true);
    assert!(clock.has_active_animations());
    let _ = clock.tick(1.0 / 60.0);
    let val = tx.get_untracked();
    assert!(val.translate_x.is_finite() && val.translate_y.is_finite());
    assert!(!clock.has_active_animations());
}

#[test]
fn ui_waker_bridge_forwards_to_active_and_explicit_sessions() {
    let sess = ReactiveSession::new();
    let waker = Arc::new(CountingUiWaker(AtomicUsize::new(0)));
    set_session_ui_waker(&sess, Some(waker.clone()));
    sess.enter(wake_ui_loop);
    assert_eq!(waker.0.load(Ordering::SeqCst), 1);

    let active_waker = Arc::new(CountingUiWaker(AtomicUsize::new(0)));
    sess.enter(|| {
        set_ui_waker(Some(active_waker.clone()));
        wake_ui_loop();
        set_ui_waker(None);
        wake_ui_loop();
    });
    assert_eq!(active_waker.0.load(Ordering::SeqCst), 1);
    assert_eq!(waker.0.load(Ordering::SeqCst), 1);
}
