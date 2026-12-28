//! Mutation command primitive (`AsyncCommand<T, E>`) with concurrency policies
//! (`DropWhilePending`, `CancelPrevious`) and UI-local `!Send` completion callbacks.

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use crate::async_backbone::BoxedAsyncFuture as LocalFut;
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
use crate::async_backbone::spawn_cancellable_oneshot;
use crate::async_backbone::{
    AsyncControlSlot, AsyncStatus, BoxedAsyncFuture, CancelPayload, MaybeSend,
    run_in_live_owner_batch, run_owner_batch,
};
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use crate::async_local::{LocalActiveSlot, spawn_cancellable_local_with_abort};
use crate::{ReadSignal, Signal, SignalId, is_scope_alive};
use std::cell::RefCell;
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::rc::Rc;

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use std::cell::Cell;

type DoneCallback<T, E> = Box<dyn FnOnce(Result<T, E>)>;

/// Re-entrancy policy applied when [`AsyncCommand::run`] or [`AsyncCommand::execute`] is invoked
/// while a previous command invocation is still pending.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CommandPolicy {
    /// Ignore overlapping invocations until the in-flight operation settles (duplicate-click guard).
    #[default]
    DropWhilePending,
    /// Abort the previous in-flight operation and start the new one immediately.
    CancelPrevious,
}

#[derive(Clone, Copy)]
struct CommandSignalIds {
    is_pending: SignalId,
    error: SignalId,
    last_value: SignalId,
    status: SignalId,
}

struct CommandCtrl<T: 'static, E: 'static> {
    policy: CommandPolicy,
    slot: AsyncControlSlot,
    pending_on_done: RefCell<Option<(u64, DoneCallback<T, E>)>>,
    #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
    local_active: LocalActiveSlot<Result<T, E>>,
    #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
    poller_registered: Rc<Cell<bool>>,
}

impl<T: 'static, E: 'static> CommandCtrl<T, E> {
    fn take_on_done_for_gen(&self, target_gen: u64) -> Option<DoneCallback<T, E>> {
        let mut slot = self.pending_on_done.try_borrow_mut().ok()?;
        let (stored_gen, _) = slot.as_ref()?;
        if *stored_gen == target_gen {
            slot.take().map(|(_, cb)| cb)
        } else {
            None
        }
    }

    fn set_on_done(&self, generation: u64, on_done: Option<DoneCallback<T, E>>) {
        if let Ok(mut slot) = self.pending_on_done.try_borrow_mut() {
            *slot = on_done.map(|cb| (generation, cb));
        }
    }

    fn clear_local_state(&self) {
        if let Ok(mut slot) = self.pending_on_done.try_borrow_mut() {
            *slot = None;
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

impl<T: 'static, E: 'static> Drop for CommandCtrl<T, E> {
    fn drop(&mut self) {
        self.clear_local_state();
    }
}

/// Asynchronous mutation handle (`Copy`, `!Send + !Sync`) supporting duplicate-submit protection
/// and UI-local `!Send` completion callbacks.
///
/// ```compile_fail
/// use krui_signals::AsyncCommand;
/// fn assert_send<T: Send>() {}
/// assert_send::<AsyncCommand<(), String>>();
/// ```
///
/// ```compile_fail
/// use krui_signals::AsyncCommand;
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<AsyncCommand<(), String>>();
/// ```
pub struct AsyncCommand<T: 'static, E: 'static> {
    /// `true` while an accepted command execution is in flight.
    pub is_pending: ReadSignal<bool>,
    /// Error returned by the most recent failed execution, cleared on next execution or success.
    pub error: ReadSignal<Option<E>>,
    /// Value produced by the most recent successful execution.
    pub last_value: ReadSignal<Option<T>>,
    /// Current command lifecycle state.
    pub status: ReadSignal<AsyncStatus>,
    ctrl: Signal<Rc<CommandCtrl<T, E>>>,
    _marker: PhantomData<*const (T, E)>,
}

impl<T: 'static, E: 'static> Clone for AsyncCommand<T, E> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: 'static, E: 'static> Copy for AsyncCommand<T, E> {}

impl<T: 'static, E: 'static> PartialEq for AsyncCommand<T, E> {
    fn eq(&self, other: &Self) -> bool {
        self.ctrl == other.ctrl
    }
}

impl<T: 'static, E: 'static> Eq for AsyncCommand<T, E> {}

impl<T: fmt::Debug + 'static, E: fmt::Debug + 'static> fmt::Debug for AsyncCommand<T, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AsyncCommand")
            .field("policy", &self.policy())
            .field("status", &self.status.debug_value())
            .field("is_pending", &self.is_pending.debug_value())
            .finish()
    }
}

impl<T: 'static, E: 'static> Default for AsyncCommand<T, E> {
    fn default() -> Self {
        Self::drop_while_pending()
    }
}

impl<T: 'static, E: 'static> AsyncCommand<T, E> {
    /// Creates an [`AsyncCommand`] with [`CommandPolicy::DropWhilePending`].
    pub fn drop_while_pending() -> Self {
        Self::with_policy(CommandPolicy::DropWhilePending)
    }

    /// Creates an [`AsyncCommand`] with [`CommandPolicy::CancelPrevious`].
    pub fn cancel_previous() -> Self {
        Self::with_policy(CommandPolicy::CancelPrevious)
    }

