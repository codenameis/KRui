//! Latest-Wins asynchronous query primitive (`AsyncQuery<T, E>`) with single-slot
//! `Scope` cancellation and zero `Send` requirement on local factory closures.

use crate::async_backbone::{
    run_in_live_owner_batch, run_owner_batch, AsyncControlSlot, AsyncStatus, BoxedAsyncFuture,
    MaybeSend,
};
use crate::{is_scope_alive, ReadSignal, Signal, SignalId};
use std::cell::RefCell;
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::rc::Rc;

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
use crate::async_backbone::spawn_cancellable_oneshot;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use crate::async_backbone::BoxedAsyncFuture as LocalFut;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use crate::async_local::{spawn_cancellable_local_with_abort, LocalActiveSlot};
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use std::cell::Cell;

type QueryFactory<T, E> = Rc<dyn Fn() -> BoxedAsyncFuture<Result<T, E>>>;

#[derive(Clone, Copy)]
struct QuerySignalIds {
    data: SignalId,
    error: SignalId,
    status: SignalId,
    is_loading: SignalId,
}

struct QueryCtrl<T: 'static, E: 'static> {
    slot: AsyncControlSlot,
    factory: RefCell<Option<QueryFactory<T, E>>>,
    #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
    local_active: LocalActiveSlot<Result<T, E>>,
    #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
    poller_registered: Rc<Cell<bool>>,
}

impl<T: 'static, E: 'static> QueryCtrl<T, E> {
    fn clear_local_state(&self) {
        if let Ok(mut fac) = self.factory.try_borrow_mut() {
            *fac = None;
        }
        self.clear_local_active();
    }

    #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
    fn clear_local_active(&self) {}

    #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
    fn clear_local_active(&self) {
        if let Ok(mut act) = self.local_active.try_borrow_mut() {
            *act = None;
        }
    }
}

impl<T: 'static, E: 'static> Drop for QueryCtrl<T, E> {
    fn drop(&mut self) {
        self.clear_local_state();
    }
}

/// Latest-Wins asynchronous query handle (`Copy`, `!Send + !Sync`) owned by its creation `Scope`.
///
/// ```compile_fail
/// use krui_signals::AsyncQuery;
/// fn assert_send<T: Send>() {}
/// assert_send::<AsyncQuery<i32, String>>();
/// ```
///
/// ```compile_fail
/// use krui_signals::AsyncQuery;
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<AsyncQuery<i32, String>>();
/// ```
pub struct AsyncQuery<T: 'static, E: 'static> {
    /// Latest successfully fetched value (or initial value before completion).
    pub data: ReadSignal<T>,
    /// Error from the most recent failed query, cleared when a new fetch starts or succeeds.
    pub error: ReadSignal<Option<E>>,
    /// Current query lifecycle state.
    pub status: ReadSignal<AsyncStatus>,
    /// `true` while the latest query generation is in flight.
    pub is_loading: ReadSignal<bool>,
    ctrl: Signal<Rc<QueryCtrl<T, E>>>,
    _marker: PhantomData<*const (T, E)>,
}

impl<T: 'static, E: 'static> Clone for AsyncQuery<T, E> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: 'static, E: 'static> Copy for AsyncQuery<T, E> {}

impl<T: 'static, E: 'static> PartialEq for AsyncQuery<T, E> {
    fn eq(&self, other: &Self) -> bool {
        self.ctrl == other.ctrl
    }
}

impl<T: 'static, E: 'static> Eq for AsyncQuery<T, E> {}

impl<T: fmt::Debug + 'static, E: fmt::Debug + 'static> fmt::Debug for AsyncQuery<T, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AsyncQuery")
            .field("status", &self.status.debug_value())
            .field("is_loading", &self.is_loading.debug_value())
            .field("data", &self.data.debug_value())
            .finish()
    }
}

impl<T: Default + 'static, E: 'static> Default for AsyncQuery<T, E> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Default + 'static, E: 'static> AsyncQuery<T, E> {
    /// Creates an idle [`AsyncQuery`] initialized with `T::default()` in the active `Scope`.
    pub fn new() -> Self {
        Self::with_initial(T::default())
    }
}

