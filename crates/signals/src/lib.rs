//! # `krui-signals`
//!
//! Fine-grained, glitch-free reactive primitives (`Signal`, `Computed`, `Effect`, `Scope`, `batch`)
//! with 8-byte `!Send + !Sync` `Copy` handles, push-pull topological propagation, dynamic dependency
//! re-tracking, `UiWaker` event-loop wakeups, and analytical `FrameClock` animation drivers.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

mod arena;
mod async_backbone;
mod async_command;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
mod async_local;
mod async_query;
mod async_subscription;
mod async_watch;
mod binding_field;
mod callback;
mod context;
mod derived;
mod for_key;
mod frame_clock;
mod read_signal;
mod resource;
mod router;
pub mod runtime;
mod signal_ops;
mod spring;
mod template_scalar;
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
pub mod tokio_bridge;
mod update_guard;
mod waker;

pub use async_backbone::{AsyncStatus, MaybeSend};
pub use async_command::{AsyncCommand, CommandPolicy};
pub use async_query::AsyncQuery;
pub use async_subscription::AsyncSubscription;
pub use async_watch::AsyncWatch;
pub use binding_field::{KruiBindingField, PreviewDefault};
pub use callback::Callback;
pub use context::{
    computed, effect, on_frame, provide_service, provide_shared, resource, signal, try_use_service,
    try_use_shared, use_navigator, use_service, use_service_or_default, use_shared, with_service,
};
pub use derived::{Computed, Effect};
pub use for_key::{KruiEqProbe, KruiFallbackEq, KruiFallbackForKey, KruiForKey, KruiForKeyProbe};
pub use frame_clock::{
    poll_async_tasks, register_async_poller, register_async_poller_with_retention,
    step_analytical_spring, FrameClock, FrameTick,
};
pub use read_signal::ReadSignal;
pub use resource::{register_local_future_spawner, LocalFutureSpawner, Resource};
pub use router::{Navigator, RouteEntryMeta};
pub use runtime::session_hub::{
    current_runtime_id, current_wake_handle, ReactiveSession, SessionWakeHandle,
};
pub use runtime::{
    batch, current_scope_id, debug_stats, is_scope_alive, is_scope_paused, reset_reactive_runtime,
    total_subscriber_executions, untracked, CallbackId, ComputedId, EffectId, FastPathTransform,
    RuntimeId, RuntimeStats, Scope, ScopeId, SignalId, SubscriberId,
};
pub use template_scalar::{
    with_krui_for_source, IntoKruiTemplateScalar, KruiBoolCondition, KruiIterableSource,
    KruiLoopItem, KruiTemplateScalar,
};
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
pub use tokio_bridge::{
    init_async_runtime_mode, spawn_tokio_interval, spawn_tokio_stream, spawn_tokio_task,
    spawn_tokio_task_with_status, try_tokio_handle, try_tokio_runtime, AsyncRuntimeMode,
    AsyncTaskHandle, StreamSink,
};
pub use waker::{set_ui_waker, wake_ui_loop, UiWaker};

use runtime::{ensure_signal_up_to_date, RUNTIME};
use signal_ops::{allocate_signal_slot, record_active_subscription, SignalReadGuard};
use std::any::Any;
use std::fmt;
use std::marker::PhantomData;
use std::rc::Rc;

/// A fine-grained reactive signal holding a value of type `T`.
///
/// `Signal<T>` is an 8-byte `Copy` handle (`SignalId` + `PhantomData<*const T>`) backed by the
/// thread-local reactive arena. It is strictly `!Send` and `!Sync` so handles can never cross threads.
///
/// ```compile_fail
/// use krui_signals::Signal;
/// fn assert_send<T: Send>() {}
/// let sig = Signal::new(42_i32);
/// let _ = sig;
/// assert_send::<Signal<i32>>();
/// ```
///
/// ```compile_fail
/// use krui_signals::Signal;
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<Signal<i32>>();
/// ```
pub struct Signal<T: 'static> {
    id: SignalId,
    _marker: PhantomData<*const T>,
}

impl<T: 'static> Clone for Signal<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: 'static> Copy for Signal<T> {}

impl<T: 'static> PartialEq for Signal<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T: Default + 'static> Default for Signal<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T: 'static> Eq for Signal<T> {}

#[derive(Clone, Copy)]
struct DisposedDebug;

