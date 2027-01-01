//! Signal slot allocation, read/update guards, write/notify paths, and clone helpers for [`Signal`].

use crate::Signal;
use crate::arena::{SignalFlags, SignalSlot, TrackingFrame, empty_any_rc};
use crate::runtime::{
    self, RUNTIME, ReactiveRuntime, ScopeId, SignalId, SubscriberId, ensure_signal_up_to_date,
    flush_pending_subscribers,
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
            let defer_flush = !allow_during_borrow && slot.borrow_depth > 0;
            if defer_flush {
                slot.flags.set_deferred_notify(true);
            }
            // [Domain Why]: Always invalidate downstream Computed nodes immediately on write
            // so reads inside `with()` never observe stale Clean values; only defer flushing.
            rt.notify_signal_changed(self.id);
            (!defer_flush && rt.can_flush_immediately(), replaced)
        }) else {
            return;
        };
        match replaced {
            Some(ReplacedSlotValue::Direct(v)) => drop(v),
            Some(ReplacedSlotValue::Erased(r)) => drop(r),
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
            let defer_flush = slot.borrow_depth > 0;
            if defer_flush {
                slot.flags.set_deferred_notify(true);
            }
            rt.notify_signal_changed(self.id);
            (!defer_flush && rt.can_flush_immediately(), replaced)
        }) else {
            return;
        };
        drop(replaced);
        if should_flush {
            flush_pending_subscribers();
        }
    }

    /// Mutates the signal's value in-place with zero cloning when unshared, and schedules subscribers.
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

pub(crate) fn allocate_signal_slot(
    rt: &mut ReactiveRuntime,
    value_rc: Rc<dyn Any>,
    producer: Option<SubscriberId>,
    is_frame_driven: bool,
) -> SignalId {
    let flags = SignalFlags::new(is_frame_driven);
    let zero_sub = SubscriberId {
        index: 0,
        generation: 0,
    };
    let id = if let Some(idx) = rt.free_signals.pop() {
        rt.initial_values.remove(&idx);
        let slot = &mut rt.signals[idx as usize];
        let generation = slot.generation;
        slot.flags = flags;
        slot.value = value_rc;
        slot.producer = producer;
        slot.subscribers.clear();
        slot.last_subscribed_sub = zero_sub;
        slot.last_subscribed_run_id = 0;
        slot.borrow_depth = 0;
        SignalId {
            index: idx,
            generation,
        }
    } else {
        let generation = rt.alloc_fresh_gen();
        if generation == 0 {
            return SignalId {
                index: u32::MAX,
                generation: 0,
            };
        }
        let idx = rt.signals.len() as u32;
        rt.signals.push(SignalSlot {
            generation,
            borrow_depth: 0,
            flags,
            value: value_rc,
            producer,
            subscribers: Vec::new(),
            last_subscribed_sub: zero_sub,
            last_subscribed_run_id: 0,
        });
        SignalId {
            index: idx,
            generation,
        }
    };
    if let Some(prod_id) = producer
        && rt.is_subscriber_alive(prod_id)
    {
        rt.subscribers[prod_id.index as usize].produced_signal = Some(id);
    }
    let scope_id = rt.active_scope_id_mut();
    if scope_id != ScopeId::ROOT
        && let Some(scope_slot) = rt.scopes.get_mut(scope_id.index as usize)
        && scope_slot.alive
        && scope_slot.generation == scope_id.generation
    {
        scope_slot.owned_signals.push(id);
    }
    id
}

pub(crate) struct SignalReadGuard {
    pub(crate) id: SignalId,
}

