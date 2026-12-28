//! Write, update, default-fallback read, and clone helpers for [`Signal`].

use crate::Signal;
use crate::runtime::{self, RUNTIME, ensure_signal_up_to_date, flush_pending_subscribers};
use crate::signal_ops::{SignalReadGuard, record_active_subscription, store_value_in_slot};
use crate::update_guard::{
    InPlaceUpdateGuard, UpdateAcquire, UpdatingFlagGuard, acquire_signal_for_update,
    finish_signal_update,
};
use std::any::Any;
use std::rc::Rc;

impl<T: 'static> Signal<T> {
    /// Replaces the signal's value and schedules dependent subscribers.
    ///
    /// Reuses the underlying heap allocation in-place when unshared, and safely no-ops if disposed.
    pub fn set(self, new_value: T) {
        self.write_and_notify(new_value, false);
    }

    pub(crate) fn set_computed_output(self, new_value: T) {
        self.write_and_notify(new_value, true);
    }

    fn write_and_notify(self, new_value: T, allow_during_borrow: bool) {
        let Ok((should_flush, replaced)) = RUNTIME.try_with(|rt| {
            let mut rt = rt.borrow_mut();
            if !rt.is_signal_alive(self.id) {
                return (false, None);
            }
            let updating_this = rt.updating_signals.contains(&self.id);
            let slot_idx = self.id.index as usize;
            let replaced = if !rt.initial_values.contains_key(&self.id.index) {
                let prev = std::mem::replace(&mut rt.signals[slot_idx].value, Rc::new(new_value));
                rt.initial_values.insert(self.id.index, prev);
                None
            } else {
                Some(store_value_in_slot(&mut rt.signals[slot_idx], new_value))
            };
            let slot = &mut rt.signals[slot_idx];
            if updating_this {
                slot.flags.set_overridden_during_update(true);
                return (false, replaced);
            }
            if !allow_during_borrow && slot.borrow_depth > 0 {
                slot.flags.set_deferred_notify(true);
                return (false, replaced);
            }
            rt.notify_signal_changed(self.id);
            (rt.can_flush_immediately(), replaced)
        }) else {
            return;
        };
        match replaced {
            Some(crate::signal_ops::ReplacedSlotValue::Direct(v)) => drop(v),
            Some(crate::signal_ops::ReplacedSlotValue::Erased(r)) => drop(r),
            None => {}
        }

        if should_flush {
            flush_pending_subscribers();
        }
    }

    /// Replaces the signal's value **only if `new_value != current_value` (`PartialEq`)**.
    pub fn set_if_changed(self, new_value: T) -> bool
    where
        T: PartialEq,
    {
        self.write_if_changed_internal(new_value, false)
    }

    pub(crate) fn set_computed_output_if_changed(self, new_value: T) -> bool
    where
        T: PartialEq,
    {
        self.write_if_changed_internal(new_value, true)
    }

    fn write_if_changed_internal(self, new_value: T, allow_during_borrow: bool) -> bool
    where
        T: PartialEq,
    {
        let current_rc = RUNTIME
            .try_with(|rt| {
                let rt = rt.borrow();
                (rt.is_signal_alive(self.id)
                    && !rt.signals[self.id.index as usize]
                        .flags
                        .is_updating_in_place())
                .then(|| rt.signals[self.id.index as usize].value.clone())
            })
            .ok()
            .flatten();
        let Some(cur_any) = current_rc else {
            return false;
        };
        let Some(cur_ref) = cur_any.downcast_ref::<T>() else {
            return false;
        };
        if *cur_ref == new_value {
            return false;
        }
        drop(cur_any);
        self.write_and_notify(new_value, allow_during_borrow);
        true
    }

    /// Restores this signal losslessly back to its original initial value and notifies subscribers.
    ///
    /// Preserves arbitrary structs and strings of any length without truncation.
    pub fn reset_to_initial(self) {
        let Ok((should_flush, replaced)) = RUNTIME.try_with(|rt| {
            let mut rt = rt.borrow_mut();
            if !rt.is_signal_alive(self.id) {
                return (false, None);
            }
            let updating_this = rt.updating_signals.contains(&self.id);
            let slot_idx = self.id.index as usize;
            let replaced = rt
                .initial_values
                .get(&self.id.index)
                .cloned()
                .map(|init_rc| std::mem::replace(&mut rt.signals[slot_idx].value, init_rc));
            let slot = &mut rt.signals[slot_idx];
            if updating_this {
                slot.flags.set_overridden_during_update(true);
                return (false, replaced);
            }
            if slot.borrow_depth > 0 {
                slot.flags.set_deferred_notify(true);
                return (false, replaced);
            }
            rt.notify_signal_changed(self.id);
            (rt.can_flush_immediately(), replaced)
        }) else {
            return;
        };
        drop(replaced);

        if should_flush {
            flush_pending_subscribers();
        }
    }

    /// Mutates the signal's value in-place with zero cloning when unshared, and schedules subscribers.
    ///
    /// Batches subscriber notifications until `f` finishes, preserves re-entrant `set()` /
    /// `reset_to_initial()` overrides, falls back to CoW if an active `with()` borrow exists,
    /// and restores ownership via an RAII guard even if `f` unwinds.
    ///
    /// While executing on the zero-clone in-place path, re-entrant `try_get()`/`try_with()` calls
    /// return `None` and re-entrant `get()`/`with()` falls back to the initial value unless
    /// overridden by `set()` inside `f`; read `&mut T` directly inside the closure instead.
    pub fn update(self, f: impl FnOnce(&mut T))
    where
        T: Clone,
    {
        if RUNTIME
            .try_with(|rt| rt.borrow_mut().batch_depth += 1)
            .is_err()
        {
            return;
        }
        let _batch_guard = runtime::BatchDepthGuard {
            flush_on_zero: true,
        };
        match acquire_signal_for_update::<T>(self.id) {
            UpdateAcquire::None => return,
            UpdateAcquire::InPlace(typed_rc) => {
                let mut guard = InPlaceUpdateGuard {
                    sig_id: self.id,
                    held_rc: Some(typed_rc),
                };
                if let Some(unique_ref) = guard.held_rc.as_mut().and_then(Rc::get_mut) {
                    f(unique_ref);
                }
                drop(guard);
            }
            UpdateAcquire::Cow(typed_rc) => {
                let flag_guard = UpdatingFlagGuard {
                    sig_id: self.id,
                    prev_val: Some(Rc::clone(&typed_rc) as Rc<dyn Any>),
                };
                let mut cow_copy = (*typed_rc).clone();
                drop(typed_rc);
                f(&mut cow_copy);
                drop(flag_guard);
                let prev_val = RUNTIME
                    .try_with(|rt| {
                        let mut rt_mut = rt.borrow_mut();
                        if rt_mut.is_signal_alive(self.id) {
                            let slot = &mut rt_mut.signals[self.id.index as usize];
                            let prev = if !slot.flags.is_overridden_during_update() {
                                Some(std::mem::replace(&mut slot.value, Rc::new(cow_copy)))
                            } else {
                                None
                            };
                            slot.flags.set_overridden_during_update(false);
                            prev
                        } else {
                            None
                        }
                    })
                    .ok()
                    .flatten();
                drop(prev_val);
            }
        }
        finish_signal_update(self.id);
    }
}

