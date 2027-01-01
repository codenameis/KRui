//! Glitch-free push-pull propagation, topological ordering, and dynamic dependency tracking.

use super::session_hub::{RUNTIME, drain_deferred_drops};
use super::state::ReactiveRuntime;
use crate::arena::{
    ComputedState, ScopeId, ScopeStackEntry, SignalId, SubscriberId, SubscriberKind,
    SubscriberSlot, TrackingFrame,
};
use std::rc::Rc;

pub(crate) const EFFECT_TOPO_DEPTH: u32 = 1_000_000;
const MAX_SUBSCRIBER_REENTRIES_PER_FLUSH: u32 = 64;

impl ReactiveRuntime {
    /// Marks direct `Computed` subscribers `Dirty`, transitive downstream `Computed`s `Check`,
    /// and direct `Effect` subscribers pending at `EFFECT_TOPO_DEPTH`.
    pub(crate) fn notify_signal_changed(&mut self, sig_id: SignalId) {
        let Self {
            signals,
            subscribers,
            pending_subscribers,
            ..
        } = self;
        let Some(sig_slot) = signals.get(sig_id.index as usize) else {
            return;
        };
        if !sig_slot.flags.is_alive() || sig_slot.generation != sig_id.generation {
            return;
        }
        let mut check_queue: Vec<SignalId> = Vec::new();

        for &sub_id in &sig_slot.subscribers {
            if sub_id.generation == 0 {
                continue;
            }
            let Some(sub) = subscribers.get_mut(sub_id.index as usize) else {
                continue;
            };
            if !sub.alive || sub.generation != sub_id.generation {
                continue;
            }
            if sub.kind.is_effect() {
                pending_subscribers.insert((EFFECT_TOPO_DEPTH, sub_id));
            } else if sub.state != ComputedState::Computing {
                sub.state = ComputedState::Dirty;
                let depth = sub.depth;
                if let Some(prod_sig) = sub.produced_signal {
                    check_queue.push(prod_sig);
                }
                pending_subscribers.insert((depth, sub_id));
            }
        }

        while let Some(curr_sig_id) = check_queue.pop() {
            let Some(curr_sig) = signals.get(curr_sig_id.index as usize) else {
                continue;
            };
            if !curr_sig.flags.is_alive() || curr_sig.generation != curr_sig_id.generation {
                continue;
            }
            for &down_sub_id in &curr_sig.subscribers {
                if down_sub_id.generation == 0 {
                    continue;
                }
                let Some(down_sub) = subscribers.get_mut(down_sub_id.index as usize) else {
                    continue;
                };
                if !down_sub.alive || down_sub.generation != down_sub_id.generation {
                    continue;
                }
                if !down_sub.kind.is_effect() && down_sub.state == ComputedState::Clean {
                    down_sub.state = ComputedState::Check;
                    let depth = down_sub.depth;
                    if let Some(next_sig) = down_sub.produced_signal {
                        check_queue.push(next_sig);
                    }
                    pending_subscribers.insert((depth, down_sub_id));
                }
            }
        }
    }
}

/// Pulls any dirty/check upstream `Computed` producer of `sig_id` before reading its value.
pub(crate) fn ensure_signal_up_to_date(sig_id: SignalId) {
    let Ok(maybe_producer) = RUNTIME.try_with(|rt| {
        let rt_ref = rt.borrow();
        if !rt_ref.is_signal_alive(sig_id) {
            return None;
        }
        let prod = rt_ref.signals[sig_id.index as usize].producer?;
        if rt_ref.is_subscriber_alive(prod)
            && matches!(
                rt_ref.subscribers[prod.index as usize].state,
                ComputedState::Dirty | ComputedState::Check
            )
        {
            Some(prod)
        } else {
            None
        }
    }) else {
        return;
    };

    if let Some(comp_id) = maybe_producer {
        ensure_computed_up_to_date(comp_id);
    }
}

