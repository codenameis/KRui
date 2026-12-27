//! Execution dispatch, cancellation, and completion commit helpers for [`AsyncCommand`].

use super::{AsyncCommand, CommandCtrl, CommandPolicy, CommandSignalIds, DoneCallback};
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
use crate::async_backbone::spawn_cancellable_oneshot;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use crate::async_backbone::BoxedAsyncFuture as LocalFut;
use crate::async_backbone::{
    run_in_live_owner_batch, run_owner_batch, AsyncControlSlot, AsyncStatus, BoxedAsyncFuture,
    CancelPayload, MaybeSend,
};
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use crate::async_local::spawn_cancellable_local_with_abort;
use crate::{is_scope_alive, Signal, SignalId};
use std::future::Future;
use std::rc::Rc;

impl<T: 'static, E: 'static> AsyncCommand<T, E> {
    /// Runs `fut` under the configured policy and invokes the UI-local `on_done` callback upon completion.
    ///
    /// Returns `true` if accepted, or `false` if dropped due to [`CommandPolicy::DropWhilePending`]
    /// or a disposed owning `Scope`. `on_done` requires NO `Send` bound and may capture `!Send`
    /// sibling handles such as [`Signal`](crate::Signal) or [`AsyncQuery`](crate::AsyncQuery).
    pub fn run<Fut, OnDone>(self, fut: Fut, on_done: OnDone) -> bool
    where
        T: Clone + MaybeSend + 'static,
        E: Clone + MaybeSend + 'static,
        Fut: Future<Output = Result<T, E>> + MaybeSend + 'static,
        OnDone: FnOnce(Result<T, E>) + 'static,
    {
        self.launch_boxed(
            Box::pin(fut),
            Some(Box::new(on_done)),
            commit_command_with_clone::<T, E>,
        )
    }

    /// Runs `fut` under the configured policy without a completion callback or `Clone` bounds.
    ///
    /// Returns `true` if accepted, or `false` if dropped while pending or after scope disposal.
    pub fn execute<Fut>(self, fut: Fut) -> bool
    where
        T: MaybeSend + 'static,
        E: MaybeSend + 'static,
        Fut: Future<Output = Result<T, E>> + MaybeSend + 'static,
    {
        self.launch_boxed(Box::pin(fut), None, commit_command_without_clone::<T, E>)
    }

    /// Cancels any currently in-flight command execution and drops its pending `on_done` callback.
    pub fn cancel(self) {
        let Some(ctrl) = self.ctrl.try_with_untracked(Rc::clone) else {
            return;
        };
        let Some((_gen, cancel_prev)) = ctrl.slot.cancel_current() else {
            return;
        };
        ctrl.clear_local_state();
        cancel_prev.cancel();
        let ids = self.signal_ids();
        run_in_live_owner_batch(ctrl.slot.owner_scope(), move || {
            let pending_sig = Signal::<bool>::from_id(ids.is_pending);
            let status_sig = Signal::<AsyncStatus>::from_id(ids.status);
            if status_sig.is_alive() {
                pending_sig.set_if_changed(false);
                status_sig.set(AsyncStatus::Idle);
            }
        });
    }

    fn launch_boxed(
        self,
        fut: BoxedAsyncFuture<Result<T, E>>,
        on_done: Option<DoneCallback<T, E>>,
        commit_fn: fn(SignalId, &AsyncControlSlot, u64, CommandSignalIds, Result<T, E>),
    ) -> bool
    where
        T: MaybeSend + 'static,
        E: MaybeSend + 'static,
    {
        let Some(ctrl) = self.ctrl.try_with_untracked(Rc::clone) else {
            return false;
        };
        let owner_scope = ctrl.slot.owner_scope();
        if !is_scope_alive(owner_scope) {
            return false;
        }
        let Some((gen, cancel_prev)) = acquire_command_slot(&ctrl) else {
            return false;
        };
        ctrl.set_on_done(gen, on_done);
        cancel_prev.cancel();
        ctrl.clear_local_active();

        let ids = self.signal_ids();
        run_owner_batch(owner_scope, move || {
            let pending_sig = Signal::<bool>::from_id(ids.is_pending);
            let status_sig = Signal::<AsyncStatus>::from_id(ids.status);
            let error_sig = Signal::<Option<E>>::from_id(ids.error);
            if status_sig.is_alive() {
                pending_sig.set_if_changed(true);
                status_sig.set(AsyncStatus::Pending);
                error_sig.set(None);
            }
        });

        if !ctrl.slot.is_live_generation(gen) || !is_scope_alive(owner_scope) {
            return true;
        }
        self.dispatch_future(&ctrl, gen, ids, fut, commit_fn);
        true
    }

    #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
    fn dispatch_future(
        self,
        ctrl: &Rc<CommandCtrl<T, E>>,
        gen: u64,
        ids: CommandSignalIds,
        fut: BoxedAsyncFuture<Result<T, E>>,
        commit_fn: fn(SignalId, &AsyncControlSlot, u64, CommandSignalIds, Result<T, E>),
    ) where
        T: MaybeSend + 'static,
        E: MaybeSend + 'static,
    {
        let ctrl_id = self.ctrl.id();
        let slot_done = ctrl.slot.clone();
        let slot_abort = ctrl.slot.clone();
        spawn_cancellable_oneshot(
            ctrl.slot.clone(),
            gen,
            fut,
            move |res| commit_fn(ctrl_id, &slot_done, gen, ids, res),
            move || commit_command_abort::<T, E>(ctrl_id, &slot_abort, gen, ids),
        );
    }

