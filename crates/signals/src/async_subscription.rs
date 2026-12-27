//! Event-stream subscription primitive (`AsyncSubscription`) delivering every pushed item
//! without loss inside a bounded buffer to a UI-local `!Send` callback.

use crate::async_backbone::{
    run_in_live_owner_batch, AsyncControlSlot, BoxedAsyncStream, MaybeSend,
};
use crate::{is_scope_alive, Signal};
use futures_core::Stream;
use std::cell::RefCell;
use std::fmt;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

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
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
use crate::SignalId;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use std::future::Future;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use std::pin::Pin;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use std::task::{Context, Poll};

const SUBSCRIPTION_BUFFER_CAPACITY: usize = 256;

struct SubCtrl {
    slot: AsyncControlSlot,
    alive: Arc<AtomicBool>,
    drop_ui: Rc<dyn Fn()>,
}

impl SubCtrl {
    fn deactivate(&self) {
        self.alive.store(false, Ordering::Release);
        self.slot.mark_disposed().cancel();
        (self.drop_ui)();
    }
}

impl Drop for SubCtrl {
    fn drop(&mut self) {
        self.deactivate();
    }
}

/// Handle (`Copy`, `!Send + !Sync`) to an active event stream subscription bound to a `Scope`.
///
/// ```compile_fail
/// use krui_signals::AsyncSubscription;
/// fn assert_send<T: Send>() {}
/// assert_send::<AsyncSubscription>();
/// ```
///
/// ```compile_fail
/// use krui_signals::AsyncSubscription;
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<AsyncSubscription>();
/// ```
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct AsyncSubscription {
    ctrl: Signal<Rc<SubCtrl>>,
    _marker: PhantomData<*const ()>,
}

impl fmt::Debug for AsyncSubscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AsyncSubscription")
            .field("active", &self.is_active())
            .finish()
    }
}

impl AsyncSubscription {
    /// Subscribes to `stream` inside the current `Scope`, forwarding every emitted event `T`
    /// to the UI-local `on_event` callback inside `batch`.
    ///
    /// Automatically cancels and drops `stream` and `on_event` when the owning `Scope` disposes.
    pub fn bind_in_scope<T, S, OnEvent>(stream: S, on_event: OnEvent) -> Self
    where
        T: MaybeSend + 'static,
        S: Stream<Item = T> + MaybeSend + 'static,
        OnEvent: FnMut(T) + 'static,
    {
        let slot = AsyncControlSlot::new_in_current_scope();
        let owner_scope = slot.owner_scope();
        let alive = Arc::new(AtomicBool::new(is_scope_alive(owner_scope)));
        let drop_ui: Rc<dyn Fn()> = if is_scope_alive(owner_scope) {
            start_subscription_driver(
                slot.clone(),
                Arc::clone(&alive),
                Box::pin(stream),
                Box::new(on_event),
            )
        } else {
            drop(stream);
            drop(on_event);
            Rc::new(|| {})
        };
        let slot_c = slot.clone();
        let alive_c = Arc::clone(&alive);
        let drop_ui_c = Rc::clone(&drop_ui);
        let ctrl_rc = Rc::new(SubCtrl {
            slot,
            alive: Arc::clone(&alive),
            drop_ui,
        });
        let ctrl_sig = Signal::new(ctrl_rc);
        crate::runtime::register_scope_cleanup(owner_scope, Some(alive), move || {
            alive_c.store(false, Ordering::Release);
            slot_c.mark_disposed().cancel();
            (drop_ui_c)();
        });
        Self {
            ctrl: ctrl_sig,
            _marker: PhantomData,
        }
    }

    /// Returns `true` if the subscription is still active and its owning `Scope` is alive.
    pub fn is_active(self) -> bool {
        self.ctrl.is_alive()
            && self
                .ctrl
                .try_with_untracked(|c| !c.slot.is_disposed() && c.alive.load(Ordering::Acquire))
                .unwrap_or(false)
    }