/// Ensures `comp_id` is `ComputedState::Clean`, pulling upstream `Check` dependencies first
/// and only invoking `comp_id`'s recompute closure when its state is `ComputedState::Dirty`.
pub(crate) fn ensure_computed_up_to_date(comp_id: SubscriberId) {
    let (initial_state, upstream_producers) = RUNTIME.with(|rt| {
        let rt_ref = rt.borrow();
        if !rt_ref.is_subscriber_alive(comp_id) {
            return (ComputedState::Clean, Vec::new());
        }
        let slot = &rt_ref.subscribers[comp_id.index as usize];
        if slot.state != ComputedState::Check {
            return (slot.state, Vec::new());
        }
        let mut prods = Vec::new();
        for &dep_sig in &slot.dependencies {
            if rt_ref.is_signal_alive(dep_sig)
                && let Some(p) = rt_ref.signals[dep_sig.index as usize].producer
            {
                prods.push(p);
            }
        }
        (ComputedState::Check, prods)
    });

    if matches!(
        initial_state,
        ComputedState::Clean | ComputedState::Computing
    ) {
        return;
    }

    if initial_state == ComputedState::Check {
        for up_id in upstream_producers {
            ensure_computed_up_to_date(up_id);
        }
    }

    let maybe_cb = RUNTIME.with(|rt| {
        let mut rt_mut = rt.borrow_mut();
        if !rt_mut.is_subscriber_alive(comp_id) {
            return None;
        }
        let slot = &mut rt_mut.subscribers[comp_id.index as usize];
        match slot.state {
            ComputedState::Clean | ComputedState::Computing => None,
            ComputedState::Check => {
                slot.state = ComputedState::Clean;
                None
            }
            ComputedState::Dirty => {
                slot.state = ComputedState::Computing;
                slot.callback.clone()
            }
        }
    });

    if let Some(cb) = maybe_cb {
        cb();
    }
}

pub(crate) fn flush_pending_subscribers() {
    RUNTIME.with(|rt| rt.borrow_mut().batch_depth += 1);
    let _guard = BatchDepthGuard {
        flush_on_zero: false,
    };
    let mut run_counts: std::collections::HashMap<SubscriberId, u32> =
        std::collections::HashMap::new();
    loop {
        let next = RUNTIME.with(|rt| {
            let mut rt_mut = rt.borrow_mut();
            let sub_id = rt_mut.pending_subscribers.pop_first()?.1;
            if !rt_mut.is_subscriber_alive(sub_id) {
                return Some((sub_id, None, None));
            }
            let slot = &rt_mut.subscribers[sub_id.index as usize];
            Some((sub_id, Some(slot.kind), slot.callback.clone()))
        });
        let Some((sub_id, maybe_kind, maybe_cb)) = next else {
            break;
        };
        if maybe_kind.is_some() {
            let count = run_counts.entry(sub_id).or_insert(0);
            if *count >= MAX_SUBSCRIBER_REENTRIES_PER_FLUSH {
                continue;
            }
            *count += 1;
        }
        match maybe_kind {
            Some(SubscriberKind::ImmediateEffect) => {
                if let Some(cb) = maybe_cb {
                    let _ = run_effect_tracking_if_alive(sub_id, || cb());
                }
            }
            Some(SubscriberKind::DeferredEffect) => {
                if let Some(cb) = maybe_cb {
                    cb();
                }
            }
            Some(SubscriberKind::Computed) => ensure_computed_up_to_date(sub_id),
            None => {}
        }
    }
}

/// Runs a `Computed` closure with fresh dynamic dependency re-tracking and topological depth calculation.
pub(crate) fn run_computed_tracking<R>(sub_id: SubscriberId, cb: impl FnOnce() -> R) -> R {
    RUNTIME.with(|rt| {
        let mut rt_mut = rt.borrow_mut();
        rt_mut.clear_subscriber_dependencies(sub_id);
        if let Some(slot) = rt_mut
            .subscribers
            .get_mut(sub_id.index as usize)
            .filter(|s| s.alive && s.generation == sub_id.generation)
        {
            slot.state = ComputedState::Computing;
            slot.depth = 1;
        }
        let run_id = rt_mut.next_run_id;
        let next_run = run_id.wrapping_add(1);
        rt_mut.next_run_id = if next_run == 0 { 1 } else { next_run };
        if let Some(parent_frame) = rt_mut.tracking_stack.last_mut() {
            parent_frame.had_nested = true;
        }
        rt_mut.tracking_stack.push(TrackingFrame {
            sub_id,
            run_id,
            had_nested: false,
        });
        rt_mut.effect_executions += 1;
    });
    let _track_guard = TrackingFrameGuard;
    cb()
}

