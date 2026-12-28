//! Ownership `Scope` handle, `untracked`, and `batch` combinators for `krui-signals`.

use super::api::{is_scope_paused, register_scope_cleanup, set_scope_paused};
use super::propagation::{BatchDepthGuard, ScopeStackGuard, UntrackedGuard};
use super::session_hub::{
    RUNTIME, ReactiveSession, active_session, drain_deferred_drops_only,
    flush_deferred_scope_disposals, flush_session_disposals, is_scope_alive_raw,
};
use crate::arena::{ScopeId, ScopeStackEntry, ScopedAsyncPoller};
use std::cell::RefCell;
use std::marker::PhantomData;

/// Returns the currently active `ScopeId`.
pub fn current_scope_id() -> ScopeId {
    RUNTIME.with(|rt| rt.borrow_mut().active_scope_id_mut())
}

/// Returns `true` if `scope_id` has not been disposed.
pub fn is_scope_alive(scope_id: ScopeId) -> bool {
    is_scope_alive_raw(scope_id)
}

/// Ownership scope for reactive `Signal`s, `Computed`s, `Effect`s, and `FrameClock` drivers.
///
/// Strictly `!Send` and `!Sync` so scopes remain confined to their owning UI thread.
///
/// ```compile_fail
/// use krui_signals::Scope;
/// fn assert_send<T: Send>() {}
/// assert_send::<Scope>();
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope {
    id: ScopeId,
    _marker: PhantomData<*const ()>,
}

impl Default for Scope {
    fn default() -> Self {
        Self::new()
    }
}

impl Scope {
    pub(crate) const fn from_id(id: ScopeId) -> Self {
        Self {
            id,
            _marker: PhantomData,
        }
    }

    /// Allocates a new reactive `Scope` (registering as a child of the currently active scope, if any).
    pub fn new() -> Self {
        let id = RUNTIME.with(|rt| {
            let mut rt = rt.borrow_mut();
            let parent = match rt.scope_stack.last().copied() {
                Some(ScopeStackEntry::Real(id)) => Some(id),
                Some(ScopeStackEntry::LazyEffectRun { .. }) => Some(rt.active_scope_id_mut()),
                None => None,
            };
            rt.allocate_child_scope(parent)
        });
        Self::from_id(id)
    }

    /// Allocates a new `Scope` and immediately runs `f` inside it.
    pub fn with(f: impl FnOnce()) -> Self {
        let scope = Self::new();
        scope.run(f);
        scope
    }

    /// Returns the currently active `Scope`.
    pub fn current() -> Self {
        Self::from_id(current_scope_id())
    }

    /// Returns the permanent root `Scope`.
    pub const fn root() -> Self {
        Self::from_id(ScopeId::ROOT)
    }

    /// Returns the underlying `ScopeId`.
    pub const fn id(self) -> ScopeId {
        self.id
    }

    /// Executes `f` with this `Scope` pushed as the active ownership scope.
    pub fn run<R>(self, f: impl FnOnce() -> R) -> R {
        RUNTIME.with(|rt| {
            rt.borrow_mut()
                .scope_stack
                .push(ScopeStackEntry::Real(self.id));
        });
        let _guard = ScopeStackGuard;
        f()
    }

    /// Pauses or resumes per-frame `on_frame` callbacks owned by this `Scope` and its descendants.
    pub fn set_paused(self, paused: bool) {
        set_scope_paused(self.id, paused);
    }

    /// Returns `true` if this `Scope` or any ancestor `Scope` is currently paused.
    pub fn is_paused(self) -> bool {
        is_scope_paused(self.id)
    }

    /// Registers a one-shot cleanup callback executed automatically when this `Scope` disposes.
    pub fn on_cleanup(self, cb: impl FnOnce() + 'static) {
        let cell = RefCell::new(Some(Box::new(cb) as Box<dyn FnOnce()>));
        register_scope_cleanup(self.id, None, move || {
            if let Some(f) = cell.borrow_mut().take() {
                f();
            }
        });
    }

    /// Disposes all child scopes, `Effect`s, `Signal`s/`Computed`s, and `FrameClock` drivers
    /// owned by this `Scope`, returning their arena slots to the free lists.
    pub fn dispose(self) {
        if self.id == ScopeId::ROOT {
            return;
        }
        let Some(sess) = super::session_hub::session_for_generation(self.id.generation) else {
            return;
        };
        sess.enter(|| {
            let mut disposed_now = false;
            match sess.inner.runtime.try_borrow_mut() {
                Ok(mut rt_mut) => {
                    rt_mut.dispose_scope_recursive(self.id);
                    disposed_now = true;
                }
                _ => {
                    sess.inner.pending_disposals.borrow_mut().push(self.id);
                }
            }
            if disposed_now {
                drain_deferred_drops_only();
                flush_session_disposals(&sess);
            }
        });
    }
}