    /// Explicitly stops the subscription and drops both the background stream and UI callback.
    pub fn unsubscribe(self) {
        if let Some(ctrl) = self.ctrl.try_with_untracked(Rc::clone) {
            ctrl.deactivate();
        }
    }
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
struct TokioAliveGuard(Arc<AtomicBool>);

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
impl Drop for TokioAliveGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
struct SubUiState<T: 'static> {
    rx: tokio::sync::mpsc::Receiver<T>,
    on_event: Box<dyn FnMut(T)>,
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
fn start_subscription_driver<T: MaybeSend + 'static>(
    slot: AsyncControlSlot,
    alive: Arc<AtomicBool>,
    stream: BoxedAsyncStream<T>,
    on_event: Box<dyn FnMut(T)>,
) -> Rc<dyn Fn()> {
    let (tx, rx) = tokio::sync::mpsc::channel::<T>(SUBSCRIPTION_BUFFER_CAPACITY);
    let ui_cell: Rc<RefCell<Option<SubUiState<T>>>> =
        Rc::new(RefCell::new(Some(SubUiState { rx, on_event })));
    let ui_weak = Rc::downgrade(&ui_cell);
    let ui_sig = Signal::new(ui_cell);
    let ui_sig_id = ui_sig.id();
    let drain_scheduled = Arc::new(AtomicBool::new(false));

    let slot_bg = slot.clone();
    let alive_bg = Arc::clone(&alive);
    let sched_bg = Arc::clone(&drain_scheduled);
    let join = match crate::tokio_bridge::try_tokio_handle() {
        Ok(h) => h.spawn(async move {
            let _alive_guard = TokioAliveGuard(Arc::clone(&alive_bg));
            let mut pinned = stream;
            while let Some(item) = NextStreamItem(&mut pinned).await {
                if tx.send(item).await.is_err() {
                    break;
                }
                if !sched_bg.swap(true, Ordering::SeqCst) {
                    let sched_ui = Arc::clone(&sched_bg);
                    let slot_ui = slot_bg.clone();
                    let alive_ui = Arc::clone(&alive_bg);
                    slot_bg.wake().post_to_ui(move || {
                        drain_tokio_subscription::<T>(ui_sig_id, &sched_ui, &slot_ui, &alive_ui);
                    });
                }
            }
            drop(tx);
            drop(_alive_guard);
            if !sched_bg.swap(true, Ordering::SeqCst) {
                let sched_ui = Arc::clone(&sched_bg);
                let slot_ui = slot_bg.clone();
                let alive_ui = Arc::clone(&alive_bg);
                slot_bg.wake().post_to_ui(move || {
                    drain_tokio_subscription::<T>(ui_sig_id, &sched_ui, &slot_ui, &alive_ui);
                });
            }
        }),
        Err(_) => {
            alive_bg.store(false, Ordering::Release);
            return Rc::new(|| {});
        }
    };
    slot.install_abort(0, join.abort_handle());

    Rc::new(move || {
        if let Some(cell) = ui_weak.upgrade() {
            if let Ok(mut guard) = cell.try_borrow_mut() {
                if let Some(mut st) = guard.take() {
                    st.rx.close();
                }
            }
        }
    })
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
fn drain_tokio_batch<T: 'static>(
    state: &mut SubUiState<T>,
    slot: &AsyncControlSlot,
    owner_scope: crate::ScopeId,
) -> (bool, bool) {
    let mut disconnected = false;
    let mut hit_cap = true;
    run_in_live_owner_batch(owner_scope, || {
        for _ in 0..SUBSCRIPTION_BUFFER_CAPACITY {
            if slot.is_disposed() || !is_scope_alive(owner_scope) {
                hit_cap = false;
                break;
            }
            match state.rx.try_recv() {
                Ok(item) => (state.on_event)(item),
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                    hit_cap = false;
                    break;
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                    disconnected = true;
                    hit_cap = false;
                    break;
                }
            }
        }
    });
    (disconnected, hit_cap)
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
fn drain_tokio_subscription<T: 'static>(
    ui_sig_id: SignalId,
    drain_scheduled: &Arc<AtomicBool>,
    slot: &AsyncControlSlot,
    alive: &Arc<AtomicBool>,
) {
    let owner_scope = slot.owner_scope();
    if slot.is_disposed() || !is_scope_alive(owner_scope) {
        drain_scheduled.store(false, Ordering::SeqCst);
        return;
    }
    let ui_sig = Signal::<Rc<RefCell<Option<SubUiState<T>>>>>::from_id(ui_sig_id);
    let Some(ui_rc) = ui_sig.try_with_untracked(Rc::clone) else {
        drain_scheduled.store(false, Ordering::SeqCst);
        return;
    };
    let Some(mut state) = ui_rc.borrow_mut().take() else {
        drain_scheduled.store(false, Ordering::SeqCst);
        return;
    };
    let (disconnected, hit_cap) = drain_tokio_batch(&mut state, slot, owner_scope);
    if !disconnected && !slot.is_disposed() && is_scope_alive(owner_scope) {
        *ui_rc.borrow_mut() = Some(state);
        drain_scheduled.store(false, Ordering::SeqCst);
        let has_more = hit_cap || ui_rc.borrow().as_ref().is_some_and(|s| !s.rx.is_empty());
        if has_more && !drain_scheduled.swap(true, Ordering::SeqCst) {
            let sched_ui = Arc::clone(drain_scheduled);
            let slot_ui = slot.clone();
            let alive_ui = Arc::clone(alive);
            slot.wake().post_to_ui(move || {
                drain_tokio_subscription::<T>(ui_sig_id, &sched_ui, &slot_ui, &alive_ui);
            });
        }
    } else {
        state.rx.close();
        alive.store(false, Ordering::Release);
        drain_scheduled.store(false, Ordering::SeqCst);
    }
}

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
struct LocalSubInner<T: 'static> {
    stream: BoxedAsyncStream<T>,
    on_event: Box<dyn FnMut(T)>,
}

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
struct LocalSubFuture<T: 'static> {
    slot: AsyncControlSlot,
    alive: Arc<AtomicBool>,
    state: Rc<RefCell<Option<LocalSubInner<T>>>>,
}

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
impl<T: 'static> Drop for LocalSubFuture<T> {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
    }
}

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
impl<T: 'static> Future for LocalSubFuture<T> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        self.slot.set_local_waker(0, cx.waker());
        let (keep, _did_work, hit_cap) =
            poll_local_sub_inner(&self.slot, &self.alive, &self.state, cx);
        if !keep {
            return Poll::Ready(());
        }
        if hit_cap {
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    }
}

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
fn start_subscription_driver<T: 'static>(
    slot: AsyncControlSlot,
    alive: Arc<AtomicBool>,
    stream: BoxedAsyncStream<T>,
    on_event: Box<dyn FnMut(T)>,
) -> Rc<dyn Fn()> {
    let owner_scope = slot.owner_scope();
    let state = Rc::new(RefCell::new(Some(LocalSubInner { stream, on_event })));
    let _pin_sig = Signal::new(Rc::clone(&state));
    let state_drop = Rc::downgrade(&state);

    if let Some(spawn_local) = current_local_future_spawner() {
        spawn_local(Box::pin(LocalSubFuture { slot, alive, state }));
    } else {
        let waker_state = SessionTaskWaker::new(slot.wake().clone());
        Scope::from_id(owner_scope).run(|| {
            register_async_poller_with_retention(move || {
                let waker = waker_state.reset_and_as_waker();
                let mut cx = Context::from_waker(&waker);
                let (keep, did_work, hit_cap) =
                    poll_local_sub_inner(&slot, &alive, &state, &mut cx);
                if keep && (hit_cap || waker_state.take_woken()) {
                    waker_state.wake_session();
                }
                (keep, did_work)
            });
        });
    }

    Rc::new(move || {
        if let Some(cell) = state_drop.upgrade() {
            if let Ok(mut guard) = cell.try_borrow_mut() {
                *guard = None;
            }
        }
    })
}

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
fn poll_local_sub_inner<T: 'static>(
    slot: &AsyncControlSlot,
    alive: &Arc<AtomicBool>,
    cell: &Rc<RefCell<Option<LocalSubInner<T>>>>,
    cx: &mut Context<'_>,
) -> (bool, bool, bool) {
    let owner_scope = slot.owner_scope();
    if slot.is_disposed() || !is_scope_alive(owner_scope) {
        if let Ok(mut g) = cell.try_borrow_mut() {
            *g = None;
        }
        alive.store(false, Ordering::Release);
        return (false, false, false);
    }
    let Some(mut inner) = cell.borrow_mut().take() else {
        alive.store(false, Ordering::Release);
        return (false, false, false);
    };
    let mut items = Vec::new();
    let mut ended = false;
    let mut hit_cap = false;
    for _ in 0..SUBSCRIPTION_BUFFER_CAPACITY {
        match inner.stream.as_mut().poll_next(cx) {
            Poll::Ready(Some(item)) => items.push(item),
            Poll::Ready(None) => {
                ended = true;
                break;
            }
            Poll::Pending => break,
        }
    }
    if !ended && items.len() == SUBSCRIPTION_BUFFER_CAPACITY {
        hit_cap = true;
    }
    let had_items = !items.is_empty();
    if had_items {
        run_in_live_owner_batch(owner_scope, || {
            for item in items {
                if slot.is_disposed() || !is_scope_alive(owner_scope) {
                    break;
                }
                (inner.on_event)(item);
            }
        });
    }
    if ended || slot.is_disposed() || !is_scope_alive(owner_scope) {
        alive.store(false, Ordering::Release);
        return (false, had_items, false);
    }
    *cell.borrow_mut() = Some(inner);
    (true, had_items || hit_cap, hit_cap)
}