fn prepare_effect_run(sub_id: SubscriberId) -> Option<ScopeStackEntry> {
    // [Domain Why]: Dispose previous run scope and drain deferred drops BEFORE pushing
    // TrackingFrame so teardown reads never subscribe and teardown panics cannot wedge the stack.
    let owner_scope = RUNTIME.with(|rt| {
        let mut rt_mut = rt.borrow_mut();
        rt_mut.clear_subscriber_dependencies(sub_id);
        let (owner_scope, prev_run_scope) = rt_mut
            .subscribers
            .get_mut(sub_id.index as usize)
            .filter(|s| s.alive && s.generation == sub_id.generation)
            .map(|s| (s.owner_scope, s.run_scope.take()))
            .unwrap_or((ScopeId::ROOT, None));
        if let Some(old_scope) = prev_run_scope {
            rt_mut.dispose_scope_recursive(old_scope);
        }
        owner_scope
    });
    drain_deferred_drops();
    RUNTIME.with(|rt| {
        let mut rt_mut = rt.borrow_mut();
        if !rt_mut.is_subscriber_alive(sub_id) {
            return None;
        }
        let run_id = rt_mut.next_run_id;
        let next_run = run_id.wrapping_add(1);
        rt_mut.next_run_id = if next_run == 0 { 1 } else { next_run };
        if let Some(parent_frame) = rt_mut.tracking_stack.last_mut() {
            parent_frame.had_nested = true;
        }
        rt_mut.tracking_stack.push(TrackingFrame {
            sub_id,
            run_id,
            had_nested: false,
        });
        rt_mut.effect_executions += 1;
        Some(ScopeStackEntry::LazyEffectRun {
            sub_id,
            owner_scope,
        })
    })
}

/// Runs an `Effect` closure only if `sub_id` remains alive after previous-run cleanup.
pub(crate) fn run_effect_tracking_if_alive<R>(
    sub_id: SubscriberId,
    cb: impl FnOnce() -> R,
) -> Option<R> {
    let lazy_entry = prepare_effect_run(sub_id)?;
    let _track_guard = TrackingFrameGuard;
    RUNTIME.with(|rt| rt.borrow_mut().scope_stack.push(lazy_entry));
    let _scope_guard = ScopeStackGuard;
    Some(cb())
}

/// Runs an `Effect` closure with dynamic dependency re-tracking and a lazy per-run child `Scope`.
pub(crate) fn run_effect_tracking<R>(sub_id: SubscriberId, cb: impl FnOnce() -> R) -> R {
    let Some(lazy_entry) = prepare_effect_run(sub_id) else {
        return cb();
    };
    let _track_guard = TrackingFrameGuard;
    RUNTIME.with(|rt| rt.borrow_mut().scope_stack.push(lazy_entry));
    let _scope_guard = ScopeStackGuard;
    cb()
}

pub(crate) fn allocate_subscriber_slot(depth: u32, kind: SubscriberKind) -> SubscriberId {
    RUNTIME.with(|rt| {
        let mut rt = rt.borrow_mut();
        let scope_id = rt.active_scope_id_mut();
        let (index, generation) = if let Some(idx) = rt.free_subscribers.pop() {
            let slot = &mut rt.subscribers[idx as usize];
            slot.alive = true;
            slot.kind = kind;
            slot.state = ComputedState::Clean;
            slot.depth = depth;
            slot.owner_scope = scope_id;
            slot.run_scope = None;
            slot.produced_signal = None;
            slot.dependencies.clear();
            slot.callback = None;
            (idx, slot.generation)
        } else {
            let generation = rt.alloc_fresh_gen();
            let idx = rt.subscribers.len() as u32;
            rt.subscribers.push(SubscriberSlot {
                generation,
                alive: generation != 0,
                kind,
                state: ComputedState::Clean,
                depth,
                owner_scope: scope_id,
                run_scope: None,
                produced_signal: None,
                dependencies: Vec::new(),
                callback: None,
            });
            (idx, generation)
        };
        let id = SubscriberId { index, generation };
        if scope_id != ScopeId::ROOT
            && let Some(s) = rt
                .scopes
                .get_mut(scope_id.index as usize)
                .filter(|s| s.alive && s.generation == scope_id.generation)
        {
            s.owned_subscribers.push(id);
        }
        id
    })
}

pub(crate) fn set_subscriber_callback(sub_id: SubscriberId, callback: Rc<dyn Fn()>) {
    RUNTIME.with(|rt| {
        let mut rt = rt.borrow_mut();
        if rt.is_subscriber_alive(sub_id) {
            rt.subscribers[sub_id.index as usize].callback = Some(callback);
        }
    });
}