impl<T: Default + 'static> Signal<T> {
    /// Reads the signal's value via a closure and subscribes the currently executing `Computed` or `Effect`.
    ///
    /// Releases the internal `RUNTIME` borrow before invoking `f` so re-entrant reads/writes never panic.
    /// Returns the result evaluated against `T::default()` if disposed or mismatched across sessions.
    pub fn with<R>(self, f: impl FnOnce(&T) -> R) -> R {
        self.with_inner(true, f)
    }

    /// Reads the signal's value without subscribing the currently active effect or computed.
    pub fn with_untracked<R>(self, f: impl FnOnce(&T) -> R) -> R {
        self.with_inner(false, f)
    }

    fn with_inner<R>(self, track: bool, f: impl FnOnce(&T) -> R) -> R {
        ensure_signal_up_to_date(self.id);
        let fetched = RUNTIME
            .try_with(|rt| {
                let mut rt = rt.borrow_mut();
                if !rt.is_signal_alive(self.id) {
                    return None;
                }
                if track {
                    record_active_subscription(&mut rt, self.id);
                }
                let slot_idx = self.id.index as usize;
                if rt.signals[slot_idx].flags.is_updating_in_place() {
                    return if rt.signals[slot_idx].flags.is_overridden_during_update() {
                        Some((rt.signals[slot_idx].value.clone(), false))
                    } else {
                        rt.initial_values
                            .get(&self.id.index)
                            .cloned()
                            .map(|v| (v, false))
                    };
                }
                let slot = &mut rt.signals[slot_idx];
                slot.borrow_depth += 1;
                Some((slot.value.clone(), true))
            })
            .ok()
            .flatten();

        let Some((val_rc, is_live)) = fetched else {
            return f(&T::default());
        };
        let _read_guard = is_live.then_some(SignalReadGuard { id: self.id });
        match val_rc.downcast_ref::<T>() {
            Some(val_ref) => f(val_ref),
            None => f(&T::default()),
        }
    }
}

impl<T: Clone + 'static> Signal<T> {
    /// Returns `Some(value)` if this signal is alive, or `None` if its owning `Scope` was disposed.
    pub fn try_get(self) -> Option<T> {
        self.try_with(T::clone)
    }
}

impl<T: Clone + Default + 'static> Signal<T> {
    /// Clones and returns the current value, subscribing the active `Computed` or `Effect`.
    pub fn get(self) -> T {
        self.with(T::clone)
    }

    /// Clones and returns the current value without subscribing.
    pub fn get_untracked(self) -> T {
        self.with_untracked(T::clone)
    }
}
