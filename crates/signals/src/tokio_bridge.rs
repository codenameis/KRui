//! Built-in multi-threaded `tokio` async runtime and `Scope`-aware task/stream/timer bridges.

use crate::runtime::session_hub::SessionWakeHandle;
use crate::{is_scope_alive, ScopeId};
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use tokio::sync::mpsc;

const DEFAULT_ASYNC_WORKER_THREADS: usize = 2;

/// Bounded stream buffer capacity shared by [`spawn_tokio_stream`] and [`StreamSink<T>`].
pub const STREAM_SINK_CAPACITY: usize = 1_024;

/// Controls how KRui's background async executor (`tokio`) is initialized.
#[derive(Clone, Debug)]
pub enum AsyncRuntimeMode {
    /// Own a multi-threaded `tokio` runtime with `worker_threads` worker threads (default `2`).
    MultiThread { worker_threads: usize },
    /// Own a single-worker `tokio` runtime sized for low-overhead kiosk hosts.
    SingleWorkerKiosk,
    /// Reuse an existing external `tokio::runtime::Handle` (e.g., 3D engine host) without spawning workers.
    ExternalHandle(tokio::runtime::Handle),
}

enum TokioBackend {
    Owned(tokio::runtime::Runtime),
    External(tokio::runtime::Handle),
}

impl TokioBackend {
    fn from_mode(mode: AsyncRuntimeMode) -> Result<Self, String> {
        match mode {
            AsyncRuntimeMode::MultiThread { worker_threads } => {
                build_owned_runtime(worker_threads.max(1), "krui-tokio").map(Self::Owned)
            }
            AsyncRuntimeMode::SingleWorkerKiosk => {
                build_owned_runtime(1, "krui-tokio-kiosk").map(Self::Owned)
            }
            AsyncRuntimeMode::ExternalHandle(handle) => Ok(Self::External(handle)),
        }
    }

    fn handle(&self) -> tokio::runtime::Handle {
        match self {
            Self::Owned(rt) => rt.handle().clone(),
            Self::External(handle) => handle.clone(),
        }
    }
}

fn build_owned_runtime(
    worker_threads: usize,
    thread_name: &str,
) -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(worker_threads)
        .thread_name(thread_name)
        .enable_all()
        .build()
        .map_err(|err| format!("Failed to initialize KRui built-in tokio runtime: {err}"))
}

static TOKIO_BACKEND: OnceLock<TokioBackend> = OnceLock::new();
static TOKIO_INIT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Configures KRui's async runtime mode before any background async task is spawned.
///
/// Returns `Err` if the global async backend has already been initialized or runtime build fails.
pub fn init_async_runtime_mode(mode: AsyncRuntimeMode) -> Result<(), &'static str> {
    let _init_guard = TOKIO_INIT_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if TOKIO_BACKEND.get().is_some() {
        return Err("KRui async runtime has already been initialized");
    }
    let backend = TokioBackend::from_mode(mode).map_err(|_| "Failed to build tokio runtime")?;
    TOKIO_BACKEND
        .set(backend)
        .map_err(|_| "KRui async runtime has already been initialized")
}

fn active_backend() -> Result<&'static TokioBackend, String> {
    if let Some(existing) = TOKIO_BACKEND.get() {
        return Ok(existing);
    }
    let _init_guard = TOKIO_INIT_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(existing) = TOKIO_BACKEND.get() {
        return Ok(existing);
    }
    let built = TokioBackend::from_mode(AsyncRuntimeMode::MultiThread {
        worker_threads: DEFAULT_ASYNC_WORKER_THREADS,
    })?;
    drop(TOKIO_BACKEND.set(built));
    TOKIO_BACKEND
        .get()
        .ok_or_else(|| "KRui async runtime initialization failed".to_string())
}

/// Returns the process-wide shared `tokio` multi-threaded async runtime built into KRui.
///
/// Returns `Err` when [`AsyncRuntimeMode::ExternalHandle`] is active (use [`try_tokio_handle`]).
pub fn try_tokio_runtime() -> Result<&'static tokio::runtime::Runtime, String> {
    match active_backend()? {
        TokioBackend::Owned(rt) => Ok(rt),
        TokioBackend::External(_) => Err(
            "External tokio::runtime::Handle mode is active; call try_tokio_handle() instead"
                .to_string(),
        ),
    }
}

/// Returns a clonable `tokio::runtime::Handle` to KRui's configured async runtime or injected external handle.
pub fn try_tokio_handle() -> Result<tokio::runtime::Handle, String> {
    active_backend().map(TokioBackend::handle)
}

/// Handle to a spawned `tokio` task/stream/interval auto-aborted if its owning `Scope` disposes.
///
/// Strictly `!Send` and `!Sync` so `is_active()` evaluates against the owning UI thread's arena.
///
/// ```compile_fail
/// use krui_signals::AsyncTaskHandle;
/// fn assert_send<T: Send>() {}
/// assert_send::<AsyncTaskHandle>();
/// ```
#[derive(Clone)]
pub struct AsyncTaskHandle {
    abort_handle: Option<tokio::task::AbortHandle>,
    is_active: Arc<AtomicBool>,
    scope_id: ScopeId,
    _marker: PhantomData<*const ()>,
}

impl AsyncTaskHandle {
    fn finished(scope_id: ScopeId) -> Self {
        Self {
            abort_handle: None,
            is_active: Arc::new(AtomicBool::new(false)),
            scope_id,
            _marker: PhantomData,
        }
    }

    /// Immediately cancels the underlying `tokio` task or stream.
    pub fn abort(&self) {
        if let Some(h) = &self.abort_handle {
            h.abort();
        }
        self.is_active.store(false, Ordering::Release);
    }

    /// Returns `true` if the task has completed, panicked, or been aborted.
    pub fn is_finished(&self) -> bool {
        !self.is_active.load(Ordering::Acquire)
    }

    /// Returns `true` if the task is still running and its owning `Scope` is alive.
    pub fn is_active(&self) -> bool {
        self.is_active.load(Ordering::Acquire) && is_scope_alive(self.scope_id)
    }
}

/// `Drop` guard guaranteeing UI state is cleaned up and woken even on task panic or abort.
struct CompletionDropGuard {
    active: Arc<AtomicBool>,
    wake: SessionWakeHandle,
}

impl Drop for CompletionDropGuard {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
        self.wake.wake();
    }
}

/// `Send + Sync` bounded stream sender pushing items to the UI thread and waking its owning session.
#[derive(Clone)]
pub struct StreamSink<T> {
    tx: mpsc::Sender<T>,
    wake: SessionWakeHandle,
}

impl<T> StreamSink<T> {
    /// Non-blocking bounded send; wakes the owning session if enqueued, or returns `false` if full/closed.
    pub fn send(&self, value: T) -> bool {
        self.try_send(value).is_ok()
    }

    /// Non-blocking bounded send distinguishing channel backpressure (`Full`) from closure (`Closed`).
    pub fn try_send(&self, value: T) -> Result<(), mpsc::error::TrySendError<T>> {
        self.tx.try_send(value)?;
        self.wake.wake();
        Ok(())
    }

    /// Asynchronously waits for channel capacity before pushing `value`; returns `false` if closed.
    pub async fn send_async(&self, value: T) -> bool {
        if self.tx.send(value).await.is_ok() {
            self.wake.wake();
            true
        } else {
            false
        }
    }

    /// Returns `true` if the UI-side receiver has been dropped.
    pub fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }
}

mod spawn;
pub use self::spawn::{
    spawn_tokio_interval, spawn_tokio_stream, spawn_tokio_task, spawn_tokio_task_with_status,
};
