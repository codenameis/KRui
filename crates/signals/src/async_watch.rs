//! Latest-state coalescing stream watch (`AsyncWatch<T>`) with O(1) mailbox
//! and immediate `Stream` drop upon `Scope::dispose()`.

use crate::async_backbone::{AsyncControlSlot, BoxedAsyncStream, MaybeSend};
use crate::{is_scope_alive, ReadSignal, Signal, SignalId};
use futures_core::Stream;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use crate::async_backbone::run_in_live_owner_batch;
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
use crate::async_backbone::NextStreamItem;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use crate::async_local::SessionTaskWaker;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use crate::frame_clock::register_async_poller_with_retention;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use crate::resource::current_local_future_spawner;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use crate::Scope;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use std::cell::RefCell;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use std::future::Future;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use std::pin::Pin;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use std::rc::Rc;
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
use std::sync::Mutex;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use std::task::{Context, Poll};

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
const MAX_LOCAL_COALESCE_BATCH: usize = 4096;

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
struct WatchMailbox<T> {
    latest: Option<T>,
    ui_scheduled: bool,
    disposed: bool,
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
impl<T> WatchMailbox<T> {
    const fn new() -> Self {
        Self {
            latest: None,
            ui_scheduled: false,
            disposed: false,
        }
    }
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
struct AliveFlagGuard(Arc<AtomicBool>);

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
impl Drop for AliveFlagGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Coalescing reactive watch (`Copy`, `!Send + !Sync`) projecting the latest item emitted
/// by a service `Stream<Item = T>` onto a read-only [`ReadSignal<T>`].
///
/// ```compile_fail
/// use krui_signals::AsyncWatch;
/// fn assert_send<T: Send>() {}
/// assert_send::<AsyncWatch<i32>>();
/// ```
///
/// ```compile_fail
/// use krui_signals::AsyncWatch;
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<AsyncWatch<i32>>();
/// ```
#[repr(transparent)]
pub struct AsyncWatch<T: 'static> {
    /// Latest coalesced stream value exposed as a read-only signal.
    pub value: ReadSignal<T>,
}

impl<T: 'static> Clone for AsyncWatch<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: 'static> Copy for AsyncWatch<T> {}

impl<T: 'static> PartialEq for AsyncWatch<T> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<T: 'static> Eq for AsyncWatch<T> {}

impl<T: fmt::Debug + 'static> fmt::Debug for AsyncWatch<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AsyncWatch")
            .field("value", &self.value.debug_value())
            .finish()
    }
}

impl<T: Default + 'static> Default for AsyncWatch<T> {
    fn default() -> Self {
        Self::constant(T::default())
    }
}

impl<T: 'static> AsyncWatch<T> {
    /// Creates a static [`AsyncWatch`] holding `initial` without a background stream.
    pub fn constant(initial: T) -> Self {
        Self {
            value: Signal::new(initial).read_only(),
        }
    }

    /// Subscribes to `stream` inside the active `Scope`, coalescing rapid bursts in O(1)
    /// and aborting/dropping `stream` immediately when the owning `Scope` is disposed.
    pub fn from_stream<S>(initial: T, stream: S) -> Self
    where
        T: MaybeSend + 'static,
        S: Stream<Item = T> + MaybeSend + 'static,
    {
        let slot = AsyncControlSlot::new_in_current_scope();
        let owner_scope = slot.owner_scope();
        let sig = Signal::new(initial);
        let sig_id = sig.id();
        if !is_scope_alive(owner_scope) {
            drop(stream);
            return Self {
                value: sig.read_only(),
            };
        }
        start_watch_stream(slot, sig_id, Box::pin(stream));
        Self {
            value: sig.read_only(),
        }
    }

    /// Returns `true` if the backing reactive signal is still alive.
    pub fn is_alive(self) -> bool {
        self.value.is_alive()
    }

    /// Borrows the current value if alive, returning `None` after disposal.
    pub fn try_with<R>(self, f: impl FnOnce(&T) -> R) -> Option<R> {
        self.value.try_with(f)
    }
}

impl<T: Default + 'static> AsyncWatch<T> {
    /// Borrows the current value via `f` and subscribes the active `Computed` or `Effect`.
    pub fn with<R>(self, f: impl FnOnce(&T) -> R) -> R {
        self.value.with(f)
    }

    /// Borrows the current value via `f` without subscribing.
    pub fn with_untracked<R>(self, f: impl FnOnce(&T) -> R) -> R {
        self.value.with_untracked(f)
    }
}

