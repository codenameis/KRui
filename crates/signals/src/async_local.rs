//! Non-`tokio` (`wasm32` / local poller) single-thread future scheduling helpers.

#![cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]

use crate::async_backbone::{run_in_live_owner_batch, AsyncControlSlot, BoxedAsyncFuture};
use crate::frame_clock::register_async_poller_with_retention;
use crate::resource::current_local_future_spawner;
use crate::session_hub::SessionWakeHandle;
use crate::{is_scope_alive, Scope};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

pub(crate) type LocalPendingTask<O> = (u64, BoxedAsyncFuture<O>, Box<dyn FnOnce(O)>);
pub(crate) type LocalActiveSlot<O> = Rc<RefCell<Option<LocalPendingTask<O>>>>;

pub(crate) struct SessionTaskWaker {
    woken: AtomicBool,
    wake_handle: SessionWakeHandle,
}

impl SessionTaskWaker {
    pub(crate) fn new(wake_handle: SessionWakeHandle) -> Arc<Self> {
        Arc::new(Self {
            woken: AtomicBool::new(false),
            wake_handle,
        })
    }

    pub(crate) fn reset_and_as_waker(self: &Arc<Self>) -> Waker {
        self.woken.store(false, Ordering::Release);
        Waker::from(Arc::clone(self))
    }

    pub(crate) fn take_woken(&self) -> bool {
        self.woken.swap(false, Ordering::AcqRel)
    }

    pub(crate) fn wake_session(&self) {
        self.wake_handle.wake();
    }
}

impl Wake for SessionTaskWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.woken.store(true, Ordering::Release);
        self.wake_handle.wake();
    }
}

struct CancellableLocalFuture<O> {
    slot: AsyncControlSlot,
    gen: u64,
    fut: BoxedAsyncFuture<O>,
    on_complete: Option<Box<dyn FnOnce(O)>>,
}

impl<O: 'static> Future for CancellableLocalFuture<O> {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.as_mut().get_mut();
        if !this.slot.is_live_generation(this.gen) || !is_scope_alive(this.slot.owner_scope()) {
            this.on_complete = None;
            return Poll::Ready(());
        }
        this.slot.set_local_waker(this.gen, cx.waker());
        match this.fut.as_mut().poll(cx) {
            Poll::Ready(val) => {
                if this.slot.finish_generation(this.gen) {
                    if let Some(cb) = this.on_complete.take() {
                        run_in_live_owner_batch(this.slot.owner_scope(), || cb(val));
                    }
                }
                Poll::Ready(())
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

pub(crate) fn spawn_cancellable_local<O, OnComplete>(
    slot: AsyncControlSlot,
    gen: u64,
    fut: BoxedAsyncFuture<O>,
    local_active: &LocalActiveSlot<O>,
    poller_registered: &Rc<Cell<bool>>,
    on_complete: OnComplete,
) where
    O: 'static,
    OnComplete: FnOnce(O) + 'static,
{
    if let Some(spawn_local) = current_local_future_spawner() {
        spawn_local(Box::pin(CancellableLocalFuture {
            slot,
            gen,
            fut,
            on_complete: Some(Box::new(on_complete)),
        }));
        return;
    }

    let owner_scope = slot.owner_scope();
    let waker_state = SessionTaskWaker::new(slot.wake().clone());
    let mut boxed_fut = fut;
    let waker = waker_state.reset_and_as_waker();
    let mut cx = Context::from_waker(&waker);
    match boxed_fut.as_mut().poll(&mut cx) {
        Poll::Ready(val) => {
            if slot.finish_generation(gen) {
                run_in_live_owner_batch(owner_scope, || on_complete(val));
            }
            return;
        }
        Poll::Pending => {
            if !slot.is_live_generation(gen) || !is_scope_alive(owner_scope) {
                return;
            }
            *local_active.borrow_mut() = Some((gen, boxed_fut, Box::new(on_complete)));
            if waker_state.take_woken() {
                waker_state.wake_session();
            }
        }
    }

    if poller_registered.replace(true) {
        return;
    }

    let slot_p = slot;
    let active_p = Rc::clone(local_active);
    let reg_flag = Rc::clone(poller_registered);
    let waker_p = waker_state;
    Scope::from_id(owner_scope).run(|| {
        register_async_poller_with_retention(move || {
            poll_local_active_slot(&slot_p, &active_p, &reg_flag, &waker_p)
        });
    });
}

fn poll_local_active_slot<O: 'static>(
    slot: &AsyncControlSlot,
    local_active: &LocalActiveSlot<O>,
    reg_flag: &Rc<Cell<bool>>,
    waker_state: &Arc<SessionTaskWaker>,
) -> (bool, bool) {
    let owner_scope = slot.owner_scope();
    if !is_scope_alive(owner_scope) || slot.is_disposed() {
        let _ = local_active.borrow_mut().take();
        reg_flag.set(false);
        return (false, false);
    }
    let Some((gen, mut fut, cb)) = local_active.borrow_mut().take() else {
        reg_flag.set(false);
        return (false, false);
    };
    if !slot.is_live_generation(gen) {
        reg_flag.set(false);
        return (false, false);
    }
    let waker = waker_state.reset_and_as_waker();
    let mut cx = Context::from_waker(&waker);
    match fut.as_mut().poll(&mut cx) {
        Poll::Ready(val) => {
            reg_flag.set(false);
            if slot.finish_generation(gen) {
                run_in_live_owner_batch(owner_scope, || cb(val));
                return (false, true);
            }
            (false, false)
        }
        Poll::Pending => {
            if slot.is_live_generation(gen) && is_scope_alive(owner_scope) {
                *local_active.borrow_mut() = Some((gen, fut, cb));
                if waker_state.take_woken() {
                    waker_state.wake_session();
                }
                (true, false)
            } else {
                reg_flag.set(false);
                (false, false)
            }
        }
    }
}
