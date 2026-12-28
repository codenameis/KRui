//! Regression tests for Wave 2 lazy effect `run_scope` and sparse signal `initial_values`.

#![forbid(unsafe_code)]

use krui_signals::{
    Effect, Scope, Signal, debug_stats, provide_shared, reset_reactive_runtime, use_shared,
};
use std::cell::Cell;
use std::rc::Rc;

#[test]
fn simple_effects_and_use_shared_allocate_zero_child_scopes() {
    reset_reactive_runtime();
    provide_shared(77_i32);
    let sig = Signal::new(0_i32);
    let acc = Rc::new(Cell::new(0_i32));
    let mut effects = Vec::with_capacity(1_000);
    for _ in 0..1_000 {
        let acc_c = Rc::clone(&acc);
        effects.push(Effect::new(move || {
            let bonus = use_shared::<i32>().unwrap_or(0);
            acc_c.set(acc_c.get().wrapping_add(sig.get() + bonus));
        }));
    }
    assert_eq!(debug_stats().live_scopes, 0);
    for step in 1..=50 {
        sig.set(step);
    }
    assert_eq!(
        debug_stats().live_scopes,
        0,
        "1000 simple effects reading signals and shared context must allocate 0 child ScopeSlots"
    );
    drop(effects);
}

#[test]
fn effect_with_cleanup_or_nested_signal_materializes_and_disposes_run_scope() {
    reset_reactive_runtime();
    let owner = Scope::new();
    let trigger = Signal::new(0_i32);
    let cleanups = Rc::new(Cell::new(0_usize));
    let nested_val = Rc::new(Cell::new(0_i32));

    let cleanups_c = Rc::clone(&cleanups);
    let nested_c = Rc::clone(&nested_val);
    let _eff = owner.run(move || {
        Effect::new(move || {
            let v = trigger.get();
            let inner = Signal::new(v * 10);
            nested_c.set(inner.get());
            let cc = Rc::clone(&cleanups_c);
            Scope::current().on_cleanup(move || cc.set(cc.get() + 1));
        })
    });
    assert_eq!(debug_stats().live_scopes, 2); // owner + materialized run_scope
    assert_eq!(nested_val.get(), 0);
    assert_eq!(cleanups.get(), 0);

    trigger.set(2);
    assert_eq!(cleanups.get(), 1);
    assert_eq!(nested_val.get(), 20);
    assert_eq!(debug_stats().live_scopes, 2);

    owner.dispose();
    assert_eq!(cleanups.get(), 2);
    assert_eq!(debug_stats().live_scopes, 0);
}

#[test]
fn sparse_initial_values_preserve_reset_and_update_semantics() {
    reset_reactive_runtime();
    let sig = Signal::new(10_i32);
    // Never mutated -> reset_to_initial is a safe no-op returning 10.
    sig.reset_to_initial();
    assert_eq!(sig.get(), 10);

    sig.set(25);
    assert_eq!(sig.get(), 25);
    sig.reset_to_initial();
    assert_eq!(sig.get(), 10);

    // 1st update (CoW) and 2nd update (InPlace) preserve initial value for re-entrant read & reset.
    let s2 = Signal::new(String::from("init"));
    s2.update(|s| s.push_str("-a"));
    assert_eq!(s2.get(), "init-a");
    let seen_during_inplace = Rc::new(std::cell::RefCell::new(String::new()));
    let seen_c = Rc::clone(&seen_during_inplace);
    s2.update(|s| {
        s.push_str("-b");
        *seen_c.borrow_mut() = s2.get();
    });
    assert_eq!(*seen_during_inplace.borrow(), "init");
    assert_eq!(s2.get(), "init-a-b");
    s2.reset_to_initial();
    assert_eq!(s2.get(), "init");
}
