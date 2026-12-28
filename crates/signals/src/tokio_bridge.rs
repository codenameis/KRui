//! Built-in multi-threaded `tokio` async runtime and `Scope`-aware task/stream/timer bridges.

use crate::frame_clock::register_async_poller_with_retention;
use crate::runtime::session_hub::{SessionWakeHandle, current_wake_handle};
use crate::{ScopeId, batch, current_scope_id, is_scope_alive};
use std::cell::RefCell;
use std::future::Future;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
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

/// Spawns a `tokio` future and delivers its result `T` to `on_done` on the UI thread inside `batch`.
///
/// Automatically aborts the future if the owning `Scope` is disposed, and safely clears active
/// state if the future panics or is cancelled.
pub fn spawn_tokio_task<T, F, OnDone>(future: F, on_done: OnDone) -> AsyncTaskHandle
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
    OnDone: FnOnce(T) + 'static,
{
    spawn_tokio_task_with_status(future, move |maybe_val| {
        if let Some(val) = maybe_val {
            on_done(val);
        }
    })
}

/// Spawns a `tokio` future and calls `on_finish(Some(T))` on success or `on_finish(None)` if the
/// future panicked or was aborted while its owning `Scope` remained alive.
pub fn spawn_tokio_task_with_status<T, F, OnFinish>(
    future: F,
    on_finish: OnFinish,
) -> AsyncTaskHandle
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
    OnFinish: FnOnce(Option<T>) + 'static,
{
    let scope_id = current_scope_id();
    let wake = current_wake_handle();
    let is_active = Arc::new(AtomicBool::new(true));
    let result_slot: Arc<Mutex<Option<T>>> = Arc::new(Mutex::new(None));

    let active_bg = is_active.clone();
    let wake_bg = wake.clone();
    let result_bg = result_slot.clone();

    let Ok(handle) = try_tokio_handle() else {
        on_finish(None);
        return AsyncTaskHandle::finished(scope_id);
    };
    let join = handle.spawn(async move {
        let _guard = CompletionDropGuard {
            active: active_bg,
            wake: wake_bg,
        };
        let value = future.await;
        if let Ok(mut slot) = result_bg.lock() {
            *slot = Some(value);
        }
    });

    let abort_handle = join.abort_handle();
    let abort_on_dispose = abort_handle.clone();
    let active_on_dispose = is_active.clone();
    crate::runtime::register_scope_cleanup(scope_id, Some(is_active.clone()), move || {
        abort_on_dispose.abort();
        active_on_dispose.store(false, Ordering::Release);
    });
    register_one_shot_poller(
        scope_id,
        abort_handle.clone(),
        is_active.clone(),
        result_slot,
        on_finish,
    );
    AsyncTaskHandle {
        abort_handle: Some(abort_handle),
        is_active,
        scope_id,
        _marker: PhantomData,
    }
}

type OneShotCallbackCell<T> = Rc<RefCell<Option<Box<dyn FnOnce(Option<T>)>>>>;
type StreamCallbackCell<T> = Rc<RefCell<Box<dyn FnMut(T)>>>;

fn register_one_shot_poller<T: Send + 'static>(
    scope_id: ScopeId,
    abort_handle: tokio::task::AbortHandle,
    is_active: Arc<AtomicBool>,
    result_slot: Arc<Mutex<Option<T>>>,
    on_finish: impl FnOnce(Option<T>) + 'static,
) {
    let cb_cell: OneShotCallbackCell<T> = Rc::new(RefCell::new(Some(Box::new(on_finish))));
    register_async_poller_with_retention(move || {
        if !is_scope_alive(scope_id) {
            abort_handle.abort();
            is_active.store(false, Ordering::Release);
            drop(cb_cell.borrow_mut().take());
            return (false, false);
        }
        // Acquire `still_running` BEFORE locking `result_slot` so a worker write followed by
        // `CompletionDropGuard`'s Release store is guaranteed visible when `!still_running`.
        let still_running = is_active.load(Ordering::Acquire);
        let maybe_val = result_slot.lock().ok().and_then(|mut s| s.take());
        if let Some(val) = maybe_val {
            is_active.store(false, Ordering::Release);
            if let Some(cb) = cb_cell.borrow_mut().take() {
                batch(|| cb(Some(val)));
            }
            return (false, true);
        }
        if !still_running {
            if let Some(cb) = cb_cell.borrow_mut().take() {
                batch(|| cb(None));
            }
            return (false, true);
        }
        (true, false)
    });
}

/// Spawns an async producer driving a [`StreamSink<T>`], calling `on_item` on the UI thread per item.
pub fn spawn_tokio_stream<T, MakeFut, Fut>(
    make_future: MakeFut,
    on_item: impl FnMut(T) + 'static,
) -> AsyncTaskHandle
where
    T: Send + 'static,
    MakeFut: FnOnce(StreamSink<T>) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let scope_id = current_scope_id();
    let wake = current_wake_handle();
    let is_active = Arc::new(AtomicBool::new(true));
    let (tx, rx) = mpsc::channel(STREAM_SINK_CAPACITY);
    let sink = StreamSink {
        tx,
        wake: wake.clone(),
    };

    let active_bg = is_active.clone();
    let Ok(handle) = try_tokio_handle() else {
        return AsyncTaskHandle::finished(scope_id);
    };
    let join = handle.spawn(async move {
        let _guard = CompletionDropGuard {
            active: active_bg,
            wake,
        };
        make_future(sink).await;
    });

    let abort_handle = join.abort_handle();
    let abort_on_dispose = abort_handle.clone();
    let active_on_dispose = is_active.clone();
    crate::runtime::register_scope_cleanup(scope_id, Some(is_active.clone()), move || {
        abort_on_dispose.abort();
        active_on_dispose.store(false, Ordering::Release);
    });
    register_stream_poller(
        scope_id,
        abort_handle.clone(),
        is_active.clone(),
        rx,
        on_item,
    );
    AsyncTaskHandle {
        abort_handle: Some(abort_handle),
        is_active,
        scope_id,
        _marker: PhantomData,
    }
}

