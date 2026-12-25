//! Public runtime query/pause/cleanup/deferred-drop entrypoints for `runtime`.

use super::{session_hub, CLEANUP_PRUNE_THRESHOLD, RUNTIME};
use crate::arena::{RuntimeStats, ScopeId};
use std::rc::Rc;

pub(crate) fn set_scope_paused(scope_id: ScopeId, paused: bool) {
    if scope_id == ScopeId::ROOT {
        return;
    }
    let Some(sess) = session_hub::session_for_generation(scope_id.generation) else {
        return;
    };
    if let Ok(mut rt) = sess.inner.runtime.try_borrow_mut() {
        if let Some(slot) = rt
            .scopes
            .get_mut(scope_id.index as usize)
            .filter(|s| s.alive && s.generation == scope_id.generation)
        {
            slot.paused = paused;
            if let Some(flag) = &slot.paused_flag {
                flag.store(paused, std::sync::atomic::Ordering::Release);
            }
            let children = slot.owned_children.clone();
            let self_effective = rt.is_scope_paused(scope_id);
            let mut stack = children;
            let max_visits = rt.scopes.len();
            for _ in 0..max_visits {
                let Some(cid) = stack.pop() else {
                    break;
                };
                if let Some(cslot) = rt
                    .scopes
                    .get_mut(cid.index as usize)
                    .filter(|s| s.alive && s.generation == cid.generation)
                {
                    let eff = self_effective || cslot.paused;
                    if let Some(flag) = &cslot.paused_flag {
                        flag.store(eff, std::sync::atomic::Ordering::Release);
                    }
                    stack.extend_from_slice(&cslot.owned_children);
                }
            }
        }
    };
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
pub(crate) fn scope_paused_flag(
    scope_id: ScopeId,
) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    if scope_id == ScopeId::ROOT {
        return std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    }
    let Some(sess) = session_hub::session_for_generation(scope_id.generation) else {
        return std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    };
    if let Ok(mut rt) = sess.inner.runtime.try_borrow_mut() {
        let is_paused = rt.is_scope_paused(scope_id);
        if let Some(slot) = rt
            .scopes
            .get_mut(scope_id.index as usize)
            .filter(|s| s.alive && s.generation == scope_id.generation)
        {
            let flag = slot
                .paused_flag
                .get_or_insert_with(|| {
                    std::sync::Arc::new(std::sync::atomic::AtomicBool::new(is_paused))
                })
                .clone();
            flag.store(is_paused, std::sync::atomic::Ordering::Release);
            return flag;
        }
    }
    std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false))
}

/// Returns `true` if `scope_id` or any live ancestor `Scope` is currently paused (Keep-Alive inactive route).
pub fn is_scope_paused(scope_id: ScopeId) -> bool {
    if scope_id == ScopeId::ROOT {
        return false;
    }
    let Some(sess) = session_hub::session_for_generation(scope_id.generation) else {
        return false;
    };
    sess.inner
        .runtime
        .try_borrow()
        .is_ok_and(|rt| rt.is_scope_paused(scope_id))
}

pub(crate) fn register_scope_cleanup(
    scope_id: ScopeId,
    active_flag: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    cb: impl Fn() + 'static,
) {
    let run_now = RUNTIME.with(|rt| {
        let mut rt_mut = rt.borrow_mut();
        if rt_mut.scope_cleanups.len() >= CLEANUP_PRUNE_THRESHOLD {
            rt_mut.scope_cleanups.retain(|(_, act, _)| {
                act.as_ref()
                    .is_none_or(|a| a.load(std::sync::atomic::Ordering::Acquire))
            });
        }
        if rt_mut.is_scope_alive(scope_id) {
            rt_mut
                .scope_cleanups
                .push((scope_id, active_flag, Rc::new(cb)));
            None
        } else {
            Some(cb)
        }
    });
    if let Some(cleanup) = run_now {
        cleanup();
    }
}

/// Resets the currently active session's reactive runtime (primarily for isolated tests and benchmarks).
pub fn reset_reactive_runtime() {
    session_hub::active_session().reset();
}

/// Returns the total number of subscriber executions performed on this thread.
pub fn total_subscriber_executions() -> u64 {
    RUNTIME.with(|rt| rt.borrow().effect_executions)
}

/// Returns current diagnostic statistics (`RuntimeStats`) for the thread-local reactive arena.
pub fn debug_stats() -> RuntimeStats {
    let live_async_pollers = session_hub::live_async_poller_count();
    RUNTIME.with(|rt| {
        let rt = rt.borrow();
        let live_subscribers = rt.subscribers.iter().filter(|s| s.alive).count();
        let live_effects = rt
            .subscribers
            .iter()
            .filter(|s| s.alive && s.kind.is_effect())
            .count();
        let live_computed = live_subscribers.saturating_sub(live_effects);
        let live_scopes = rt
            .scopes
            .iter()
            .enumerate()
            .filter(|&(idx, s)| idx > 0 && s.alive)
            .count();
        RuntimeStats {
            live_signals: rt.signals.iter().filter(|s| s.flags.is_alive()).count(),
            live_computed,
            live_subscribers,
            live_effects,
            live_scopes,
            total_subscriber_entries: rt
                .signals
                .iter()
                .filter(|s| s.flags.is_alive())
                .map(|s| s.subscribers.len())
                .sum(),
            live_async_pollers,
            retained_disposed_fallbacks: 0,
        }
    })
}

pub(crate) fn drain_deferred_drops_only() {
    loop {
        let (drops, val_drops, cleanups) = RUNTIME
            .try_with(|rt| {
                rt.try_borrow_mut()
                    .ok()
                    .map(|mut g| {
                        (
                            std::mem::take(&mut g.deferred_drops),
                            std::mem::take(&mut g.deferred_value_drops),
                            std::mem::take(&mut g.deferred_cleanups),
                        )
                    })
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        if drops.is_empty() && val_drops.is_empty() && cleanups.is_empty() {
            break;
        }
        for cb in cleanups {
            cb();
        }
        drop(drops);
        drop(val_drops);
    }
}

pub(crate) fn drain_deferred_drops() {
    drain_deferred_drops_only();
    session_hub::flush_deferred_scope_disposals();
}
