//! Shared runtime handle for component/event ID allocation and completed async job delivery.

use crate::bridge::{AsyncWakeBridge, CompletedJob, ComponentId, EventTargetId};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
#[cfg(feature = "native-engine")]
use std::time::Duration;

/// Cheaply cloneable runtime handle passed through component trees for ID allocation and async jobs.
#[derive(Clone)]
pub struct RuntimeHandle {
    async_bridge: Arc<dyn AsyncWakeBridge>,
    completions: Arc<(Mutex<Vec<CompletedJob>>, Condvar)>,
    next_component_id: Arc<AtomicU64>,
    next_event_target_id: Arc<AtomicU64>,
}

impl RuntimeHandle {
    /// Creates a new handle backed by `async_bridge`.
    #[must_use]
    pub fn new(async_bridge: Arc<dyn AsyncWakeBridge>) -> Self {
        Self {
            async_bridge,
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
    #[cfg(feature = "native-engine")]
    pub(crate) fn wait_for_completed_job(&self, timeout: Duration) -> bool {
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