/// Executes `f` without subscribing any enclosing `Effect` or `Computed` to signals read directly in `f`
/// (while allowing newly created child `Effect`s/`Computed`s inside `f` to track their own dependencies).
pub fn untracked<R>(f: impl FnOnce() -> R) -> R {
    let (saved, had_outer_tracking) = RUNTIME.with(|rt| {
        let mut rt = rt.borrow_mut();
        let saved = std::mem::take(&mut rt.tracking_stack);
        let had_outer = !saved.is_empty();
        if had_outer {
            rt.untracked_in_tracking_depth += 1;
        }
        (saved, had_outer)
    });
    let _guard = UntrackedGuard {
        saved: Some(saved),
        had_outer_tracking,
    };
    f()
}

/// Coalesces all signal writes inside `f` so downstream `Computed` values and `Effect`s
/// execute only once after `f` finishes, preventing intermediate glitches.
pub fn batch<R>(f: impl FnOnce() -> R) -> R {
    struct FlushPendingDisposalsOnDrop;
    impl Drop for FlushPendingDisposalsOnDrop {
        fn drop(&mut self) {
            super::session_hub::flush_deferred_scope_disposals();
        }
    }
    let _flush_disposals = FlushPendingDisposalsOnDrop;
    RUNTIME.with(|rt| rt.borrow_mut().batch_depth += 1);
    let _guard = BatchDepthGuard {
        flush_on_zero: true,
    };
    f()
}

impl ReactiveSession {
    /// Drains pending UI tasks and polls all registered async pollers belonging to this session.
    pub fn poll_async_tasks(&self) -> bool {
        self.enter(poll_active_session_tasks)
    }

    pub(crate) fn drain_ui_tasks(&self) -> bool {
        let limit = self.inner.waker_state.task_len();
        if limit == 0 {
            return false;
        }
        let mut ran = false;
        batch(|| {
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

pub(crate) fn poll_active_session_tasks() -> bool {
    let sess = active_session();
    let mut any_active = sess.drain_ui_tasks();
    let taken = {
        let mut list = std::mem::take(&mut *sess.inner.async_pollers.borrow_mut());
        list.retain(|entry| is_scope_alive(entry.scope_id));
        list
    };

    let start_epoch = sess.inner.reset_epoch.get();
    struct PollerRestoreGuard<'a> {
        sess: &'a ReactiveSession,
        start_epoch: u64,
        remaining: std::vec::IntoIter<ScopedAsyncPoller>,
        survivors: Vec<ScopedAsyncPoller>,
    }
    impl Drop for PollerRestoreGuard<'_> {
        fn drop(&mut self) {
            if self.sess.inner.reset_epoch.get() != self.start_epoch {
                return;
            }
            if let Ok(mut list) = self.sess.inner.async_pollers.try_borrow_mut() {
                let newly_registered = std::mem::take(&mut *list);
                self.survivors.extend(
                    self.remaining
                        .by_ref()
                        .filter(|entry| is_scope_alive(entry.scope_id)),
                );
                self.survivors.extend(
                    newly_registered
                        .into_iter()
                        .filter(|entry| is_scope_alive(entry.scope_id)),
                );
                *list = std::mem::take(&mut self.survivors);
            }
        }
    }

    let cap = taken.len();
    let mut guard = PollerRestoreGuard {
        sess: &sess,
        start_epoch,
        remaining: taken.into_iter(),
        survivors: Vec::with_capacity(cap),
    };
    loop {
        if sess.inner.reset_epoch.get() != start_epoch {
            break;
        }
        let Some(entry) = guard.remaining.next() else {
            break;
        };
        if !is_scope_alive(entry.scope_id) {
            continue;
        }
        let (keep, active) = Scope::from_id(entry.scope_id).run(&entry.poll);
        if sess.inner.reset_epoch.get() != start_epoch {
            break;
        }
        if active {
            any_active = true;
        }
        if keep && is_scope_alive(entry.scope_id) {
            guard.survivors.push(entry);
        }
    }
    drop(guard);
    flush_deferred_scope_disposals();
    any_active
}
