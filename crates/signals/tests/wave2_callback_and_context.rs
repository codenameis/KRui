#![forbid(unsafe_code)]

use krui_signals::{
    Callback, FrameClock, Scope, Signal, computed, effect, on_frame, provide_service,
    reset_reactive_runtime, signal, use_service, use_service_or_default, with_service,
};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Debug, PartialEq, Eq)]
struct AuthToken(String);

impl Default for AuthToken {
    fn default() -> Self {
        Self("guest".to_string())
    }
}

#[test]
fn callback_is_copy_and_disposes_with_scope() {
    reset_reactive_runtime();
    let hits = signal(0_i32);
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
fn scope_service_context_hooks_and_on_frame_work_together() {
    reset_reactive_runtime();
    let count = signal(1_i32);
    let doubled = computed(move || count.get() * 2);
    let observed = Rc::new(AtomicUsize::new(0));
    let observed_c = observed.clone();
    let _eff = effect(move || {
        observed_c.store(doubled.get() as usize, Ordering::SeqCst);
    });
    assert_eq!(observed.load(Ordering::SeqCst), 2);
    count.set(5);
    assert_eq!(observed.load(Ordering::SeqCst), 10);

    let root_default: AuthToken = use_service_or_default();
    assert_eq!(root_default.0, "guest");

    provide_service(AuthToken("root-jwt".to_string()));
    let got_root: Option<AuthToken> = use_service();
    assert_eq!(got_root, Some(AuthToken("root-jwt".to_string())));

    let child_seen = with_service(AuthToken("child-jwt".to_string()), || {
        use_service::<AuthToken>()
    });
    assert_eq!(child_seen, Some(AuthToken("child-jwt".to_string())));
    // Parent scope keeps its own binding
    assert_eq!(
        use_service::<AuthToken>(),
        Some(AuthToken("root-jwt".to_string()))
    );

    let dt_sum = signal(0.0_f32);
    let frame_scope = Scope::with(|| {
        on_frame(move |dt| {
            dt_sum.update(|v| *v += dt);
        });
    });
    let mut clock = FrameClock::new();
    clock.tick(0.016);
    clock.tick(0.016);
    assert!((dt_sum.get() - 0.032).abs() < 1e-5);

    frame_scope.dispose();
    clock.tick(0.016);
    assert!((dt_sum.get() - 0.032).abs() < 1e-5);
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
