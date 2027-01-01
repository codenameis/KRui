//! Adversarial review regression tests for `krui-signals` (`Signal::update` re-entrancy & unwind,
//! initial `Effect::new` write flushing, `ScopeId::ROOT` async cleanup, and cyclic `Computed` guard).

#![forbid(unsafe_code)]

use krui_signals::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[test]
fn signal_update_reentrant_get_with_and_set_if_changed_never_panics() {
    reset_reactive_runtime();
    let sig = Signal::new(10_i32);

    // 1. First `.update()` shares `Rc` with `initial_value` (`strong_count == 2`, CoW path):
    //    `sig.get()` inside `update` reads current value `10` without panicking.
    sig.update(|v| {
        let cur = sig.get();
        *v = cur + 5;
    });
    assert_eq!(sig.get(), 15);

    // 2. Re-entrant `sig.update()` inside outer `sig.with()` (`borrow_depth == 1`, CoW path):
    sig.with(|borrowed| {
        sig.update(|v| {
            *v = *borrowed * 2;
        });
    });
    assert_eq!(sig.get(), 30);

    // 3. Unshared in-place `.update()` (`strong_count == 1`): `try_get()` returns `None` cleanly
    //    and `set_if_changed()` returns `false` without `"Signal type mismatch in arena"` panic.
    sig.update(|v| {
        assert_eq!(sig.try_get(), None);
        assert!(!sig.set_if_changed(99));
        *v += 1;
    });
    assert_eq!(sig.get(), 31);
}

#[test]
fn signal_update_panic_in_mutator_or_cow_clone_preserves_valid_typed_value() {
    reset_reactive_runtime();

    #[derive(Debug, Default)]
    struct BombClone {
        value: i32,
        panic_on_clone: Arc<AtomicBool>,
    }
    impl Clone for BombClone {
        fn clone(&self) -> Self {
            if self.panic_on_clone.load(Ordering::SeqCst) {
                panic!("simulated OOM/clone panic");
            }
            Self {
                value: self.value,
                panic_on_clone: self.panic_on_clone.clone(),
            }
        }
    }

    let flag = Arc::new(AtomicBool::new(false));
    let sig = Signal::new(BombClone {
        value: 7,
        panic_on_clone: flag.clone(),
    });
    // 0. Panic inside `Clone::clone` when `borrow_depth == 0` AND `strong_count == 2` (`initial_value` shares `Rc`):
    //    `taken_in_place == true`, so `UpdateSlotGuard` must restore `slot.value` instead of leaving `Rc::new(())`!
    flag.store(true, Ordering::SeqCst);
    let res0 = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        sig.update(|inner| inner.value = 88);
    }));
    assert!(res0.is_err());
    flag.store(false, Ordering::SeqCst);
    assert_eq!(sig.with(|b| b.value), 7);

    // Detach from `initial_value` so `Rc` has strong_count == 1 when unborrowed.
    sig.update(|b| b.value = 11);

    // 1. Panic inside `f` while `borrow_depth == 0` (`taken_in_place == true`):
    //    must NOT leave `Rc::new(())` in the slot!
    let res1 = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        sig.update(|_b| panic!("mutator boom"));
    }));
    assert!(res1.is_err());
    assert_eq!(sig.with(|b| b.value), 11);

    // 2. Panic inside `Clone::clone` on the CoW path (`borrow_depth == 1`):
    //    must clear `updating_signals` and preserve the existing value so subsequent `.update()` works!
    flag.store(true, Ordering::SeqCst);
    sig.with(|b| {
        assert_eq!(b.value, 11);
        let res2 = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            sig.update(|inner| inner.value = 99);
        }));
        assert!(res2.is_err());
    });
    flag.store(false, Ordering::SeqCst);
    sig.update(|b| b.value += 9);
    assert_eq!(sig.with(|b| b.value), 20);
}

