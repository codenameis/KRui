#![forbid(unsafe_code)]

use krui_signals::{Callback, Computed, Effect, Scope, Signal, reset_reactive_runtime};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn callback_is_copy_and_disposes_with_scope() {
    reset_reactive_runtime();
    let hits = Signal::new(0_i32);
    let dropped = Rc::new(AtomicUsize::new(0));
    struct DropSpy(Rc<AtomicUsize>);
    impl Drop for DropSpy {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    let spy = DropSpy(dropped.clone());
    let mut cb_opt = None;
    let scope = Scope::with(|| {
        let _keep = spy;
        let cb = Callback::new(move |delta: i32| {
            let _ = &_keep;
            hits.update(|v| *v += delta);
        });
        cb_opt = Some(cb);
        // Verify Copy semantics without cloning
        let copy_a = cb;
        let copy_b = cb;
        copy_a.emit(3);
        copy_b.emit(4);
    });
    assert_eq!(hits.get(), 7);
    let cb = cb_opt.expect("callback created");
    assert!(cb.is_alive());
    assert_eq!(dropped.load(Ordering::SeqCst), 0);

    scope.dispose();
    assert!(!cb.is_alive());
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
    // Disposing makes emit a safe no-op without panicking
    cb.emit(10);
    assert_eq!(hits.get(), 7);

    // No-op callback is inert
    let noop: Callback<()> = Callback::noop();
    assert!(!noop.is_alive());
    noop.call();
}

#[test]
fn computed_and_effect_propagate() {
    reset_reactive_runtime();
    let count = Signal::new(1_i32);
    let doubled = Computed::new(move || count.get() * 2);
    let observed = Rc::new(AtomicUsize::new(0));
    let observed_c = observed.clone();
    let _eff = Effect::new(move || {
        observed_c.store(doubled.get() as usize, Ordering::SeqCst);
    });
    assert_eq!(observed.load(Ordering::SeqCst), 2);
    count.set(5);
    assert_eq!(observed.load(Ordering::SeqCst), 10);
}

#[test]
fn scope_cleanup_creating_signal_during_reset_does_not_panic() {
    reset_reactive_runtime();
    let observed = Rc::new(Cell::new(0_i32));
    let observed_c = Rc::clone(&observed);
    let scope = Scope::new();
    scope.on_cleanup(move || {
        let sig = Signal::new(42_i32);
        observed_c.set(sig.get());
    });
    reset_reactive_runtime();
    assert_eq!(observed.get(), 42);
}
