//! Public runtime query/pause/cleanup/deferred-drop entrypoints for `runtime`.

use super::session_hub::{self, RUNTIME};
use crate::arena::{RuntimeStats, ScopeId};
use std::rc::Rc;

pub(crate) fn set_scope_paused(scope_id: ScopeId, paused: bool) {
    if scope_id == ScopeId::ROOT {
        return;
    }
    let Some(sess) = session_hub::session_for_generation(scope_id.generation) else {
        return;
    };
    if let Ok(mut rt) = sess.inner.runtime.try_borrow_mut()
        && let Some(slot) = rt
            .scopes
            .get_mut(scope_id.index as usize)
            .filter(|s| s.alive && s.generation == scope_id.generation)
    {
        slot.paused = paused;
    }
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

pub(crate) fn register_scope_cleanup(scope_id: ScopeId, cb: impl Fn() + 'static) {
    let target_sess = if scope_id == ScopeId::ROOT {
        Some(session_hub::active_session())
    } else {
        session_hub::session_for_generation(scope_id.generation)
    };
    let Some(sess) = target_sess else {
        cb();
        return;
    };
    let run_now = {
        let mut rt_mut = sess.inner.runtime.borrow_mut();
        if let Some(slot) = rt_mut
            .scopes
            .get_mut(scope_id.index as usize)
            .filter(|s| s.alive && s.generation == scope_id.generation)
        {
            slot.cleanups.push(Rc::new(cb));
            None
        } else {
            Some(cb)
        }
    };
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
        let retained_disposed_fallbacks = rt
            .initial_values
            .keys()
            .filter(|&&idx| {
                rt.signals
                    .get(idx as usize)
                    .is_none_or(|s| !s.flags.is_alive())
            })
            .count()
            + rt.deferred_value_drops.len();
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
            retained_disposed_fallbacks,
        }
    })
}