#[test]
fn effect_initial_run_signal_set_flushes_downstream_effects_immediately() {
    reset_reactive_runtime();
    let derived_target = Signal::new(0_i32);
    let log = Rc::new(RefCell::new(Vec::new()));
    let log_c = log.clone();
    let _observer = Effect::new(move || {
        log_c.borrow_mut().push(derived_target.get());
    });
    assert_eq!(*log.borrow(), vec![0]);

    let source = Signal::new(42_i32);
    let _writer = Effect::new(move || {
        derived_target.set(source.get());
    });

    assert_eq!(
        *log.borrow(),
        vec![0, 42],
        "Signal::set inside initial Effect::new (outside batch) must flush pending subscribers when tracking unwinds"
    );
}

#[test]
fn dynamic_cyclic_computed_returns_cached_value_without_stack_overflow() {
    reset_reactive_runtime();
    let trigger = Signal::new(false);
    let c2_slot: Rc<Cell<Option<Computed<i32>>>> = Rc::new(Cell::new(None));
    let c2_for_c1 = c2_slot.clone();

    let c1 = Computed::new(move || {
        if trigger.get()
            && let Some(c2) = c2_for_c1.get()
        {
            return c2.get() + 1;
        }
        10
    });
    let c2 = Computed::new(move || if trigger.get() { c1.get() + 1 } else { 20 });
    c2_slot.set(Some(c2));

    assert_eq!(c1.get(), 10);
    assert_eq!(c2.get(), 20);

    // Flipping `trigger` creates a dynamic `c1 <-> c2` cycle; must terminate cleanly without stack overflow.
    trigger.set(true);
    let v1 = c1.get();
    let v2 = c2.get();
    assert!(v1 >= 10 && v2 >= 10);
}

#[test]
fn signal_update_second_call_cross_signal_effect_and_reentrant_set_never_panic_or_clobber() {
    reset_reactive_runtime();
    let sig = Signal::new(1_i32);
    let other = Signal::new(0_i32);
    let observed = Rc::new(RefCell::new(Vec::new()));
    let obs_c = observed.clone();
    let _eff = Effect::new(move || {
        obs_c.borrow_mut().push((other.get(), sig.get()));
    });
    assert_eq!(*observed.borrow(), vec![(0, 1)]);

    // Detach `sig.value` from `sig.initial_value` so `Rc::strong_count == 1` (`InPlace` path).
    sig.update(|v| *v = 2);
    assert_eq!(*observed.borrow(), vec![(0, 1), (0, 2)]);

    // 1. Cross-signal `other.set()` + 2nd-call re-entrant `sig.get()` inside `InPlace` update:
    //    must batch `_eff` until `sig` is restored and never panic!
    sig.update(|v| {
        let _ = sig.get();
        *v = 3;
        other.set(1);
    });
    assert_eq!(sig.get(), 3);
    assert_eq!(*observed.borrow(), vec![(0, 1), (0, 2), (1, 3)]);

    // 2. Re-entrant `sig.set(99)` inside `InPlace` update must supersede `*v` instead of being clobbered:
    sig.update(|v| {
        *v = 50;
        sig.set(99);
        assert_eq!(sig.get(), 99);
    });
    assert_eq!(sig.get(), 99);

    // 3. Re-entrant `sig.reset_to_initial()` inside `InPlace` update must restore `1`:
    sig.update(|v| {
        *v = 77;
        sig.reset_to_initial();
    });
    assert_eq!(sig.get(), 1);
}

#[test]
fn untracked_computed_pull_inside_effect_does_not_flush_stale_glitch() {
    reset_reactive_runtime();
    let src = Signal::new(1_i32);
    let comp = Computed::new(move || src.get() * 10);
    let observed = Rc::new(RefCell::new(Vec::new()));
    let obs_c = observed.clone();
    let _obs = Effect::new(move || {
        obs_c.borrow_mut().push(comp.get());
    });
    assert_eq!(*observed.borrow(), vec![10]);

    let pulled = Rc::new(Cell::new(0));
    let pulled_c = pulled.clone();
    let _writer = Effect::new(move || {
        src.set(2);
        let val = untracked(|| comp.get());
        pulled_c.set(val);
    });

    assert_eq!(pulled.get(), 20);
    assert_eq!(
        *observed.borrow(),
        vec![10, 20],
        "`untracked(|| comp.get())` inside an Effect must never flush `_obs` prematurely with stale value `10`"
    );
}

