//! Deterministic manual async bridge for unit and integration testing without OS windows.

use crate::bridge::{AbortToken, AsyncWakeBridge};
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

struct QueuedManualTask {
    cancelled: Arc<AtomicBool>,
    future: Pin<Box<dyn Future<Output = ()> + Send + 'static>>,
}

/// Controllable async bridge for deterministic unit and integration testing without OS windows.
pub struct ManualAsyncBridge {
    tasks: Mutex<VecDeque<QueuedManualTask>>,
    wakes: AtomicU64,
}

impl ManualAsyncBridge {
    /// Creates an empty manual async bridge.
    #[must_use]
    pub fn new() -> Self {
        Self {
            tasks: Mutex::new(VecDeque::new()),
            wakes: AtomicU64::new(0),
        }
    }

    /// Returns the number of queued background tasks that have not been polled yet.
    #[must_use]
    pub fn pending_task_count(&self) -> usize {
        self.tasks.lock().map_or(0, |q| q.len())
    }

    /// Returns the number of times [`AsyncWakeBridge::wake_ui`] was signalled.
    #[must_use]
    pub fn wake_count(&self) -> u64 {
        self.wakes.load(Ordering::Acquire)
    }

    /// Returns the number of queued background tasks that have not been cancelled yet.
    #[must_use]
    pub fn live_pending_task_count(&self) -> usize {
        self.tasks.lock().map_or(0, |q| {
            q.iter()
                .filter(|item| !item.cancelled.load(Ordering::Acquire))
                .count()
        })
    }

    /// Polls each uncancelled queued task once with a no-op waker and drops completed/cancelled ones.
    pub fn poll_ready_once(&self) -> usize {
        let mut completed = 0usize;
        let drained = match self.tasks.lock() {
            Ok(mut q) => q.drain(..).collect::<Vec<_>>(),
            Err(_) => return 0,
        };
        let mut remaining = VecDeque::new();
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        for mut item in drained {
            if item.cancelled.load(Ordering::Acquire) {
                continue;
            }
            if item.future.as_mut().poll(&mut cx).is_ready() {
                completed += 1;
            } else {
                remaining.push_back(item);
            }
        }
        if let Ok(mut q) = self.tasks.lock() {
            remaining.append(&mut *q);
            *q = remaining;
        }
        completed
    }
}

impl Default for ManualAsyncBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl AsyncWakeBridge for ManualAsyncBridge {
    fn spawn_task(
        &self,
        task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>,
        cancelled: Arc<AtomicBool>,
    ) -> AbortToken {
        if let Ok(mut q) = self.tasks.lock() {
            q.push_back(QueuedManualTask {
                cancelled: Arc::clone(&cancelled),
                future: task,
            });
        }
        AbortToken::new(cancelled, None)
    }

    fn wake_ui(&self) {
        self.wakes.fetch_add(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_bridge_tracks_spawn_cancel_poll_and_wake() {
        let bridge = ManualAsyncBridge::new();
        let cancel_a = Arc::new(AtomicBool::new(false));
        let token_a = bridge.spawn_task(Box::pin(async {}), Arc::clone(&cancel_a));
        let cancel_b = Arc::new(AtomicBool::new(false));
        let _token_b = bridge.spawn_task(Box::pin(async {}), Arc::clone(&cancel_b));

        assert_eq!(bridge.pending_task_count(), 2);
        assert_eq!(bridge.live_pending_task_count(), 2);

        token_a.cancel();
        assert_eq!(bridge.live_pending_task_count(), 1);
        assert_eq!(bridge.poll_ready_once(), 1);
        assert_eq!(bridge.pending_task_count(), 0);

        bridge.wake_ui();
        assert_eq!(bridge.wake_count(), 1);
    }
}