impl ReactiveRuntime {
    pub(crate) fn propagate_depth_from(&mut self, root_sub: SubscriberId) {
        let max_visits = self.subscribers.len();
        let mut stack = vec![root_sub];
        for _ in 0..max_visits {
            let Some(curr_id) = stack.pop() else {
                break;
            };
            let Some((curr_depth, prod_sig)) = self
                .subscribers
                .get(curr_id.index as usize)
                .filter(|s| s.alive && s.generation == curr_id.generation && !s.kind.is_effect())
                .map(|s| (s.depth, s.produced_signal))
            else {
                continue;
            };
            let Some(sig_id) = prod_sig else {
                continue;
            };
            let Some(down_subs) = self
                .signals
                .get(sig_id.index as usize)
                .filter(|s| s.flags.is_alive() && s.generation == sig_id.generation)
                .map(|s| s.subscribers.clone())
            else {
                continue;
            };
            let min_child_depth = curr_depth.saturating_add(1);
            for down_id in down_subs {
                let mut raised = false;
                let mut old_depth = 0_u32;
                if let Some(down) = self
                    .subscribers
                    .get_mut(down_id.index as usize)
                    .filter(|s| {
                        s.alive && s.generation == down_id.generation && !s.kind.is_effect()
                    })
                    && down.depth < min_child_depth
                {
                    old_depth = down.depth;
                    down.depth = min_child_depth;
                    raised = true;
                }
                if raised {
                    if self.pending_subscribers.remove(&(old_depth, down_id)) {
                        self.pending_subscribers.insert((min_child_depth, down_id));
                    }
                    stack.push(down_id);
                }
            }
        }
    }
}

pub(crate) struct ScopeStackGuard;
impl Drop for ScopeStackGuard {
    fn drop(&mut self) {
        if RUNTIME
            .try_with(|rt| {
                if let Ok(mut rt_mut) = rt.try_borrow_mut()
                    && rt_mut.scope_stack.len() > 1
                {
                    rt_mut.scope_stack.pop();
                }
            })
            .is_err()
        {
            // [Domain Why]: TLS runtime is already torn down during thread exit.
        }
    }
}

pub(crate) struct UntrackedGuard {
    pub(crate) saved: Option<Vec<TrackingFrame>>,
    pub(crate) had_outer_tracking: bool,
}
impl Drop for UntrackedGuard {
    fn drop(&mut self) {
        if let Some(saved) = self.saved.take() {
            let had_outer = self.had_outer_tracking;
            if RUNTIME
                .try_with(|rt| {
                    if let Ok(mut rt_mut) = rt.try_borrow_mut() {
                        if had_outer {
                            rt_mut.untracked_in_tracking_depth =
                                rt_mut.untracked_in_tracking_depth.saturating_sub(1);
                        }
                        rt_mut.tracking_stack = saved;
                    }
                })
                .is_err()
            {
                // [Domain Why]: TLS runtime is already torn down during thread exit.
            }
        }
    }
}

pub(crate) struct TrackingFrameGuard;
impl Drop for TrackingFrameGuard {
    fn drop(&mut self) {
        let should_flush = RUNTIME
            .try_with(|rt| {
                let Ok(mut rt_mut) = rt.try_borrow_mut() else {
                    return false;
                };
                if let Some(frame) = rt_mut.tracking_stack.pop()
                    && let Some(sub) = rt_mut.subscribers.get_mut(frame.sub_id.index as usize)
                    && sub.alive
                    && sub.generation == frame.sub_id.generation
                    && sub.state == ComputedState::Computing
                {
                    sub.state = ComputedState::Clean;
                }
                rt_mut.can_flush_immediately()
                    && !rt_mut.pending_subscribers.is_empty()
                    && !std::thread::panicking()
            })
            .unwrap_or(false);
        if should_flush {
            flush_pending_subscribers();
        }
    }
}

pub(crate) struct BatchDepthGuard {
    pub(crate) flush_on_zero: bool,
}
impl Drop for BatchDepthGuard {
    fn drop(&mut self) {
        let should_flush = RUNTIME
            .try_with(|rt| match rt.try_borrow_mut() {
                Ok(mut rt_mut) => {
                    rt_mut.batch_depth = rt_mut.batch_depth.saturating_sub(1);
                    self.flush_on_zero
                        && rt_mut.can_flush_immediately()
                        && !std::thread::panicking()
                }
                _ => false,
            })
            .unwrap_or(false);
        if should_flush {
            flush_pending_subscribers();
        }
    }
}