#[test]
fn disposed_reset_and_cross_session_default_signal_never_panics() {
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    struct DefaultToken(&'static str);

    reset_reactive_runtime();
    let reset_sig = Signal::new(DefaultToken("before-reset"));
    reset_reactive_runtime();
    assert_eq!(reset_sig.get(), DefaultToken::default());

    let sess_a = ReactiveSession::new();
    let sess_b = ReactiveSession::new();
    let sig_a = sess_a.enter(|| Signal::new(DefaultToken("sess-a")));
    sess_b.enter(|| {
        assert_eq!(sig_a.try_get(), None);
        assert_eq!(sig_a.get(), DefaultToken::default());
    });
}

#[test]
fn overflow_tag_zero_sessions_do_not_collide_or_confuse_types() {
    let mut padding = Vec::with_capacity(4_096);
    for _ in 0..4_096 {
        padding.push(ReactiveSession::new());
    }
    let overflow_a = ReactiveSession::new();
    let overflow_b = ReactiveSession::new();

    let sig_str = overflow_a.enter(|| Signal::new("alpha-payload".to_string()));
    let sig_num = overflow_b.enter(|| Signal::new(0xDEAD_BEEF_u64));
    assert_ne!(sig_str.id().generation, sig_num.id().generation);

    overflow_b.enter(|| {
        assert!(!sig_str.is_alive());
        assert_eq!(sig_str.try_get(), None);
        assert_eq!(sig_str.get(), String::new());
        assert_eq!(sig_num.get(), 0xDEAD_BEEF_u64);
    });
    overflow_a.enter(|| {
        assert!(!sig_num.is_alive());
        assert_eq!(sig_num.try_get(), None);
        assert_eq!(sig_num.get(), 0_u64);
        assert_eq!(sig_str.get(), "alpha-payload");
    });

    drop(overflow_a);
    drop(overflow_b);
    drop(padding);
}

#[test]
fn signal_read_signal_and_computed_try_with_returns_none_after_disposal() {
    #[derive(Debug)]
    struct OpaquePayload(i32);

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum LocalStatus {
        Ready,
    }

    reset_reactive_runtime();
    let scope = Scope::new();
    let (sig, ro, comp, status_sig) = scope.run(|| {
        let s = Signal::new(OpaquePayload(42));
        let r = s.read_only();
        let c = Computed::new(|| 7_i32);
        let st = Signal::new(LocalStatus::Ready);
        (s, r, c, st)
    });

    assert_eq!(sig.try_with(|p| p.0), Some(42));
    scope.dispose();
    assert!(sig.try_with(|_| 1).is_none());
    assert!(ro.try_with(|_| 1).is_none());
    assert!(ro.try_with_untracked(|_| 1).is_none());
    assert!(comp.try_with(|_| 1).is_none());
    assert!(status_sig.try_with(|s| *s).is_none());
}

#[test]
fn scope_pause_hierarchy_and_recycle_isolate_paused_state() {
    reset_reactive_runtime();
    let parent = Scope::new();
    let child = parent.run(Scope::new);
    let grand = child.run(Scope::new);

    parent.set_paused(true);
    assert!(is_scope_paused(parent.id()));
    assert!(is_scope_paused(child.id()));
    assert!(is_scope_paused(grand.id()));

    child.set_paused(false);
    assert!(
        is_scope_paused(child.id()),
        "child cannot unpause beneath paused parent"
    );

    child.set_paused(true);
    grand.set_paused(false);
    parent.set_paused(false);
    assert!(!is_scope_paused(parent.id()));
    assert!(is_scope_paused(child.id()));
    assert!(is_scope_paused(grand.id()));

    let recycled_source = Scope::new();
    recycled_source.set_paused(true);
    recycled_source.dispose();
    let fresh = Scope::new();
    assert!(!is_scope_paused(fresh.id()));
}

#[test]
fn signal_set_without_effects_drops_values_immediately_and_reports_zero_retained() {
    use std::sync::atomic::AtomicUsize;

    #[derive(Clone, Debug)]
    struct DropCounter(Arc<AtomicUsize>);
    impl Drop for DropCounter {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    reset_reactive_runtime();
    let drops = Arc::new(AtomicUsize::new(0));
    let scope = Scope::new();
    let sig = scope.run(|| Signal::new(DropCounter(Arc::clone(&drops))));
    for _ in 0..1_000 {
        sig.set(DropCounter(Arc::clone(&drops)));
    }
    assert_eq!(drops.load(Ordering::SeqCst), 999);
    assert_eq!(debug_stats().retained_disposed_fallbacks, 0);
    scope.dispose();
    assert_eq!(drops.load(Ordering::SeqCst), 1_001);
}

#[test]
fn signal_drop_reading_other_signal_never_panics() {
    struct ReentrantDrop(Signal<i32>, Rc<Cell<i32>>);
    impl Clone for ReentrantDrop {
        fn clone(&self) -> Self {
            Self(self.0, Rc::clone(&self.1))
        }
    }
    impl Drop for ReentrantDrop {
        fn drop(&mut self) {
            self.1.set(self.0.get());
        }
    }

    reset_reactive_runtime();
    let other = Signal::new(42_i32);
    let seen = Rc::new(Cell::new(0_i32));
    let scope = Scope::new();
    scope.run(|| {
        let sig = Signal::new(ReentrantDrop(other, Rc::clone(&seen)));
        sig.set(ReentrantDrop(other, Rc::clone(&seen)));
        sig.set(ReentrantDrop(other, Rc::clone(&seen)));
        assert_eq!(seen.get(), 42);
        seen.set(0);
        sig.reset_to_initial();
        assert_eq!(seen.get(), 42);
        seen.set(0);
        let _ = sig.try_with(|_| {
            sig.set(ReentrantDrop(other, Rc::clone(&seen)));
            seen.set(0);
            sig.update(|_| {});
            assert_eq!(seen.get(), 42);
        });
    });
    seen.set(0);
    scope.dispose();
    assert_eq!(seen.get(), 42);
}

#[test]
fn root_signal_drop_reading_other_signal_does_not_abort_on_thread_exit() {
    struct ReentrantDrop(Signal<i32>, Rc<Cell<i32>>);
    impl Clone for ReentrantDrop {
        fn clone(&self) -> Self {
            Self(self.0, Rc::clone(&self.1))
        }
    }
    impl Drop for ReentrantDrop {
        fn drop(&mut self) {
            self.1.set(self.0.get());
        }
    }

    let handle = std::thread::spawn(|| {
        reset_reactive_runtime();
        let other = Signal::new(42_i32);
        let seen = Rc::new(Cell::new(0_i32));
        let _root_sig = Signal::new(ReentrantDrop(other, seen));
    });
    assert!(handle.join().is_ok());
}

#[test]
fn session_reset_drop_reading_signal_does_not_borrow_mut_panic() {
    struct ReadOnDrop(Signal<i32>, Rc<Cell<i32>>);
    impl Clone for ReadOnDrop {
        fn clone(&self) -> Self {
            Self(self.0, Rc::clone(&self.1))
        }
    }
    impl Drop for ReadOnDrop {
        fn drop(&mut self) {
            self.1.set(self.0.get());
        }
    }

    let sess = ReactiveSession::new();
    let seen = Rc::new(Cell::new(-1_i32));
    sess.enter(|| {
        let target = Signal::new(99_i32);
        let _holder = Signal::new(ReadOnDrop(target, Rc::clone(&seen)));
    });
    sess.reset();
    assert_eq!(seen.get(), 0);
}

#[test]
fn register_scope_cleanup_from_other_session_attaches_to_target_session() {
    let sess_a = ReactiveSession::new();
    let sess_b = ReactiveSession::new();
    let ran = Rc::new(Cell::new(false));
    let ran_c = Rc::clone(&ran);

    let scope_a = sess_a.enter(Scope::new);
    sess_b.enter(|| {
        scope_a.on_cleanup(move || ran_c.set(true));
    });
    sess_b.reset();
    assert!(!ran.get(), "cleanup must not attach to sess_b");

    sess_a.enter(|| scope_a.dispose());
    assert!(ran.get(), "cleanup must run when target scope_a disposes");
}

#[test]
fn cow_signal_update_panic_unwind_clears_overridden_during_update() {
    reset_reactive_runtime();
    let sig = Signal::new(10_i32);
    sig.with(|borrowed| {
        assert_eq!(*borrowed, 10);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            sig.update(|v| {
                sig.set(20);
                *v = 30;
                panic!("cow unwind");
            });
        }));
        assert!(res.is_err());
    });
    assert_eq!(sig.get(), 10);
    sig.update(|v| *v += 5);
    assert_eq!(sig.get(), 15);
}