impl fmt::Debug for DisposedDebug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<disposed>")
    }
}

pub(crate) struct DebugSignalAdapter<T: 'static>(Signal<T>);

impl<T: 'static + fmt::Debug> fmt::Debug for DebugSignalAdapter<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.try_with_untracked(|v| fmt::Debug::fmt(v, f)) {
            Some(res) => res,
            None => DisposedDebug.fmt(f),
        }
    }
}

impl<T: 'static + fmt::Debug> fmt::Debug for Signal<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Signal")
            .field("id", &self.id)
            .field("value", &self.debug_value())
            .finish()
    }
}

impl<T: 'static + fmt::Display> fmt::Display for Signal<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.try_with(|v| fmt::Display::fmt(v, f))
            .unwrap_or_else(|| f.write_str("<disposed>"))
    }
}

impl std::ops::Not for Signal<bool> {
    type Output = bool;
    fn not(self) -> bool {
        !self.get()
    }
}

impl<T: 'static> Signal<T> {
    /// Creates a new reactive signal initialized to `initial` in the current `Scope`.
    pub fn new(initial: T) -> Self {
        Self::new_internal(initial, false, None)
    }

    /// Creates a signal marked as driven by the per-frame animation clock.
    pub fn new_frame_driven(initial: T) -> Self {
        Self::new_internal(initial, true, None)
    }

    pub(crate) fn new_produced(initial: T, producer: SubscriberId) -> Self {
        Self::new_internal(initial, false, Some(producer))
    }

    fn new_internal(initial: T, is_frame_driven: bool, producer: Option<SubscriberId>) -> Self {
        let value_rc: Rc<dyn Any> = Rc::new(initial);
        let id = RUNTIME.with(|rt| {
            let mut rt = rt.borrow_mut();
            allocate_signal_slot(&mut rt, value_rc, producer, is_frame_driven)
        });
        Self {
            id,
            _marker: PhantomData,
        }
    }

    /// Returns the underlying `SignalId`.
    pub const fn id(self) -> SignalId {
        self.id
    }

    /// Returns a zero-overhead read-only [`ReadSignal<T>`] handle backed by this signal.
    pub const fn read_only(self) -> ReadSignal<T> {
        ReadSignal::from_signal(self)
    }

    pub(crate) const fn from_id(id: SignalId) -> Self {
        Self {
            id,
            _marker: PhantomData,
        }
    }

    pub(crate) const fn debug_value(self) -> DebugSignalAdapter<T> {
        DebugSignalAdapter(self)
    }

    pub(crate) fn try_with_untracked<R>(self, f: impl FnOnce(&T) -> R) -> Option<R> {
        self.try_with_inner(false, f)
    }

    /// Returns `true` if this signal's slot is still alive (not disposed).
    pub fn is_alive(self) -> bool {
        RUNTIME.with(|rt| rt.borrow().is_signal_alive(self.id))
    }

    /// Returns `true` if this signal is driven by the per-frame animation clock.
    pub fn is_frame_driven(self) -> bool {
        RUNTIME.with(|rt| {
            let rt = rt.borrow();
            rt.is_signal_alive(self.id)
                && rt.signals[self.id.index as usize].flags.is_frame_driven()
        })
    }

    /// Borrows a live signal's value without cloning, returning `None` if its `Scope` was disposed
    /// or if it is currently exclusively borrowed by an in-place [`Self::update`].
    pub fn try_with<R>(self, f: impl FnOnce(&T) -> R) -> Option<R> {
        self.try_with_inner(true, f)
    }

    fn try_with_inner<R>(self, track: bool, f: impl FnOnce(&T) -> R) -> Option<R> {
        ensure_signal_up_to_date(self.id);
        let val_rc = RUNTIME.with(|rt| {
            let mut rt = rt.borrow_mut();
            if !rt.is_signal_alive(self.id) {
                return None;
            }
            if rt.signals[self.id.index as usize]
                .flags
                .is_updating_in_place()
            {
                return None;
            }
            if track {
                record_active_subscription(&mut rt, self.id);
            }
            let slot = &mut rt.signals[self.id.index as usize];
            slot.borrow_depth += 1;
            Some(slot.value.clone())
        })?;

        let _read_guard = SignalReadGuard { id: self.id };
        let val_ref = val_rc.downcast_ref::<T>()?;
        Some(f(val_ref))
    }
}

mod signal_methods;