impl<T: 'static, E: 'static> AsyncQuery<T, E> {
    /// Creates an idle [`AsyncQuery`] initialized with `initial` in the active `Scope`.
    pub fn with_initial(initial: T) -> Self {
        let slot = AsyncControlSlot::new_in_current_scope();
        let owner_scope = slot.owner_scope();
        let data_sig = Signal::new(initial);
        let error_sig = Signal::new(None);
        let status_sig = Signal::new(AsyncStatus::Idle);
        let loading_sig = Signal::new(false);
        let ctrl_rc = Rc::new(QueryCtrl {
            slot: slot.clone(),
            factory: RefCell::new(None),
            #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
            local_active: Rc::new(RefCell::new(None)),
            #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
            poller_registered: Rc::new(Cell::new(false)),
        });
        let ctrl_weak = Rc::downgrade(&ctrl_rc);
        let ctrl_sig = Signal::new(ctrl_rc);
        // Single reusable scope-cleanup slot (`active_flag = None` prevents pruning across refetches).
        crate::runtime::register_scope_cleanup(owner_scope, None, move || {
            slot.mark_disposed().cancel();
            if let Some(rc) = ctrl_weak.upgrade() {
                rc.clear_local_state();
            }
        });
        Self {
            data: data_sig.read_only(),
            error: error_sig.read_only(),
            status: status_sig.read_only(),
            is_loading: loading_sig.read_only(),
            ctrl: ctrl_sig,
            _marker: PhantomData,
        }
    }

    /// Returns `true` if this query's owning `Scope` is still alive and undisposed.
    pub fn is_alive(self) -> bool {
        self.ctrl.is_alive()
            && self
                .ctrl
                .try_with_untracked(|c| !c.slot.is_disposed())
                .unwrap_or(false)
    }

    fn signal_ids(self) -> QuerySignalIds {
        QuerySignalIds {
            data: self.data.id(),
            error: self.error.id(),
            status: self.status.id(),
            is_loading: self.is_loading.id(),
        }
    }

    /// Starts a one-shot query future, superseding and aborting any prior in-flight request.
    pub fn fetch<Fut>(self, fut: Fut)
    where
        T: MaybeSend + 'static,
        E: MaybeSend + 'static,
        Fut: Future<Output = Result<T, E>> + MaybeSend + 'static,
    {
        let Some(ctrl) = self.ctrl.try_with_untracked(Rc::clone) else {
            return;
        };
        if let Ok(mut fac) = ctrl.factory.try_borrow_mut() {
            *fac = None;
        }
        self.launch_boxed(&ctrl, Box::pin(fut));
    }

    /// Stores a local future factory (no `Send` bound required on `factory`) and executes it once.
    ///
    /// Subsequent [`Self::refetch`] calls invoke this factory again.
    pub fn fetch_with<F, Fut>(self, factory: F)
    where
        T: MaybeSend + 'static,
        E: MaybeSend + 'static,
        F: Fn() -> Fut + 'static,
        Fut: Future<Output = Result<T, E>> + MaybeSend + 'static,
    {
        let Some(ctrl) = self.ctrl.try_with_untracked(Rc::clone) else {
            return;
        };
        let boxed_factory: QueryFactory<T, E> = Rc::new(move || Box::pin(factory()));
        if let Ok(mut slot) = ctrl.factory.try_borrow_mut() {
            *slot = Some(Rc::clone(&boxed_factory));
        }
        let fut = boxed_factory();
        self.launch_boxed(&ctrl, fut);
    }

    /// Re-runs the most recent [`Self::fetch_with`] factory if one is registered and alive.
    pub fn refetch(self)
    where
        T: MaybeSend + 'static,
        E: MaybeSend + 'static,
    {
        let Some(ctrl) = self.ctrl.try_with_untracked(Rc::clone) else {
            return;
        };
        let maybe_factory = ctrl.factory.try_borrow().ok().and_then(|f| f.clone());
        if let Some(factory) = maybe_factory {
            let fut = factory();
            self.launch_boxed(&ctrl, fut);
        }
    }

    /// Cancels any currently in-flight query generation without clearing existing `data`.
    pub fn cancel(self) {
        let Some(ctrl) = self.ctrl.try_with_untracked(Rc::clone) else {
            return;
        };
        let Some((_gen, cancel_prev)) = ctrl.slot.cancel_current() else {
            return;
        };
        cancel_prev.cancel();
        ctrl.clear_local_active();
        let ids = self.signal_ids();
        run_in_live_owner_batch(ctrl.slot.owner_scope(), move || {
            let status_sig = Signal::<AsyncStatus>::from_id(ids.status);
            let loading_sig = Signal::<bool>::from_id(ids.is_loading);
            if status_sig.is_alive() {
                status_sig.set(AsyncStatus::Idle);
                loading_sig.set_if_changed(false);
            }
        });
    }

