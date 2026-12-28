//! Executor-neutral timestamps, cancellation tokens, and async task spawner contracts.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// Monotonic host-supplied timestamp in microseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(pub u64);

impl Timestamp {
    /// Constructs a timestamp from whole microseconds.
    #[inline]
    #[must_use]
    pub const fn from_micros(micros: u64) -> Self {
        Self(micros)
    }

    /// Constructs a timestamp from whole milliseconds (saturating on overflow).
    #[inline]
    #[must_use]
    pub const fn from_millis(millis: u64) -> Self {
        Self(millis.saturating_mul(1_000))
    }

    /// Returns the raw microsecond value.
    #[inline]
    #[must_use]
    pub const fn as_micros(self) -> u64 {
        self.0
    }

    /// Returns elapsed microseconds since `earlier`, saturating at `0`.
    #[inline]
    #[must_use]
    pub const fn saturating_duration_since(self, earlier: Self) -> u64 {
        self.0.saturating_sub(earlier.0)
    }
}

type AbortCallback = Box<dyn FnOnce() + Send>;

/// Thread-safe handle returned by [`TaskSpawner::spawn_blocking`] to cancel pending work.
#[derive(Clone, Default)]
pub struct AbortToken {
    cancelled: Arc<AtomicBool>,
    abort_fn: Arc<Mutex<Option<AbortCallback>>>,
}

impl AbortToken {
    /// Creates a token that marks itself cancelled and invokes `abort_fn` at most once.
    #[must_use]
    pub fn new(abort_fn: impl FnOnce() + Send + 'static) -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            abort_fn: Arc::new(Mutex::new(Some(Box::new(abort_fn)))),
        }
    }

    /// Creates a passive cancellation token without a host abort callback.
    #[must_use]
    pub fn passive() -> Self {
        Self::default()
    }

    /// Signals cancellation and invokes any registered abort callback at most once.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        let cb = self
            .abort_fn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(f) = cb {
            f();
        }
    }

    /// Returns `true` after [`Self::cancel`] has been called.
    #[inline]
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    /// Clones the underlying cancellation flag for worker tasks to poll cooperatively.
    #[inline]
    #[must_use]
    pub fn cancelled_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancelled)
    }
}

/// Thread-safe UI loop wakeup trait supplied by windowing/embed hosts (e.g. `winit`, Android JNI).
pub trait UiWaker: Send + Sync + 'static {
    /// Signals the host UI event loop to wake up from idle sleep and pump queued async work.
    fn wake(&self);
}

/// Executor-neutral task spawner injected into Sans-IO engine instances by hosts.
pub trait TaskSpawner: Send + Sync + 'static {
    /// Schedules a lightweight non-blocking closure on the host executor.
    fn spawn(&self, task: Box<dyn FnOnce() + Send>);

    /// Schedules potentially blocking I/O or decode work on a dedicated worker pool.
    fn spawn_blocking(&self, task: Box<dyn FnOnce() + Send>) -> Result<AbortToken, String>;

    /// Wakes the host UI loop so completed background work is drained promptly.
    fn wake_ui(&self);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn timestamp_conversions_and_saturating_diff_work() {
        let t0 = Timestamp::from_millis(12);
        let t1 = Timestamp::from_micros(15_500);
        assert_eq!(t0.as_micros(), 12_000);
        assert_eq!(t1.saturating_duration_since(t0), 3_500);
        assert_eq!(t0.saturating_duration_since(t1), 0);
        assert_eq!(Timestamp::from_millis(u64::MAX).as_micros(), u64::MAX);
    }

    #[test]
    fn abort_token_cancels_once_and_flips_flag() {
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_cb = Arc::clone(&hits);
        let token = AbortToken::new(move || {
            hits_cb.fetch_add(1, Ordering::Relaxed);
        });
        let flag = token.cancelled_flag();
        assert!(!token.is_cancelled());
        assert!(!flag.load(Ordering::Acquire));

        let cloned = token.clone();
        token.cancel();
        cloned.cancel();

        assert!(token.is_cancelled());
        assert!(flag.load(Ordering::Acquire));
        assert_eq!(hits.load(Ordering::Relaxed), 1);
    }
}