#[test]
fn borrow_scoped_signal_set_invalidates_computed_without_stale_glitch() {
    reset_reactive_runtime();
    let sig = Signal::new(1_i32);
    let doubled = Computed::new(move || sig.get() * 2);
    let observed = Rc::new(RefCell::new(Vec::new()));
    let obs_c = Rc::clone(&observed);
    let _eff = Effect::new(move || {
        obs_c.borrow_mut().push(doubled.get());
    });
    assert_eq!(*observed.borrow(), vec![2]);

    sig.with(|_| {
        sig.set(2);
        assert_eq!(
            doubled.get(),
            4,
            "Computed read inside sig.with() after sig.set() must not return stale value"
        );
        assert_eq!(
            *observed.borrow(),
            vec![2],
            "Subscriber flush must remain deferred until outer borrow exits"
        );
    });
    assert_eq!(*observed.borrow(), vec![2, 4]);
}

#[test]
fn effect_teardown_panic_unwind_keeps_tracking_clean() {
    reset_reactive_runtime();
    let trigger = Signal::new(0_i32);
    let should_panic = Rc::new(Cell::new(false));
    let runs = Rc::new(Cell::new(0_usize));
    let sp_c = Rc::clone(&should_panic);
    let runs_c = Rc::clone(&runs);
    let _eff = Effect::new(move || {
        let _v = trigger.get();
        runs_c.set(runs_c.get() + 1);
        let flag = Rc::clone(&sp_c);
        Scope::current().on_cleanup(move || {
            if flag.get() {
                panic!("teardown boom");
            }
        });
    });
    assert_eq!(runs.get(), 1);

    should_panic.set(true);
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        trigger.set(1);
    }));
    assert!(res.is_err());

    let probe = Signal::new(10_i32);
    let probe_seen = Rc::new(Cell::new(0_i32));
    let ps_c = Rc::clone(&probe_seen);
    let _after = Effect::new(move || {
        ps_c.set(probe.get());
    });
    assert_eq!(probe_seen.get(), 10);
    probe.set(25);
    assert_eq!(probe_seen.get(), 25);
}