    fn launch_boxed(self, ctrl: &Rc<QueryCtrl<T, E>>, fut: BoxedAsyncFuture<Result<T, E>>)
    where
        T: MaybeSend + 'static,
        E: MaybeSend + 'static,
    {
        let owner_scope = ctrl.slot.owner_scope();
        if !is_scope_alive(owner_scope) {
            return;
        }
        let Some((generation, cancel_prev)) = ctrl.slot.begin_generation() else {
            return;
        };
        cancel_prev.cancel();
        ctrl.clear_local_active();

        let ids = self.signal_ids();
        run_owner_batch(owner_scope, move || {
            let status_sig = Signal::<AsyncStatus>::from_id(ids.status);
            let loading_sig = Signal::<bool>::from_id(ids.is_loading);
            let error_sig = Signal::<Option<E>>::from_id(ids.error);
            if status_sig.is_alive() {
                status_sig.set(AsyncStatus::Pending);
                loading_sig.set_if_changed(true);
                error_sig.set(None);
            }
        });

        if !ctrl.slot.is_live_generation(generation) || !is_scope_alive(owner_scope) {
            return;
        }
        self.dispatch_future(ctrl, generation, ids, fut);
    }

    #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
    fn dispatch_future(
        self,
        ctrl: &Rc<QueryCtrl<T, E>>,
        generation: u64,
        ids: QuerySignalIds,
        fut: BoxedAsyncFuture<Result<T, E>>,
    ) where
        T: MaybeSend + 'static,
        E: MaybeSend + 'static,
    {
        let slot_done = ctrl.slot.clone();
        let slot_abort = ctrl.slot.clone();
        if !ctrl.slot.is_live_generation(generation) || !is_scope_alive(ctrl.slot.owner_scope()) {
            return;
        }
        spawn_cancellable_oneshot(
            ctrl.slot.clone(),
            generation,
            fut,
            move |res| commit_query_result(&slot_done, generation, ids, res),
            move || commit_query_abort(&slot_abort, generation, ids),
        );
    }

    #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
    fn dispatch_future(
        self,
        ctrl: &Rc<QueryCtrl<T, E>>,
        generation: u64,
        ids: QuerySignalIds,
        fut: LocalFut<Result<T, E>>,
    ) {
        let slot_done = ctrl.slot.clone();
        let slot_abort = ctrl.slot.clone();
        if !ctrl.slot.is_live_generation(generation) || !is_scope_alive(ctrl.slot.owner_scope()) {
            return;
        }
        spawn_cancellable_local_with_abort(
            ctrl.slot.clone(),
            generation,
            fut,
            (&ctrl.local_active, &ctrl.poller_registered),
            move |res| commit_query_result(&slot_done, generation, ids, res),
            move || commit_query_abort(&slot_abort, generation, ids),
        );
    }
}

fn commit_query_result<T: 'static, E: 'static>(
    slot: &AsyncControlSlot,
    generation: u64,
    ids: QuerySignalIds,
    res: Result<T, E>,
) {
    let Some(owner_scope) = slot.finish_if_live(generation) else {
        return;
    };
    run_owner_batch(owner_scope, move || {
        let data_sig = Signal::<T>::from_id(ids.data);
        let error_sig = Signal::<Option<E>>::from_id(ids.error);
        let status_sig = Signal::<AsyncStatus>::from_id(ids.status);
        let loading_sig = Signal::<bool>::from_id(ids.is_loading);
        if !status_sig.is_alive() {
            return;
        }
        match res {
            Ok(val) => {
                data_sig.set(val);
                error_sig.set(None);
                status_sig.set(AsyncStatus::Ready);
                loading_sig.set_if_changed(false);
            }
            Err(err) => {
                error_sig.set(Some(err));
                status_sig.set(AsyncStatus::Failed);
                loading_sig.set_if_changed(false);
            }
        }
    });
}

fn commit_query_abort(slot: &AsyncControlSlot, generation: u64, ids: QuerySignalIds) {
    let Some(owner_scope) = slot.finish_if_live(generation) else {
        return;
    };
    run_owner_batch(owner_scope, move || {
        let status_sig = Signal::<AsyncStatus>::from_id(ids.status);
        let loading_sig = Signal::<bool>::from_id(ids.is_loading);
        if status_sig.is_alive() {
            status_sig.set(AsyncStatus::Idle);
            loading_sig.set_if_changed(false);
        }
    });
}
