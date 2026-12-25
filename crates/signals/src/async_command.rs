//! Mutation command primitive (`AsyncCommand<T, E>`) with concurrency policies
//! (`DropWhilePending`, `CancelPrevious`) and UI-local `!Send` completion callbacks.

use crate::async_backbone::{AsyncControlSlot, AsyncStatus};
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use crate::async_local::LocalActiveSlot;
use crate::{ReadSignal, Signal, SignalId};
use std::cell::RefCell;
use std::fmt;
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

    fn set_on_done(&self, gen: u64, on_done: Option<DoneCallback<T, E>>) {
        if let Ok(mut slot) = self.pending_on_done.try_borrow_mut() {
            *slot = on_done.map(|cb| (gen, cb));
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
}

mod exec;
