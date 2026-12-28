//! Shared runtime handle for component/event ID allocation and completed async job delivery.

use crate::bridge::{AsyncWakeBridge, CompletedJob, ComponentId};
use krui_ui_types::EventTargetId;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
#[cfg(feature = "test-harness")]
use std::time::Duration;

struct AsyncBridgeWaker(Arc<dyn AsyncWakeBridge>);

impl krui_ui_types::UiWaker for AsyncBridgeWaker {
    fn wake(&self) {
        self.0.wake_ui();
    }
}

/// Cheaply cloneable runtime handle passed through component trees for ID allocation and async jobs.
#[derive(Clone)]
pub struct RuntimeHandle {
    async_bridge: Arc<dyn AsyncWakeBridge>,
    ui_waker: Arc<dyn krui_ui_types::UiWaker>,
    completions: Arc<(Mutex<Vec<CompletedJob>>, Condvar)>,
    next_component_id: Arc<AtomicU64>,
    next_event_target_id: Arc<AtomicU64>,
}

impl RuntimeHandle {
    /// Creates a new handle backed by `async_bridge`.
    #[must_use]
    pub fn new(async_bridge: Arc<dyn AsyncWakeBridge>) -> Self {
        let ui_waker: Arc<dyn krui_ui_types::UiWaker> =
            Arc::new(AsyncBridgeWaker(Arc::clone(&async_bridge)));
        Self {
            async_bridge,
            ui_waker,
            completions: Arc::new((Mutex::new(Vec::new()), Condvar::new())),
            next_component_id: Arc::new(AtomicU64::new(1)),
            next_event_target_id: Arc::new(AtomicU64::new(1)),
        }
    }

    /// Allocates a globally unique [`ComponentId`] for a mounted component instance.
    #[must_use]
    pub fn next_component_id(&self) -> ComponentId {
        ComponentId(self.next_component_id.fetch_add(1, Ordering::Relaxed))
    }

    /// Allocates a globally unique [`EventTargetId`] for a bound retained DOM listener.
    #[must_use]
    pub fn next_event_target_id(&self) -> EventTargetId {
        EventTargetId(self.next_event_target_id.fetch_add(1, Ordering::Relaxed))
    }

    /// Returns a cloned handle to the underlying [`AsyncWakeBridge`].
    #[must_use]
    pub fn async_bridge(&self) -> Arc<dyn AsyncWakeBridge> {
        Arc::clone(&self.async_bridge)
    }

    /// Returns a cloned handle to the cached engine-neutral [`krui_ui_types::UiWaker`].
    #[must_use]
    pub fn ui_waker(&self) -> Arc<dyn krui_ui_types::UiWaker> {
        Arc::clone(&self.ui_waker)
    }

    /// Enqueues a completed background job and wakes any waiting test harness immediately.
    pub(crate) fn push_completed_job(&self, job: CompletedJob) {
        let (lock, cvar) = &*self.completions;
        match lock.lock() {
            Ok(mut guard) => guard.push(job),
            Err(poisoned) => poisoned.into_inner().push(job),
        }
        cvar.notify_all();
    }

    /// Blocks until at least one completed job is queued or `timeout` expires.
    #[cfg(feature = "test-harness")]
    pub fn wait_for_completed_job(&self, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.completions;
        let Ok(guard) = lock.lock() else {
            return false;
        };
        if !guard.is_empty() {
            return true;
        }
        cvar.wait_timeout_while(guard, timeout, |pending| pending.is_empty())
            .is_ok_and(|(g, _)| !g.is_empty())
    }

    /// Drains all completed jobs queued since the previous turn flush.
    #[must_use]
    pub fn drain_completed_jobs(&self) -> Vec<CompletedJob> {
        let (lock, _) = &*self.completions;
        match lock.lock() {
            Ok(mut guard) => std::mem::take(&mut *guard),
            Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
        }
    }

    /// Returns `true` when at least one completed background job is waiting to run on the UI thread.
    #[must_use]
    pub fn has_completed_jobs(&self) -> bool {
        let (lock, _) = &*self.completions;
        match lock.lock() {
            Ok(guard) => !guard.is_empty(),
            Err(poisoned) => !poisoned.into_inner().is_empty(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::ManualAsyncBridge;

    #[test]
    fn ui_waker_is_cached_and_forwards_wake_calls() {
        let bridge = Arc::new(ManualAsyncBridge::new());
        let rt = RuntimeHandle::new(bridge.clone());
        let waker_a = rt.ui_waker();
        let waker_b = rt.ui_waker();
        assert!(Arc::ptr_eq(&waker_a, &waker_b));
        waker_a.wake();
        assert_eq!(bridge.wake_count(), 1);
    }
}