    #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
    fn dispatch_future(
        self,
        ctrl: &Rc<CommandCtrl<T, E>>,
        gen: u64,
        ids: CommandSignalIds,
        fut: LocalFut<Result<T, E>>,
        commit_fn: fn(SignalId, &AsyncControlSlot, u64, CommandSignalIds, Result<T, E>),
    ) {
        let ctrl_id = self.ctrl.id();
        let slot_done = ctrl.slot.clone();
        let slot_abort = ctrl.slot.clone();
        spawn_cancellable_local_with_abort(
            ctrl.slot.clone(),
            gen,
            fut,
            (&ctrl.local_active, &ctrl.poller_registered),
            move |res| commit_fn(ctrl_id, &slot_done, gen, ids, res),
            move || commit_command_abort::<T, E>(ctrl_id, &slot_abort, gen, ids),
        );
    }
}

fn acquire_command_slot<T: 'static, E: 'static>(
    ctrl: &CommandCtrl<T, E>,
) -> Option<(u64, CancelPayload)> {
    match ctrl.policy {
        CommandPolicy::DropWhilePending => ctrl
            .slot
            .try_begin_if_idle()
            .map(|gen| (gen, CancelPayload::empty())),
        CommandPolicy::CancelPrevious => ctrl.slot.begin_generation(),
    }
}

fn validate_and_take_callback<T: 'static, E: 'static>(
    ctrl_id: SignalId,
    slot: &AsyncControlSlot,
    gen: u64,
) -> Option<(crate::ScopeId, Option<DoneCallback<T, E>>)> {
    let owner_scope = slot.finish_if_live(gen)?;
    let ctrl_sig = Signal::<Rc<CommandCtrl<T, E>>>::from_id(ctrl_id);
    let ctrl = ctrl_sig.try_with_untracked(Rc::clone)?;
    Some((owner_scope, ctrl.take_on_done_for_gen(gen)))
}

fn commit_command_with_clone<T: Clone + 'static, E: Clone + 'static>(
    ctrl_id: SignalId,
    slot: &AsyncControlSlot,
    gen: u64,
    ids: CommandSignalIds,
    res: Result<T, E>,
) {
    let Some((owner_scope, cb_opt)) = validate_and_take_callback::<T, E>(ctrl_id, slot, gen) else {
        return;
    };
    let cb_res = cb_opt.as_ref().map(|_| res.clone());
    commit_signals_and_run_callback(owner_scope, ids, res, cb_opt, cb_res);
}

fn commit_command_without_clone<T: 'static, E: 'static>(
    ctrl_id: SignalId,
    slot: &AsyncControlSlot,
    gen: u64,
    ids: CommandSignalIds,
    res: Result<T, E>,
) {
    let Some((owner_scope, _cb_opt)) = validate_and_take_callback::<T, E>(ctrl_id, slot, gen)
    else {
        return;
    };
    commit_signals_and_run_callback(owner_scope, ids, res, None, None);
}

fn commit_signals_and_run_callback<T: 'static, E: 'static>(
    owner_scope: crate::ScopeId,
    ids: CommandSignalIds,
    res: Result<T, E>,
    cb_opt: Option<DoneCallback<T, E>>,
    cb_res: Option<Result<T, E>>,
) {
    run_owner_batch(owner_scope, move || {
        let pending_sig = Signal::<bool>::from_id(ids.is_pending);
        let error_sig = Signal::<Option<E>>::from_id(ids.error);
        let last_val_sig = Signal::<Option<T>>::from_id(ids.last_value);
        let status_sig = Signal::<AsyncStatus>::from_id(ids.status);
        if !status_sig.is_alive() {
            return;
        }
        match res {
            Ok(val) => {
                last_val_sig.set(Some(val));
                error_sig.set(None);
                status_sig.set(AsyncStatus::Ready);
                pending_sig.set_if_changed(false);
            }
            Err(err) => {
                error_sig.set(Some(err));
                status_sig.set(AsyncStatus::Failed);
                pending_sig.set_if_changed(false);
            }
        }
        if let (Some(cb), Some(arg)) = (cb_opt, cb_res) {
            cb(arg);
        }
    });
}

fn commit_command_abort<T: 'static, E: 'static>(
    ctrl_id: SignalId,
    slot: &AsyncControlSlot,
    gen: u64,
    ids: CommandSignalIds,
) {
    let Some(owner_scope) = slot.finish_if_live(gen) else {
        return;
    };
    let ctrl_sig = Signal::<Rc<CommandCtrl<T, E>>>::from_id(ctrl_id);
    if let Some(ctrl) = ctrl_sig.try_with_untracked(Rc::clone) {
        drop(ctrl.take_on_done_for_gen(gen));
    }
    run_owner_batch(owner_scope, move || {
        let pending_sig = Signal::<bool>::from_id(ids.is_pending);
        let status_sig = Signal::<AsyncStatus>::from_id(ids.status);
        if status_sig.is_alive() {
            pending_sig.set_if_changed(false);
            status_sig.set(AsyncStatus::Idle);
        }
    });
}
