//! Public [`ReactiveSession`] handle, thread-local activation guard, and disposal flushing.

use super::{
    active_session, poll_active_session_tasks, try_with_active_session, ReactiveSessionInner,
    SessionWakeHandle, SessionWakerState, UiWaker, NEXT_RUNTIME_ID, SESSION_STACK, THREAD_SESSIONS,
};
use crate::arena::{RuntimeId, ScopeId};
use crate::runtime::ReactiveRuntime;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// Isolated reactive arena, async poller list, and UI wakeup channel for a single window or host.
///
/// Multiple windows on the same UI thread run independent `ReactiveSession` instances via [`Self::enter`].
#[derive(Clone)]
pub struct ReactiveSession {
    pub(crate) inner: Rc<ReactiveSessionInner>,
}

impl ReactiveSession {
    /// Returns the currently active thread-local [`ReactiveSession`].
    pub fn current() -> Self {
        active_session()
    }

    /// Creates a brand-new isolated reactive session with its own `RuntimeId`, arena, and `UiWaker`.
    pub fn new() -> Self {
        let id = RuntimeId(NEXT_RUNTIME_ID.fetch_add(1, Ordering::Relaxed));
        let (slot_idx, tag_bits, initial_gen) =
            THREAD_SESSIONS.with(|table| table.borrow_mut().reserve_tag());
        let inner = Rc::new(ReactiveSessionInner {
            id,
            tag_slot_index: slot_idx,
            runtime: RefCell::new(ReactiveRuntime::new_with_tag(id, tag_bits, initial_gen)),
            async_pollers: RefCell::new(Vec::new()),
            frame_callbacks: RefCell::new(Vec::new()),
            pending_disposals: RefCell::new(Vec::new()),
            waker_state: Arc::new(SessionWakerState::new(id)),
        });
        if let Some(idx) = slot_idx {
            THREAD_SESSIONS.with(|table| {
                if let Some(slot) = table.borrow_mut().slots.get_mut(idx) {
                    slot.weak = Rc::downgrade(&inner);
                }
            });
        } else {
            THREAD_SESSIONS.with(|table| {
                table
                    .borrow_mut()
                    .record_fallback_owner(id, initial_gen, Rc::downgrade(&inner));
            });
        }
        Self { inner }
    }

    /// Returns this session's unique [`RuntimeId`].
    pub fn id(&self) -> RuntimeId {
        self.inner.id
    }

    /// Returns a `Send + Sync` wake handle targeting only this session.
    pub fn wake_handle(&self) -> SessionWakeHandle {
        SessionWakeHandle {
            state: self.inner.waker_state.clone(),
        }
    }

    /// Installs or clears the OS `UiWaker` for this session.
    pub fn set_ui_waker(&self, waker: Option<Arc<dyn UiWaker>>) {
        self.inner.waker_state.set_waker(waker);
    }

    pub(crate) fn try_wake(&self) -> bool {
        self.inner.waker_state.try_wake()
    }

    /// Wakes this session's UI loop immediately.
    pub fn wake(&self) {
        self.inner.waker_state.wake();
    }

    /// Activates this session on the current thread for the duration of `f`.
    pub fn enter<R>(&self, f: impl FnOnce() -> R) -> R {
        SESSION_STACK.with(|stack| stack.borrow_mut().push(self.clone()));
        struct ExitGuard;
        impl Drop for ExitGuard {
            fn drop(&mut self) {
                if SESSION_STACK
                    .try_with(|stack| {
                        let _popped = stack.borrow_mut().pop();
                    })
                    .is_err()
                {
                    // [Domain Why]: TLS stack is already torn down during thread exit.
                }
            }
        }
        let _guard = ExitGuard;
        f()
    }

    /// Drains pending UI tasks and polls all registered async pollers belonging to this session.
    pub fn poll_async_tasks(&self) -> bool {
        self.enter(poll_active_session_tasks)
    }

    /// Clears this session's queued UI tasks, pollers, pending disposals, and reactive runtime state.
    pub fn reset(&self) {
        self.inner.pending_disposals.borrow_mut().clear();
        self.inner.async_pollers.borrow_mut().clear();
        self.inner.frame_callbacks.borrow_mut().clear();
        self.inner.waker_state.clear_tasks();
        let cleanups = self.inner.runtime.borrow_mut().reset_in_place();
        for (_, _, cb) in cleanups.scope {
            cb();
        }
        for cb in cleanups.deferred {
            cb();
        }
    }

    pub(crate) fn drain_ui_tasks(&self) -> bool {
        let limit = self.inner.waker_state.task_len();
        if limit == 0 {
            return false;
        }
        let mut ran = false;
        crate::batch(|| {
            for _ in 0..limit {
                let Some(task) = self.inner.waker_state.pop_task() else {
                    break;
                };
                ran = true;
                task();
            }
        });
        ran
    }
}

impl Default for ReactiveSession {
    fn default() -> Self {
        Self::new()
    }
}

/// Returns the [`RuntimeId`] of the currently active reactive session on this thread.
pub fn current_runtime_id() -> RuntimeId {
    active_session().id()
}

/// Returns a thread-safe [`SessionWakeHandle`] for the currently active reactive session.
pub fn current_wake_handle() -> SessionWakeHandle {
    active_session().wake_handle()
}

pub(crate) fn flush_deferred_scope_disposals() {
    let _ = try_with_active_session(flush_session_disposals);
}

pub(crate) fn flush_session_disposals(sess: &ReactiveSession) {
    loop {
        let pending: Vec<ScopeId> = {
            let mut list = sess.inner.pending_disposals.borrow_mut();
            if list.is_empty() {
                break;
            }
            std::mem::take(&mut *list)
        };
        let Ok(mut rt) = sess.inner.runtime.try_borrow_mut() else {
            sess.inner.pending_disposals.borrow_mut().extend(pending);
            break;
        };
        for scope_id in pending {
            rt.dispose_scope_recursive(scope_id);
        }
        drop(rt);
        sess.enter(crate::runtime::drain_deferred_drops_only);
    }
}
