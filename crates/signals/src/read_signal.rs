//! Zero-overhead read-only reactive handle (`ReadSignal<T>`) wrapping [`Signal<T>`].

use crate::{Signal, SignalId};
use std::fmt;

/// Read-only reactive handle to a [`Signal<T>`] stored in the thread-local reactive arena.
///
/// Shares the exact 8-byte `Copy` layout of [`Signal<T>`] (`#[repr(transparent)]`) and inherits
/// its strict `!Send + !Sync` guarantee so handles cannot cross threads.
///
/// Exposes only read and lifecycle-inspection methods; mutation methods (`set`, `update`, etc.)
/// are intentionally absent so downstream components or child features cannot mutate upstream state.
///
/// ```compile_fail
/// use krui_signals::ReadSignal;
/// fn assert_send<T: Send>() {}
/// assert_send::<ReadSignal<i32>>();
/// ```
///
/// ```compile_fail
/// use krui_signals::ReadSignal;
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<ReadSignal<i32>>();
/// ```
///
/// ```compile_fail
/// use krui_signals::Signal;
/// let sig = Signal::new(1_i32);
/// let ro = sig.read_only();
/// ro.set(2);
/// ```
#[repr(transparent)]
pub struct ReadSignal<T: 'static> {
    inner: Signal<T>,
}

impl<T: 'static> Clone for ReadSignal<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: 'static> Copy for ReadSignal<T> {}

impl<T: 'static> PartialEq for ReadSignal<T> {
    fn eq(&self, other: &Self) -> bool {
        self.inner == other.inner
    }
}

impl<T: 'static> Eq for ReadSignal<T> {}

impl<T: 'static> From<Signal<T>> for ReadSignal<T> {
    fn from(sig: Signal<T>) -> Self {
        Self { inner: sig }
    }
}

impl<T: 'static + fmt::Debug> fmt::Debug for ReadSignal<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadSignal")
            .field("id", &self.inner.id())
            .field("value", &self.inner.debug_value())
            .finish()
    }
}

impl<T: 'static + fmt::Display> fmt::Display for ReadSignal<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.fmt(f)
    }
}

impl std::ops::Not for ReadSignal<bool> {
    type Output = bool;
    fn not(self) -> bool {
        !self.get()
    }
}

impl<T: 'static> ReadSignal<T> {
    pub(crate) const fn from_signal(inner: Signal<T>) -> Self {
        Self { inner }
    }

    /// Returns the underlying [`SignalId`].
    pub const fn id(self) -> SignalId {
        self.inner.id()
    }

    /// Returns `true` if the backing signal slot is still alive (not disposed).
    pub fn is_alive(self) -> bool {
        self.inner.is_alive()
    }

    /// Returns `true` if the backing signal is driven by the per-frame animation clock.
    pub fn is_frame_driven(self) -> bool {
        self.inner.is_frame_driven()
    }

    pub(crate) const fn debug_value(self) -> crate::DebugSignalAdapter<T> {
        self.inner.debug_value()
    }

    /// Borrows a live signal's value without cloning, returning `None` if disposed or
    /// exclusively borrowed during an in-place update.
    pub fn try_with<R>(self, f: impl FnOnce(&T) -> R) -> Option<R> {
        self.inner.try_with(f)
    }

    /// Borrows a live signal's value without subscribing, returning `None` if disposed.
    pub fn try_with_untracked<R>(self, f: impl FnOnce(&T) -> R) -> Option<R> {
        self.inner.try_with_untracked(f)
    }
}

impl<T: Default + 'static> ReadSignal<T> {
    /// Reads the signal's value via a closure and subscribes the active `Computed` or `Effect`.
    pub fn with<R>(self, f: impl FnOnce(&T) -> R) -> R {
        self.inner.with(f)
    }

    /// Reads the signal's value without subscribing the currently active `Computed` or `Effect`.
    pub fn with_untracked<R>(self, f: impl FnOnce(&T) -> R) -> R {
        self.inner.with_untracked(f)
    }
}

impl<T: Clone + 'static> ReadSignal<T> {
    /// Returns `Some(value)` if alive, or `None` if the owning `Scope` was disposed.
    pub fn try_get(self) -> Option<T> {
        self.inner.try_get()
    }
}

impl<T: Clone + Default + 'static> ReadSignal<T> {
    /// Clones and returns the current value, subscribing the active `Computed` or `Effect`.
    pub fn get(self) -> T {
        self.inner.get()
    }

    /// Clones and returns the current value without subscribing.
    pub fn get_untracked(self) -> T {
        self.inner.get_untracked()
    }
}
