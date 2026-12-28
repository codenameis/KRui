//! Frontend job cancellation, async wake contracts, and neutral bridge re-exports.

pub use krui_ui_types::{
    BridgeNodeId, DispatchedEvent, EventKind, EventModifiers, EventTargetId, NodeId,
    RetainedTreeBridge, UiDomEventKind,
};
use std::any::Any;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Stable unique identifier assigned to each mounted component instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ComponentId(pub u64);

/// Type-erased UI-thread callback executed for a completed background [`crate::Job`].
pub type JobApplyFn = Box<dyn FnOnce(&mut dyn Any) + Send>;

/// Type-erased completion envelope queued by background tasks for execution on the UI thread.
pub struct CompletedJob {
    pub owner_id: ComponentId,
    pub slot_id: u32,
    pub generation: u64,
    pub apply: JobApplyFn,
}

/// Cooperative + runtime cancellation handle owned by a [`crate::Job`].
pub struct AbortToken {
    cancelled: Arc<AtomicBool>,
    abort_fn: Option<Box<dyn FnOnce() + Send>>,
}

impl AbortToken {
    /// Creates an abort token from a shared cancellation flag and optional runtime abort hook.
    #[must_use]
    pub fn new(cancelled: Arc<AtomicBool>, abort_fn: Option<Box<dyn FnOnce() + Send>>) -> Self {
        Self {
            cancelled,
            abort_fn,
        }
    }

    /// Marks the task cancelled and triggers its underlying runtime abort hook if present.
    pub fn cancel(mut self) {
        self.cancelled.store(true, Ordering::Release);
        if let Some(abort) = self.abort_fn.take() {
            abort();
        }
    }
}

/// Runtime contract for spawning `Async<T>` work and waking an idle UI event loop on completion.
pub trait AsyncWakeBridge: Send + Sync {
    /// Spawns a future tied to `cancelled` and returns an [`AbortToken`] for immediate cancellation.
    fn spawn_task(
        &self,
        task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>,
        cancelled: Arc<AtomicBool>,
    ) -> AbortToken;

    /// Wakes the main UI event loop so queued [`CompletedJob`] callbacks run on the UI thread.
    fn wake_ui(&self);
}
