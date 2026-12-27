//! Low-level `SignalSlot` read guards, in-place `Rc` storage reuse, and dependency subscription recording.

use crate::arena::{empty_any_rc, SignalFlags, SignalSlot, TrackingFrame};
use crate::runtime::{
    flush_pending_subscribers, ReactiveRuntime, ScopeId, SignalId, SubscriberId, RUNTIME,
};
use std::any::Any;
use std::rc::Rc;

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
        let gen = rt.alloc_fresh_gen();
        if gen == 0 {
            return SignalId {
                index: u32::MAX,
                generation: 0,
            };
        }
        let idx = rt.signals.len() as u32;
        rt.signals.push(SignalSlot {
            generation: gen,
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
            generation: gen,
        }
    };
    if let Some(prod_id) = producer {
        if rt.is_subscriber_alive(prod_id) {
            rt.subscribers[prod_id.index as usize].produced_signal = Some(id);
        }
    }
    let scope_id = rt.active_scope_id_mut();
    if scope_id != ScopeId::ROOT {
        if let Some(scope_slot) = rt.scopes.get_mut(scope_id.index as usize) {
            if scope_slot.alive && scope_slot.generation == scope_id.generation {
                scope_slot.owned_signals.push(id);
            }
        }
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
                let should_notify = {
                    let slot = &mut rt_mut.signals[self.id.index as usize];
                    slot.borrow_depth = slot.borrow_depth.saturating_sub(1);
                    if slot.borrow_depth == 0 && slot.flags.is_deferred_notify() {
                        slot.flags.set_deferred_notify(false);
                        true
                    } else {
                        false
                    }
                };
                if !should_notify {
                    return false;
                }
                rt_mut.notify_signal_changed(self.id);
                rt_mut.can_flush_immediately() && !std::thread::panicking()
            })
            .unwrap_or(false);

        if should_flush {
            flush_pending_subscribers();
        }
    }
}

pub(crate) enum ReplacedSlotValue<T> {
    Direct(T),
    Erased(Rc<dyn Any>),
}

pub(crate) fn store_value_in_slot<T: 'static>(
    slot: &mut SignalSlot,
    new_value: T,
) -> ReplacedSlotValue<T> {
    let prev = std::mem::replace(&mut slot.value, empty_any_rc());
    match Rc::downcast::<T>(prev) {
        Ok(mut typed_rc) => {
            if Rc::strong_count(&typed_rc) == 1 {
                if let Some(mut_ref) = Rc::get_mut(&mut typed_rc) {
                    let old_val = std::mem::replace(mut_ref, new_value);
                    slot.value = typed_rc;
                    return ReplacedSlotValue::Direct(old_val);
                }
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
        let sub_slot = &mut rt.subscribers[sub_id.index as usize];
        sub_slot.dependencies.push(sig_id);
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
