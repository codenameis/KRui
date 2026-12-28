//! Shared async status types, conditional `Send` marker, and single-slot cancellation backbone.

use crate::runtime::session_hub::{SessionWakeHandle, current_wake_handle};
use crate::{Scope, ScopeId, batch, current_scope_id, is_scope_alive};
use futures_core::Stream;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use std::task::Waker;

/// Lifecycle state exposed by [`crate::AsyncQuery`] and [`crate::AsyncCommand`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AsyncStatus {
    /// No request has run yet, or the active request was cancelled.
    #[default]
    Idle,
    /// An asynchronous operation is currently in flight.
    Pending,
    /// The latest operation completed successfully.
    Ready,
    /// The latest operation completed with an error.
    Failed,
}

impl fmt::Display for AsyncStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Idle => "Idle",
            Self::Pending => "Pending",
            Self::Ready => "Ready",
            Self::Failed => "Failed",
        })
    }
}

/// Conditional `Send` bound required on native multi-threaded builds (`tokio`) and relaxed on `wasm32`.
#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSend: Send {}

#[cfg(not(target_arch = "wasm32"))]
impl<T: Send + ?Sized> MaybeSend for T {}

/// Conditional `Send` bound required on native multi-threaded builds (`tokio`) and relaxed on `wasm32`.
#[cfg(target_arch = "wasm32")]
pub trait MaybeSend {}

#[cfg(target_arch = "wasm32")]
impl<T: ?Sized> MaybeSend for T {}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) type BoxedAsyncFuture<O> = Pin<Box<dyn Future<Output = O> + Send + 'static>>;
#[cfg(target_arch = "wasm32")]
pub(crate) type BoxedAsyncFuture<O> = Pin<Box<dyn Future<Output = O> + 'static>>;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) type BoxedAsyncStream<I> = Pin<Box<dyn Stream<Item = I> + Send + 'static>>;
#[cfg(target_arch = "wasm32")]
pub(crate) type BoxedAsyncStream<I> = Pin<Box<dyn Stream<Item = I> + 'static>>;

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
pub(crate) use tokio_ops::{NextStreamItem, spawn_cancellable_oneshot};

pub(crate) struct CancelPayload {
    #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
    abort: Option<tokio::task::AbortHandle>,
    #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
    waker: Option<Waker>,
}

impl CancelPayload {
    pub(crate) fn empty() -> Self {
        Self {
            #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
            abort: None,
            #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
            waker: None,
        }
    }

    pub(crate) fn cancel(self) {
        #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
        if let Some(handle) = self.abort {
            handle.abort();
        }
        #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
        if let Some(waker) = self.waker {
            waker.wake();
        }
    }
}

struct ControlInner {
    generation: u64,
    in_flight: bool,
    disposed: bool,
    #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
    abort_handle: Option<tokio::task::AbortHandle>,
    #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
    local_waker: Option<Waker>,
}

impl ControlInner {
    fn take_cancel(&mut self) -> CancelPayload {
        CancelPayload {
            #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
            abort: self.abort_handle.take(),
            #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
            waker: self.local_waker.take(),
        }
    }
}

/// Thread-safe single-slot generation & cancellation coordinator shared between the UI thread
/// and background workers. Locks are always short-lived and dropped before external calls.
#[derive(Clone)]
pub(crate) struct AsyncControlSlot {
    owner_scope: ScopeId,
    wake: SessionWakeHandle,
    inner: Arc<Mutex<ControlInner>>,
}

impl AsyncControlSlot {
    pub(crate) fn new_in_current_scope() -> Self {
        Self {
            owner_scope: current_scope_id(),
            wake: current_wake_handle(),
            inner: Arc::new(Mutex::new(ControlInner {
                generation: 0,
                in_flight: false,
                disposed: false,
                #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
                abort_handle: None,
                #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
                local_waker: None,
            })),
        }
    }

    pub(crate) const fn owner_scope(&self) -> ScopeId {
        self.owner_scope
    }

    pub(crate) fn wake(&self) -> &SessionWakeHandle {
        &self.wake
    }

