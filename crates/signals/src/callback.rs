//! Scope-owned `Copy` callback handle (`Callback<T>`) backed by the thread-local reactive arena.

use crate::arena_types::{empty_any_rc, CallbackId, CallbackSlot};
use crate::runtime::{ScopeId, RUNTIME};
use crate::session_hub::{active_session, session_for_generation};
use std::any::Any;
use std::fmt;
use std::marker::PhantomData;
use std::rc::Rc;

/// A lightweight `Copy` callback handle (`Callback<T>`) owned by the active `Scope`.
///
/// Replaces heavyweight `Rc`-cloned commands and input handlers with a unified `Copy` handle
/// that cleans up its closure automatically when its owning `Scope` is disposed.
///
/// ```compile_fail
/// use krui_signals::Callback;
/// fn assert_send<T: Send>() {}
/// assert_send::<Callback<()>>();
/// ```
///
/// ```compile_fail
/// use krui_signals::Callback;
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<Callback<()>>();
/// ```
pub struct Callback<T: 'static = ()> {
    id: CallbackId,
    _marker: PhantomData<*const fn(T)>,
}

impl<T: 'static> Clone for Callback<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: 'static> Copy for Callback<T> {}

impl<T: 'static> PartialEq for Callback<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T: 'static> Eq for Callback<T> {}

impl<T: 'static> fmt::Debug for Callback<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Callback")
            .field("id", &self.id)
            .field("alive", &self.is_alive())
            .finish()
    }
}

impl<T: 'static> Default for Callback<T> {
    fn default() -> Self {
        Self::noop()
    }
}

impl<T: 'static> Callback<T> {
    /// Returns a no-op `Callback<T>` that does nothing when emitted.
    pub const fn noop() -> Self {
        Self {
            id: CallbackId::NOOP,
            _marker: PhantomData,
        }
    }

    /// Allocates a new `Callback<T>` inside the currently active `Scope`.
    pub fn new(handler: impl Fn(T) + 'static) -> Self {
        let wrapped: Rc<dyn Fn(T)> = Rc::new(handler);
        let boxed: Rc<dyn Any> = Rc::new(wrapped);
        let id = RUNTIME.with(|rt| {
            let mut rt = rt.borrow_mut();
            allocate_callback_slot(&mut rt, boxed)
        });
        Self {
            id,
            _marker: PhantomData,
        }
    }

    /// Returns the underlying generational [`CallbackId`].
    pub const fn id(self) -> CallbackId {
        self.id
    }

    /// Returns `true` if this callback slot is alive (not disposed or a no-op handle).
    pub fn is_alive(self) -> bool {
        if self.id == CallbackId::NOOP {
            return false;
        }
        let Some(sess) = session_for_generation(self.id.generation) else {
            return false;
        };
        sess.inner
            .runtime
            .try_borrow()
            .is_ok_and(|rt| rt.is_callback_alive(self.id))
    }

    /// Invokes the callback inside its owning session's glitch-free reactive `batch`.
    ///
    /// Silently ignores disposed or no-op handles without panicking.
    pub fn emit(self, value: T) {
        if self.id == CallbackId::NOOP {
            return;
        }
        let sess = session_for_generation(self.id.generation).unwrap_or_else(active_session);
        sess.enter(|| {
            let cb_rc: Option<Rc<dyn Fn(T)>> = RUNTIME.with(|rt| {
                let rt_ref = rt.borrow();
                if !rt_ref.is_callback_alive(self.id) {
                    return None;
                }
                rt_ref.callbacks[self.id.index as usize]
                    .invoker
                    .downcast_ref::<Rc<dyn Fn(T)>>()
                    .cloned()
            });
            if let Some(cb) = cb_rc {
                crate::batch(|| cb(value));
            }
        });
    }
}

impl Callback<()> {
    /// Creates a no-argument action `Callback<()>` (`onclick` / button action).
    pub fn from_action(handler: impl Fn() + 'static) -> Self {
        Self::new(move |()| handler())
    }

    /// Convenience alias for `self.emit(())`.
    pub fn call(self) {
        self.emit(());
    }
}

fn allocate_callback_slot(
    rt: &mut crate::runtime::ReactiveRuntime,
    invoker: Rc<dyn Any>,
) -> CallbackId {
    let id = if let Some(idx) = rt.free_callbacks.pop() {
        let slot = &mut rt.callbacks[idx as usize];
        slot.alive = true;
        slot.invoker = invoker;
        CallbackId {
            index: idx,
            generation: slot.generation,
        }
    } else {
        let idx = rt.callbacks.len() as u32;
        let gen = rt.generation_base;
        rt.callbacks.push(CallbackSlot {
            generation: gen,
            alive: true,
            invoker,
        });
        CallbackId {
            index: idx,
            generation: gen,
        }
    };
    let scope_id = rt.active_scope_id();
    if scope_id != ScopeId::ROOT {
        if let Some(scope_slot) = rt.scopes.get_mut(scope_id.index as usize) {
            if scope_slot.alive && scope_slot.generation == scope_id.generation {
                scope_slot.owned_callbacks.push(id);
            }
        }
    }
    id
}

pub(crate) fn dispose_callback_slot(slot: &mut CallbackSlot) -> (u32, bool) {
    slot.alive = false;
    slot.invoker = empty_any_rc();
    let (next_gen, saturated) = crate::session_hub::bump_preserving_tag(slot.generation);
    slot.generation = next_gen;
    (next_gen, saturated)
}