    /// Creates an [`AsyncCommand`] using the explicit concurrency `policy` in the active `Scope`.
    pub fn with_policy(policy: CommandPolicy) -> Self {
        let slot = AsyncControlSlot::new_in_current_scope();
        let owner_scope = slot.owner_scope();
        let pending_sig = Signal::new(false);
        let error_sig = Signal::new(None);
        let last_val_sig = Signal::new(None);
        let status_sig = Signal::new(AsyncStatus::Idle);
        let ctrl_rc = Rc::new(CommandCtrl {
            policy,
            slot: slot.clone(),
            pending_on_done: RefCell::new(None),
            #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
            local_active: Rc::new(RefCell::new(None)),
            #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
            poller_registered: Rc::new(Cell::new(false)),
        });
        let ctrl_weak = Rc::downgrade(&ctrl_rc);
        let ctrl_sig = Signal::new(ctrl_rc);
        // Single reusable scope-cleanup slot (`active_flag = None` prevents pruning across runs).
        crate::runtime::register_scope_cleanup(owner_scope, None, move || {
            slot.mark_disposed().cancel();
            if let Some(rc) = ctrl_weak.upgrade() {
                rc.clear_local_state();
            }
        });
        Self {
            is_pending: pending_sig.read_only(),
            error: error_sig.read_only(),
            last_value: last_val_sig.read_only(),
            status: status_sig.read_only(),
            ctrl: ctrl_sig,
            _marker: PhantomData,
        }
    }

    /// Returns the configured [`CommandPolicy`].
    pub fn policy(self) -> CommandPolicy {
        self.ctrl
            .try_with_untracked(|c| c.policy)
            .unwrap_or_default()
    }

    /// Returns `true` if this command's owning `Scope` is still alive and undisposed.
    pub fn is_alive(self) -> bool {
        self.ctrl.is_alive()
            && self
                .ctrl
                .try_with_untracked(|c| !c.slot.is_disposed())
                .unwrap_or(false)
    }

    fn signal_ids(self) -> CommandSignalIds {
        CommandSignalIds {
            is_pending: self.is_pending.id(),
            error: self.error.id(),
            last_value: self.last_value.id(),
            status: self.status.id(),
        }
    }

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
        let Some((generation, cancel_prev)) = acquire_command_slot(&ctrl) else {
            return false;
        };
        ctrl.set_on_done(generation, on_done);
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

        if !ctrl.slot.is_live_generation(generation) || !is_scope_alive(owner_scope) {
            return true;
        }
        self.dispatch_future(&ctrl, generation, ids, fut, commit_fn);
        true
    }

    #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
    fn dispatch_future(
        self,
        ctrl: &Rc<CommandCtrl<T, E>>,
        generation: u64,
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
            generation,
            fut,
            move |res| commit_fn(ctrl_id, &slot_done, generation, ids, res),
            move || commit_command_abort::<T, E>(ctrl_id, &slot_abort, generation, ids),
        );
    }

    #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
    fn dispatch_future(
        self,
        ctrl: &Rc<CommandCtrl<T, E>>,
        generation: u64,
        ids: CommandSignalIds,
        fut: LocalFut<Result<T, E>>,
        commit_fn: fn(SignalId, &AsyncControlSlot, u64, CommandSignalIds, Result<T, E>),
    ) {
        let ctrl_id = self.ctrl.id();
        let slot_done = ctrl.slot.clone();
        let slot_abort = ctrl.slot.clone();
        spawn_cancellable_local_with_abort(
            ctrl.slot.clone(),
            generation,
            fut,
            (&ctrl.local_active, &ctrl.poller_registered),
            move |res| commit_fn(ctrl_id, &slot_done, generation, ids, res),
            move || commit_command_abort::<T, E>(ctrl_id, &slot_abort, generation, ids),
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
            .map(|generation| (generation, CancelPayload::empty())),
        CommandPolicy::CancelPrevious => ctrl.slot.begin_generation(),
    }
}

fn validate_and_take_callback<T: 'static, E: 'static>(
    ctrl_id: SignalId,
    slot: &AsyncControlSlot,
    generation: u64,
) -> Option<(crate::ScopeId, Option<DoneCallback<T, E>>)> {
    let owner_scope = slot.finish_if_live(generation)?;
    let ctrl_sig = Signal::<Rc<CommandCtrl<T, E>>>::from_id(ctrl_id);
    let ctrl = ctrl_sig.try_with_untracked(Rc::clone)?;
    Some((owner_scope, ctrl.take_on_done_for_gen(generation)))
}

fn commit_command_with_clone<T: Clone + 'static, E: Clone + 'static>(
    ctrl_id: SignalId,
    slot: &AsyncControlSlot,
    generation: u64,
    ids: CommandSignalIds,
    res: Result<T, E>,
) {
    let Some((owner_scope, cb_opt)) = validate_and_take_callback::<T, E>(ctrl_id, slot, generation)
    else {
        return;
    };
    let cb_res = cb_opt.as_ref().map(|_| res.clone());
    commit_signals_and_run_callback(owner_scope, ids, res, cb_opt, cb_res);
}

fn commit_command_without_clone<T: 'static, E: 'static>(
    ctrl_id: SignalId,
    slot: &AsyncControlSlot,
    generation: u64,
    ids: CommandSignalIds,
    res: Result<T, E>,
) {
    let Some((owner_scope, _cb_opt)) =
        validate_and_take_callback::<T, E>(ctrl_id, slot, generation)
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
    generation: u64,
    ids: CommandSignalIds,
) {
    let Some(owner_scope) = slot.finish_if_live(generation) else {
        return;
    };
    let ctrl_sig = Signal::<Rc<CommandCtrl<T, E>>>::from_id(ctrl_id);
    if let Some(ctrl) = ctrl_sig.try_with_untracked(Rc::clone) {
        drop(ctrl.take_on_done_for_gen(generation));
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
