//! Shared multi-threaded `tokio` async runtime handle initialization (`AsyncRuntimeMode`).

use std::fmt;
use std::sync::OnceLock;

const DEFAULT_ASYNC_WORKER_THREADS: usize = 2;

/// Typed failure returned when initializing or querying KRui's shared `tokio` runtime.
#[derive(Debug)]
pub enum AsyncRuntimeError {
    /// The global async backend was already initialized once.
    AlreadyInitialized,
    /// `ExternalHandle` mode is active, so no owned `Runtime` reference exists.
    ExternalHandleActive,
    /// Building the owned multi-threaded `tokio` runtime failed.
    BuildFailed(std::io::Error),
}

impl fmt::Display for AsyncRuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyInitialized => {
                f.write_str("KRui async runtime has already been initialized")
            }
            Self::ExternalHandleActive => f.write_str(
                "External tokio::runtime::Handle mode is active; call try_tokio_handle() instead",
            ),
            Self::BuildFailed(err) => {
                write!(f, "Failed to initialize KRui built-in tokio runtime: {err}")
            }
        }
    }
}

impl std::error::Error for AsyncRuntimeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::BuildFailed(err) => Some(err),
            Self::AlreadyInitialized | Self::ExternalHandleActive => None,
        }
    }
}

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
    fn from_mode(mode: AsyncRuntimeMode) -> Result<Self, AsyncRuntimeError> {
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
) -> Result<tokio::runtime::Runtime, AsyncRuntimeError> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(worker_threads)
        .thread_name(thread_name)
        .enable_all()
        .build()
        .map_err(AsyncRuntimeError::BuildFailed)
}

static TOKIO_BACKEND: OnceLock<TokioBackend> = OnceLock::new();
static TOKIO_INIT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Configures KRui's async runtime mode before any background async task is spawned.
///
/// Returns `Err` if the global async backend has already been initialized or runtime build fails.
pub fn init_async_runtime_mode(mode: AsyncRuntimeMode) -> Result<(), AsyncRuntimeError> {
    let _init_guard = TOKIO_INIT_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if TOKIO_BACKEND.get().is_some() {
        return Err(AsyncRuntimeError::AlreadyInitialized);
    }
    let backend = TokioBackend::from_mode(mode)?;
    TOKIO_BACKEND
        .set(backend)
        .map_err(|_| AsyncRuntimeError::AlreadyInitialized)
}

fn active_backend() -> Result<&'static TokioBackend, AsyncRuntimeError> {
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
        .ok_or(AsyncRuntimeError::AlreadyInitialized)
}

/// Returns the process-wide shared `tokio` multi-threaded async runtime built into KRui.
///
/// Returns `Err` when [`AsyncRuntimeMode::ExternalHandle`] is active (use [`try_tokio_handle`]).
pub fn try_tokio_runtime() -> Result<&'static tokio::runtime::Runtime, AsyncRuntimeError> {
    match active_backend()? {
        TokioBackend::Owned(rt) => Ok(rt),
        TokioBackend::External(_) => Err(AsyncRuntimeError::ExternalHandleActive),
    }
}

/// Returns a clonable `tokio::runtime::Handle` to KRui's configured async runtime or injected external handle.
pub fn try_tokio_handle() -> Result<tokio::runtime::Handle, AsyncRuntimeError> {
    active_backend().map(TokioBackend::handle)
}