fn register_stream_poller<T: Send + 'static>(
    scope_id: ScopeId,
    abort_handle: tokio::task::AbortHandle,
    is_active: Arc<AtomicBool>,
    rx: mpsc::Receiver<T>,
    on_item: impl FnMut(T) + 'static,
) {
    let rx_cell = Rc::new(RefCell::new(rx));
    let cb_cell: StreamCallbackCell<T> = Rc::new(RefCell::new(Box::new(on_item)));
    register_async_poller_with_retention(move || {
        if !is_scope_alive(scope_id) {
            abort_handle.abort();
            is_active.store(false, Ordering::Release);
            rx_cell.borrow_mut().close();
            return (false, false);
        }
        // Acquire `still_running` BEFORE draining `rx` so items sent prior to worker exit are never missed.
        const MAX_STREAM_ITEMS_PER_TICK: usize = 256;
        let still_running = is_active.load(Ordering::Acquire);
        let mut items = Vec::new();
        let mut hit_cap = false;
        while let Ok(item) = rx_cell.borrow_mut().try_recv() {
            items.push(item);
            if items.len() >= MAX_STREAM_ITEMS_PER_TICK {
                hit_cap = true;
                break;
            }
        }
        let had_items = !items.is_empty();
        if had_items {
            batch(|| {
                let mut cb = cb_cell.borrow_mut();
                for item in items {
                    if !is_scope_alive(scope_id) {
                        break;
                    }
                    cb(item);
                }
            });
            if !is_scope_alive(scope_id) {
                abort_handle.abort();
                is_active.store(false, Ordering::Release);
                rx_cell.borrow_mut().close();
                return (false, true);
            }
        }
        (still_running || hit_cap, had_items)
    });
}

/// Spawns a periodic `tokio::time::interval` timer that runs `on_tick` inside `batch` on the UI thread.
///
/// Automatically stops and aborts when the owning `Scope` is disposed.
pub fn spawn_tokio_interval(period: Duration, on_tick: impl FnMut() + 'static) -> AsyncTaskHandle {
    let scope_id = current_scope_id();
    let wake = current_wake_handle();
    let is_active = Arc::new(AtomicBool::new(true));
    let pending_ticks = Arc::new(AtomicU64::new(0));
    let paused_bg = crate::runtime::scope_paused_flag(scope_id);

    let active_bg = is_active.clone();
    let ticks_bg = pending_ticks.clone();
    let wake_bg = wake.clone();

    let Ok(handle) = try_tokio_handle() else {
        return AsyncTaskHandle::finished(scope_id);
    };
    let join = handle.spawn(async move {
        let _guard = CompletionDropGuard {
            active: active_bg,
            wake: wake_bg.clone(),
        };
        let safe_period = period.max(Duration::from_millis(1));
        let mut ticker = tokio::time::interval(safe_period);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let _ = ticker.tick().await;
        loop {
            let _ = ticker.tick().await;
            if paused_bg.load(Ordering::Acquire) {
                continue;
            }
            ticks_bg.fetch_add(1, Ordering::Release);
            wake_bg.wake();
        }
    });

    let abort_handle = join.abort_handle();
    register_interval_poller(
        scope_id,
        abort_handle.clone(),
        is_active.clone(),
        pending_ticks,
        on_tick,
    );
    AsyncTaskHandle {
        abort_handle: Some(abort_handle),
        is_active,
        scope_id,
        _marker: PhantomData,
    }
}

fn register_interval_poller(
    scope_id: ScopeId,
    abort_handle: tokio::task::AbortHandle,
    is_active: Arc<AtomicBool>,
    pending_ticks: Arc<AtomicU64>,
    on_tick: impl FnMut() + 'static,
) {
    let tick_cb = Rc::new(RefCell::new(on_tick));
    let abort_on_dispose = abort_handle.clone();
    let active_on_dispose = is_active.clone();
    crate::runtime::register_scope_cleanup(scope_id, Some(is_active.clone()), move || {
        abort_on_dispose.abort();
        active_on_dispose.store(false, Ordering::Release);
    });
    register_async_poller_with_retention(move || {
        if !is_scope_alive(scope_id) {
            abort_handle.abort();
            is_active.store(false, Ordering::Release);
            return (false, false);
        }
        let still_running = is_active.load(Ordering::Acquire);
        if crate::is_scope_paused(scope_id) {
            return (still_running, false);
        }
        let count = pending_ticks.swap(0, Ordering::AcqRel);
        if count > 0 {
            batch(|| {
                let mut cb = tick_cb.borrow_mut();
                if is_scope_alive(scope_id) {
                    cb();
                }
            });
            if !is_scope_alive(scope_id) {
                abort_handle.abort();
                is_active.store(false, Ordering::Release);
                return (false, true);
            }
        }
        (still_running, count > 0)
    });
}
