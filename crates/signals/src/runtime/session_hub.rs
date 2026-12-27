//! Per-session reactive runtime isolation, wakeup queues, and scoped async pollers.

mod storage;

pub(crate) use self::storage::{
    active_session, drain_deferred_drops, drain_deferred_drops_only,
    flush_deferred_scope_disposals, flush_session_disposals, has_entered_session,
    is_scope_alive_raw, live_async_poller_count, register_session_async_poller,
    session_for_generation, set_global_fallback_waker, wake_global_fallback_waker, RUNTIME,
};
pub use self::storage::{
    current_runtime_id, current_wake_handle, ReactiveSession, SessionWakeHandle, UiWaker,
};
#[cfg(test)]
use self::storage::{SessionWakerState, THREAD_SESSIONS};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::{RuntimeId, LOCAL_GEN_MASK};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct CountingWaker(AtomicUsize);
    impl UiWaker for CountingWaker {
        fn wake(&self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn set_waker_wakes_immediately_when_tasks_were_queued_first() {
        let state = SessionWakerState::new(RuntimeId(99));
        state.post_task(Box::new(|| {}));
        let waker = Arc::new(CountingWaker(AtomicUsize::new(0)));
        state.set_waker(Some(waker.clone()));
        assert_eq!(waker.0.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn live_async_poller_count_is_read_only_on_dead_scopes() {
        let sess = ReactiveSession::new();
        sess.enter(|| {
            let scope = crate::Scope::new();
            scope.run(|| crate::register_async_poller(|| true));
            assert_eq!(live_async_poller_count(), 1);
            scope.dispose();
            assert_eq!(live_async_poller_count(), 0);
            assert_eq!(
                sess.inner.async_pollers.borrow().len(),
                1,
                "read-only count query must not mutate async_pollers"
            );
        });
    }

    #[test]
    fn effect_dispose_queues_when_runtime_borrowed_and_flushes_after() {
        let sess = ReactiveSession::new();
        sess.enter(|| {
            let eff = crate::Effect::new(|| {});
            let rt_guard = sess.inner.runtime.borrow();
            eff.dispose();
            assert_eq!(sess.inner.pending_effect_disposals.borrow().len(), 1);
            drop(rt_guard);
            flush_session_disposals(&sess);
            assert!(sess.inner.pending_effect_disposals.borrow().is_empty());
        });
    }

    #[test]
    fn saturated_tagged_session_reset_drop_prevents_aba_and_releases_fallback() {
        let sess = ReactiveSession::new();
        let sess_id = sess.id();
        let slot_idx = sess.inner.tag_slot_index.expect("tagged slot");
        let stale_scope = sess.enter(crate::Scope::new);
        sess.inner.runtime.borrow_mut().max_local_gen = LOCAL_GEN_MASK;
        sess.reset();
        assert_eq!(sess.inner.runtime.borrow().runtime_tag_bits, 0);
        drop(sess);

        THREAD_SESSIONS.with(|table| {
            let tbl = table.borrow();
            assert!(!tbl.fallback_by_runtime.contains_key(&sess_id));
            assert_eq!(tbl.slots[slot_idx].min_local_gen, LOCAL_GEN_MASK);
        });

        let sess2 = ReactiveSession::new();
        assert_ne!(sess2.inner.tag_slot_index, Some(slot_idx));
        sess2.enter(|| {
            let live = crate::Scope::new();
            stale_scope.dispose();
            assert!(crate::is_scope_alive(live.id()));
        });
    }
}