#[test]
fn acyclic_fan_out_above_ten_thousand_flushes_every_subscriber() {
    reset_reactive_runtime();
    let src = Signal::new(1_i32);
    let total = Rc::new(Cell::new(0_usize));
    let mut effects = Vec::with_capacity(10_050);
    for _ in 0..10_050 {
        let t = Rc::clone(&total);
        effects.push(Effect::new(move || {
            if src.get() == 2 {
                t.set(t.get() + 1);
            }
        }));
    }
    assert_eq!(total.get(), 0);
    src.set(2);
    assert_eq!(total.get(), 10_050);
    drop(effects);
}

#[test]
fn session_wake_handle_drop_task_calls_wake_without_deadlock() {
    use std::sync::atomic::AtomicUsize;

    struct WakeOnDrop {
        handle: SessionWakeHandle,
        drops: Arc<AtomicUsize>,
    }

    impl Drop for WakeOnDrop {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Ordering::SeqCst);
            self.handle.wake();
            self.handle.post_to_ui(|| {});
        }
    }

    let sess = ReactiveSession::new();
    let handle = sess.wake_handle();
    let drops = Arc::new(AtomicUsize::new(0));
    let guard = WakeOnDrop {
        handle: handle.clone(),
        drops: Arc::clone(&drops),
    };
    handle.post_to_ui(move || {
        let _keep = guard;
    });
    sess.reset();
    assert_eq!(drops.load(Ordering::SeqCst), 1);

    let guard2 = WakeOnDrop {
        handle: handle.clone(),
        drops: Arc::clone(&drops),
    };
    handle.post_to_ui(move || {
        let _keep = guard2;
    });
    drop(sess);
    assert_eq!(drops.load(Ordering::SeqCst), 2);
}