impl<T: Clone + 'static> AsyncWatch<T> {
    /// Returns `Some(value)` if alive, or `None` after disposal.
    pub fn try_get(self) -> Option<T> {
        self.value.try_get()
    }
}

impl<T: Clone + Default + 'static> AsyncWatch<T> {
    /// Clones and returns the latest value, subscribing the active `Computed` or `Effect`.
    pub fn get(self) -> T {
        self.value.get()
    }

    /// Clones and returns the latest value without subscribing.
    pub fn get_untracked(self) -> T {
        self.value.get_untracked()
    }
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
fn start_watch_stream<T: MaybeSend + 'static>(
    slot: AsyncControlSlot,
    sig_id: SignalId,
    stream: BoxedAsyncStream<T>,
) {
    let owner_scope = slot.owner_scope();
    let mailbox = Arc::new(Mutex::new(WatchMailbox::<T>::new()));
    let stream_alive = Arc::new(AtomicBool::new(true));

    let mb_bg = Arc::clone(&mailbox);
    let alive_bg = Arc::clone(&stream_alive);
    let slot_bg = slot.clone();
    let Ok(handle) = crate::tokio_bridge::try_tokio_handle() else {
        return;
    };
    let join = handle.spawn(async move {
        let _alive_guard = AliveFlagGuard(alive_bg);
        let mut pinned = stream;
        while let Some(item) = NextStreamItem(&mut pinned).await {
            let (dropped_prev, should_post) = {
                let mut mb = mb_bg
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if mb.disposed {
                    break;
                }
                let prev = mb.latest.replace(item);
                let post = if mb.ui_scheduled {
                    false
                } else {
                    mb.ui_scheduled = true;
                    true
                };
                (prev, post)
            };
            drop(dropped_prev);
            if should_post {
                let mb_ui = Arc::clone(&mb_bg);
                let slot_ui = slot_bg.clone();
                slot_bg.wake().post_to_ui(move || {
                    flush_watch_mailbox(&mb_ui, &slot_ui, sig_id);
                });
            }
        }
    });
    slot.install_abort(0, join.abort_handle());

    let mb_cleanup = mailbox;
    let alive_cleanup = Arc::clone(&stream_alive);
    crate::runtime::register_scope_cleanup(owner_scope, Some(stream_alive), move || {
        let dropped_latest = {
            let mut mb = mb_cleanup
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            mb.disposed = true;
            mb.latest.take()
        };
        drop(dropped_latest);
        alive_cleanup.store(false, Ordering::Release);
        slot.mark_disposed().cancel();
    });
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
fn flush_watch_mailbox<T: 'static>(
    mailbox: &Mutex<WatchMailbox<T>>,
    slot: &AsyncControlSlot,
    sig_id: SignalId,
) {
    let val_opt = {
        let mut mb = mailbox
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        mb.ui_scheduled = false;
        if mb.disposed {
            mb.latest = None;
            return;
        }
        mb.latest.take()
    };
    if let Some(val) = val_opt {
        let owner_scope = slot.owner_scope();
        if !slot.is_disposed() && is_scope_alive(owner_scope) {
            crate::async_backbone::run_in_live_owner_batch(owner_scope, || {
                let sig = Signal::<T>::from_id(sig_id);
                if sig.is_alive() {
                    sig.set(val);
                }
            });
        }
    }
}

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
struct LocalWatchStreamFuture<T: 'static> {
    slot: AsyncControlSlot,
    sig_id: SignalId,
    stream: Option<BoxedAsyncStream<T>>,
    alive: Arc<AtomicBool>,
}

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
impl<T: 'static> Drop for LocalWatchStreamFuture<T> {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
    }
}

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
impl<T: 'static> Future for LocalWatchStreamFuture<T> {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.as_mut().get_mut();
        let owner_scope = this.slot.owner_scope();
        if this.slot.is_disposed() || !is_scope_alive(owner_scope) {
            this.stream = None;
            return Poll::Ready(());
        }
        this.slot.set_local_waker(0, cx.waker());
        let Some(stream) = this.stream.as_mut() else {
            return Poll::Ready(());
        };
        let (latest, ended, hit_cap) = drain_coalesced_stream_items(stream, cx);
        if let Some(val) = latest {
            run_in_live_owner_batch(owner_scope, || {
                let sig = Signal::<T>::from_id(this.sig_id);
                if sig.is_alive() {
                    sig.set(val);
                }
            });
        }
        if ended || this.slot.is_disposed() || !is_scope_alive(owner_scope) {
            this.stream = None;
            return Poll::Ready(());
        }
        if hit_cap {
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    }
}

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
fn drain_coalesced_stream_items<T>(
    stream: &mut BoxedAsyncStream<T>,
    cx: &mut Context<'_>,
) -> (Option<T>, bool, bool) {
    let mut latest = None;
    for _ in 0..MAX_LOCAL_COALESCE_BATCH {
        match stream.as_mut().poll_next(cx) {
            Poll::Ready(Some(item)) => latest = Some(item),
            Poll::Ready(None) => return (latest, true, false),
            Poll::Pending => return (latest, false, false),
        }
    }
    (latest, false, true)
}

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
fn start_watch_stream<T: 'static>(
    slot: AsyncControlSlot,
    sig_id: SignalId,
    stream: BoxedAsyncStream<T>,
) {
    let owner_scope = slot.owner_scope();
    let stream_alive = Arc::new(AtomicBool::new(true));
    if let Some(spawn_local) = current_local_future_spawner() {
        let slot_c = slot.clone();
        let alive_c = Arc::clone(&stream_alive);
        let alive_fut = Arc::clone(&stream_alive);
        crate::runtime::register_scope_cleanup(owner_scope, Some(stream_alive), move || {
            alive_c.store(false, Ordering::Release);
            slot_c.mark_disposed().cancel();
        });
        spawn_local(Box::pin(LocalWatchStreamFuture {
            slot,
            sig_id,
            stream: Some(stream),
            alive: alive_fut,
        }));
        return;
    }

    let local_stream: Rc<RefCell<Option<BoxedAsyncStream<T>>>> =
        Rc::new(RefCell::new(Some(stream)));
    let waker_state = SessionTaskWaker::new(slot.wake().clone());
    let stream_cleanup = Rc::downgrade(&local_stream);
    let slot_cleanup = slot.clone();
    let alive_cleanup = Arc::clone(&stream_alive);
    crate::runtime::register_scope_cleanup(
        owner_scope,
        Some(Arc::clone(&stream_alive)),
        move || {
            alive_cleanup.store(false, Ordering::Release);
            slot_cleanup.mark_disposed().cancel();
            if let Some(cell) = stream_cleanup.upgrade() {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    *guard = None;
                }
            }
        },
    );

    Scope::from_id(owner_scope).run(|| {
        register_async_poller_with_retention(move || {
            poll_local_watch_stream(&slot, sig_id, &local_stream, &waker_state, &stream_alive)
        });
    });
}

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
fn poll_local_watch_stream<T: 'static>(
    slot: &AsyncControlSlot,
    sig_id: SignalId,
    local_stream: &Rc<RefCell<Option<BoxedAsyncStream<T>>>>,
    waker_state: &Arc<SessionTaskWaker>,
    stream_alive: &Arc<AtomicBool>,
) -> (bool, bool) {
    let owner_scope = slot.owner_scope();
    if slot.is_disposed() || !is_scope_alive(owner_scope) {
        drop(local_stream.borrow_mut().take());
        stream_alive.store(false, Ordering::Release);
        return (false, false);
    }
    let Some(mut stream) = local_stream.borrow_mut().take() else {
        stream_alive.store(false, Ordering::Release);
        return (false, false);
    };
    let waker = waker_state.reset_and_as_waker();
    let mut cx = Context::from_waker(&waker);
    let (latest, ended, hit_cap) = drain_coalesced_stream_items(&mut stream, &mut cx);
    let had_value = latest.is_some();
    if let Some(val) = latest {
        run_in_live_owner_batch(owner_scope, || {
            let sig = Signal::<T>::from_id(sig_id);
            if sig.is_alive() {
                sig.set(val);
            }
        });
    }
    if ended || slot.is_disposed() || !is_scope_alive(owner_scope) {
        stream_alive.store(false, Ordering::Release);
        return (false, had_value);
    }
    *local_stream.borrow_mut() = Some(stream);
    if hit_cap || waker_state.take_woken() {
        waker_state.wake_session();
    }
    (true, had_value || hit_cap)
}