    fn lock_inner(&self) -> std::sync::MutexGuard<'_, ControlInner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn begin_generation(&self) -> Option<(u64, CancelPayload)> {
        let mut guard = self.lock_inner();
        if guard.disposed {
            return None;
        }
        guard.generation = guard.generation.wrapping_add(1);
        guard.in_flight = true;
        let payload = guard.take_cancel();
        Some((guard.generation, payload))
    }

    pub(crate) fn try_begin_if_idle(&self) -> Option<u64> {
        let mut guard = self.lock_inner();
        if guard.disposed || guard.in_flight {
            return None;
        }
        guard.generation = guard.generation.wrapping_add(1);
        guard.in_flight = true;
        Some(guard.generation)
    }

    #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
    pub(crate) fn install_abort(&self, generation: u64, handle: tokio::task::AbortHandle) {
        let abort_now = {
            let mut guard = self.lock_inner();
            if guard.disposed || guard.generation != generation {
                Some(handle)
            } else {
                guard.abort_handle = Some(handle);
                None
            }
        };
        if let Some(h) = abort_now {
            h.abort();
        }
    }

    #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
    pub(crate) fn set_local_waker(&self, generation: u64, waker: &Waker) {
        let mut guard = self.lock_inner();
        if !guard.disposed && guard.generation == generation {
            guard.local_waker = Some(waker.clone());
        }
    }

    pub(crate) fn clear_abort_if_gen(&self, generation: u64) -> bool {
        let mut guard = self.lock_inner();
        if guard.disposed || guard.generation != generation {
            return false;
        }
        drop(guard.take_cancel());
        true
    }

    pub(crate) fn finish_generation(&self, generation: u64) -> bool {
        let mut guard = self.lock_inner();
        if guard.disposed || guard.generation != generation {
            return false;
        }
        guard.in_flight = false;
        drop(guard.take_cancel());
        true
    }

    pub(crate) fn finish_if_live(&self, generation: u64) -> Option<ScopeId> {
        is_scope_alive(self.owner_scope)
            .then(|| {
                self.finish_generation(generation)
                    .then_some(self.owner_scope)
            })
            .flatten()
    }

    pub(crate) fn cancel_current(&self) -> Option<(u64, CancelPayload)> {
        let mut guard = self.lock_inner();
        if guard.disposed {
            return None;
        }
        guard.generation = guard.generation.wrapping_add(1);
        guard.in_flight = false;
        let payload = guard.take_cancel();
        Some((guard.generation, payload))
    }

    pub(crate) fn mark_disposed(&self) -> CancelPayload {
        let mut guard = self.lock_inner();
        guard.disposed = true;
        guard.in_flight = false;
        guard.generation = guard.generation.wrapping_add(1);
        guard.take_cancel()
    }

    pub(crate) fn is_live_generation(&self, generation: u64) -> bool {
        let guard = self.lock_inner();
        !guard.disposed && guard.generation == generation
    }

    pub(crate) fn is_disposed(&self) -> bool {
        self.lock_inner().disposed
    }
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
mod tokio_ops {
    use super::{AsyncControlSlot, BoxedAsyncFuture};
    use futures_core::Stream;
    use std::future::Future;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    /// Minimal `Future` pulling one item from a pinned `Stream` without extra `futures-util` dependencies.
    pub(crate) struct NextStreamItem<'a, S: ?Sized>(pub(crate) &'a mut Pin<Box<S>>);

    impl<S> Future for NextStreamItem<'_, S>
    where
        S: Stream + ?Sized,
    {
        type Output = Option<S::Item>;

        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
            self.0.as_mut().poll_next(cx)
        }
    }

    struct PanicOrAbortGuard<F: FnOnce()> {
        on_unwind: Option<F>,
    }

    impl<F: FnOnce()> PanicOrAbortGuard<F> {
        fn disarm(mut self) {
            self.on_unwind = None;
        }
    }

    impl<F: FnOnce()> Drop for PanicOrAbortGuard<F> {
        fn drop(&mut self) {
            if let Some(f) = self.on_unwind.take() {
                f();
            }
        }
    }

    pub(crate) fn spawn_cancellable_oneshot<O, OnComplete, OnAbort>(
        slot: AsyncControlSlot,
        generation: u64,
        fut: BoxedAsyncFuture<O>,
        on_complete: OnComplete,
        on_abort: OnAbort,
    ) where
        O: Send + 'static,
        OnComplete: FnOnce(O) + Send + 'static,
        OnAbort: FnOnce() + Send + 'static,
    {
        let slot_bg = slot.clone();
        let Ok(handle) = crate::tokio_bridge::try_tokio_handle() else {
            on_abort();
            return;
        };
        let join = handle.spawn(async move {
            let slot_guard = slot_bg.clone();
            let guard = PanicOrAbortGuard {
                on_unwind: Some(move || {
                    if slot_guard.clear_abort_if_gen(generation) {
                        slot_guard.wake().post_to_ui(on_abort);
                    }
                }),
            };
            let output = fut.await;
            guard.disarm();
            if slot_bg.clear_abort_if_gen(generation) {
                slot_bg.wake().post_to_ui(move || on_complete(output));
            }
        });
        slot.install_abort(generation, join.abort_handle());
    }
}

/// Runs `f` inside `owner_scope` within a glitch-free `batch` when `owner_scope` was already verified live.
pub(crate) fn run_owner_batch(owner_scope: ScopeId, f: impl FnOnce()) {
    Scope::from_id(owner_scope).run(|| batch(f));
}

/// Runs `f` inside `owner_scope` within a glitch-free `batch` when `owner_scope` is still alive.
pub(crate) fn run_in_live_owner_batch(owner_scope: ScopeId, f: impl FnOnce()) {
    if is_scope_alive(owner_scope) {
        run_owner_batch(owner_scope, f);
    }
}