impl Drop for SignalReadGuard {
    fn drop(&mut self) {
        let should_flush = RUNTIME
            .try_with(|rt| {
                let Ok(mut rt_mut) = rt.try_borrow_mut() else {
                    return false;
                };
                if !rt_mut.is_signal_alive(self.id) {
                    return false;
                }
                let deferred = {
                    let slot = &mut rt_mut.signals[self.id.index as usize];
                    slot.borrow_depth = slot.borrow_depth.saturating_sub(1);
                    if slot.borrow_depth == 0 && slot.flags.is_deferred_notify() {
                        slot.flags.set_deferred_notify(false);
                        true
                    } else {
                        false
                    }
                };
                deferred && rt_mut.can_flush_immediately() && !std::thread::panicking()
            })
            .unwrap_or(false);
        if should_flush {
            flush_pending_subscribers();
        }
    }
}

enum ReplacedSlotValue<T> {
    Direct(T),
    Erased(Rc<dyn Any>),
}

fn store_value_in_slot<T: 'static>(slot: &mut SignalSlot, new_value: T) -> ReplacedSlotValue<T> {
    let prev = std::mem::replace(&mut slot.value, empty_any_rc());
    match Rc::downcast::<T>(prev) {
        Ok(mut typed_rc) => {
            if Rc::strong_count(&typed_rc) == 1
                && let Some(mut_ref) = Rc::get_mut(&mut typed_rc)
            {
                let old_val = std::mem::replace(mut_ref, new_value);
                slot.value = typed_rc;
                return ReplacedSlotValue::Direct(old_val);
            }
            slot.value = Rc::new(new_value);
            ReplacedSlotValue::Erased(typed_rc)
        }
        Err(other) => {
            slot.value = Rc::new(new_value);
            ReplacedSlotValue::Erased(other)
        }
    }
}

pub(crate) fn record_active_subscription(rt: &mut ReactiveRuntime, sig_id: SignalId) {
    let Some(&TrackingFrame {
        sub_id,
        run_id,
        had_nested,
    }) = rt.tracking_stack.last()
    else {
        return;
    };
    if !rt.is_subscriber_alive(sub_id) {
        return;
    }
    let (already_subscribed, upstream_prod) = {
        let slot = &rt.signals[sig_id.index as usize];
        let dup = if slot.last_subscribed_run_id != 0
            && slot.last_subscribed_sub == sub_id
            && slot.last_subscribed_run_id == run_id
        {
            true
        } else if had_nested {
            slot.subscribers.contains(&sub_id)
        } else {
            false
        };
        (dup, slot.producer)
    };
    let upstream_depth = upstream_prod
        .filter(|&p| rt.is_subscriber_alive(p))
        .map(|p| rt.subscribers[p.index as usize].depth)
        .unwrap_or(0);
    if !already_subscribed {
        let slot = &mut rt.signals[sig_id.index as usize];
        slot.subscribers.push(sub_id);
        slot.last_subscribed_sub = sub_id;
        slot.last_subscribed_run_id = run_id;
        rt.subscribers[sub_id.index as usize]
            .dependencies
            .push(sig_id);
    }
    let mut raised = false;
    let sub_slot = &mut rt.subscribers[sub_id.index as usize];
    if !sub_slot.kind.is_effect() {
        let next_depth = sub_slot.depth.max(upstream_depth.saturating_add(1));
        if next_depth > sub_slot.depth {
            sub_slot.depth = next_depth;
            raised = true;
        }
    }
    if raised {
        rt.propagate_depth_from(sub_id);
    }
}

enum UpdateAcquire<T> {
    None,
    InPlace(Rc<T>),
    Cow(Rc<T>),
}

struct UpdatingFlagGuard {
    sig_id: SignalId,
    prev_val: Option<Rc<dyn Any>>,
}

impl Drop for UpdatingFlagGuard {
    fn drop(&mut self) {
        let id = self.sig_id;
        let prev_val = self.prev_val.take();
        let panicking = std::thread::panicking();
        let dropped = RUNTIME
            .try_with(|rt| {
                let Ok(mut rt_mut) = rt.try_borrow_mut() else {
                    return prev_val;
                };
                if let Some(pos) = rt_mut.updating_signals.iter().position(|s| *s == id) {
                    rt_mut.updating_signals.swap_remove(pos);
                }
                if panicking && rt_mut.is_signal_alive(id) {
                    let slot = &mut rt_mut.signals[id.index as usize];
                    slot.flags.set_overridden_during_update(false);
                    return prev_val.map(|v| std::mem::replace(&mut slot.value, v));
                }
                prev_val
            })
            .ok()
            .flatten();
        drop(dropped);
    }
}

struct InPlaceUpdateGuard<T: 'static> {
    sig_id: SignalId,
    held_rc: Option<Rc<T>>,
}

impl<T: 'static> Drop for InPlaceUpdateGuard<T> {
    fn drop(&mut self) {
        let restored: Option<Rc<dyn Any>> = self.held_rc.take().map(|r| r as Rc<dyn Any>);
        let id = self.sig_id;
        let dropped_old = RUNTIME
            .try_with(|rt| {
                let Ok(mut rt_mut) = rt.try_borrow_mut() else {
                    return restored;
                };
                if let Some(pos) = rt_mut.updating_signals.iter().position(|s| *s == id) {
                    rt_mut.updating_signals.swap_remove(pos);
                }
                if !rt_mut.is_signal_alive(id) {
                    return restored;
                }
                let slot = &mut rt_mut.signals[id.index as usize];
                slot.flags.set_updating_in_place(false);
                let keep_override =
                    slot.flags.is_overridden_during_update() && !std::thread::panicking();
                slot.flags.set_overridden_during_update(false);
                if !keep_override {
                    restored.map(|v| std::mem::replace(&mut slot.value, v))
                } else {
                    restored
                }
            })
            .ok()
            .flatten();
        drop(dropped_old);
    }
}

fn acquire_signal_for_update<T: Clone + 'static>(id: SignalId) -> UpdateAcquire<T> {
    RUNTIME.with(|rt| {
        let mut rt_mut = rt.borrow_mut();
        if !rt_mut.is_signal_alive(id) || rt_mut.updating_signals.contains(&id) {
            return UpdateAcquire::None;
        }
        rt_mut.updating_signals.push(id);
        if !rt_mut.initial_values.contains_key(&id.index) {
            let init = Rc::clone(&rt_mut.signals[id.index as usize].value);
            rt_mut.initial_values.insert(id.index, init);
        }
        let slot = &mut rt_mut.signals[id.index as usize];
        slot.flags.set_overridden_during_update(false);
        if slot.borrow_depth == 0 && Rc::strong_count(&slot.value) == 1 {
            let raw = std::mem::replace(&mut slot.value, empty_any_rc());
            match Rc::downcast::<T>(raw) {
                Ok(typed_rc) => {
                    slot.flags.set_updating_in_place(true);
                    UpdateAcquire::InPlace(typed_rc)
                }
                Err(orig) => {
                    slot.value = orig;
                    rt_mut.updating_signals.pop();
                    UpdateAcquire::None
                }
            }
        } else {
            match Rc::downcast::<T>(slot.value.clone()) {
                Ok(typed_rc) => UpdateAcquire::Cow(typed_rc),
                Err(_) => {
                    rt_mut.updating_signals.pop();
                    UpdateAcquire::None
                }
            }
        }
    })
}

fn finish_signal_update(id: SignalId) {
    let should_flush = RUNTIME.with(|rt| {
        let mut rt = rt.borrow_mut();
        if !rt.is_signal_alive(id) {
            return false;
        }
        let defer_flush = rt.signals[id.index as usize].borrow_depth > 0;
        if defer_flush {
            rt.signals[id.index as usize]
                .flags
                .set_deferred_notify(true);
        }
        rt.notify_signal_changed(id);
        !defer_flush && rt.can_flush_immediately()
    });
    if should_flush {
        flush_pending_subscribers();
    }
}
