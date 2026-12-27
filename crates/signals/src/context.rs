//! Scope-hierarchy dependency context and Setup-Once ergonomic hook helpers for Track 2 components.

use crate::frame_clock::register_session_frame_callback;
use crate::runtime::session_hub::RUNTIME;
use crate::runtime::ScopeId;
use crate::{Computed, Effect, Resource, Scope, Signal};
use std::any::{Any, TypeId};
use std::future::Future;
use std::rc::Rc;

/// Creates a declarative asynchronous [`Resource<T>`] owned by the currently active `Scope`.
pub fn resource<S, T, Fut>(
    source: impl Fn() -> S + 'static,
    fetcher: impl Fn(S) -> Fut + 'static,
) -> Resource<T>
where
    S: PartialEq + Clone + 'static,
    T: 'static,
    Fut: Future<Output = T> + 'static,
{
    Resource::new(source, fetcher)
}

/// Provides a shared state or service value `T` across pages under the active `Scope`.
pub fn provide_shared<T: Clone + 'static>(service: T) {
    provide_service(service);
}

/// Looks up the nearest ancestor shared state `T` provided via [`provide_shared`] or [`provide_service`].
pub fn try_use_shared<T: Clone + 'static>() -> Option<T> {
    try_use_service::<T>()
}

/// Retrieves the nearest ancestor shared state `T` provided via [`provide_shared`].
pub fn use_shared<T: Clone + 'static>() -> Option<T> {
    try_use_service::<T>()
}

/// Creates a fine-grained [`Signal<T>`] owned by the currently active `Scope`.
pub fn signal<T: 'static>(initial: T) -> Signal<T> {
    Signal::new(initial)
}

/// Creates a glitch-free derived [`Computed<T>`] owned by the currently active `Scope`.
pub fn computed<T: Clone + 'static>(f: impl Fn() -> T + 'static) -> Computed<T> {
    Computed::new(f)
}

/// Creates an immediately-running [`Effect`] owned by the currently active `Scope`.
pub fn effect(f: impl Fn() + 'static) -> Effect {
    Effect::new(f)
}

/// Registers a per-frame callback (`dt_seconds: f32`) owned by the currently active `Scope`.
///
/// Automatically pruned when its owning `Scope` is disposed and driven whenever [`crate::FrameClock::tick`] advances.
pub fn on_frame(f: impl FnMut(f32) + 'static) {
    register_session_frame_callback(f);
}

/// Registers a clonable service instance `T` on the currently active `Scope`.
///
/// Descendant scopes can retrieve this service via [`use_service`]. Re-providing the same type `T`
/// within the same scope overwrites the previous instance in that scope cleanly.
pub fn provide_service<T: Clone + 'static>(service: T) {
    let tid = TypeId::of::<T>();
    let boxed: Rc<dyn Any> = Rc::new(service);
    let prev = RUNTIME.with(|rt| {
        let mut rt = rt.borrow_mut();
        let scope_id = rt.active_scope_id_mut();
        let slot = rt.scopes.get_mut(scope_id.index as usize)?;
        if !slot.alive || slot.generation != scope_id.generation {
            return None;
        }
        if let Some((_, existing)) = slot.contexts.iter_mut().find(|(id, _)| *id == tid) {
            Some(std::mem::replace(existing, boxed))
        } else {
            slot.contexts.push((tid, boxed));
            None
        }
    });
    drop(prev);
}

/// Looks up the nearest ancestor service of type `T` starting from the active `Scope` up to `Scope::root()`.
pub fn try_use_service<T: Clone + 'static>() -> Option<T> {
    let tid = TypeId::of::<T>();
    RUNTIME.with(|rt| {
        let rt = rt.borrow();
        let mut cur = Some(rt.read_active_scope_id());
        while let Some(scope_id) = cur {
            let Some(slot) = rt
                .scopes
                .get(scope_id.index as usize)
                .filter(|s| s.alive && s.generation == scope_id.generation)
            else {
                cur = (scope_id != ScopeId::ROOT).then_some(ScopeId::ROOT);
                continue;
            };
            if let Some(typed) = find_context_in_slot::<T>(slot, tid) {
                return Some(typed);
            }
            cur = (scope_id != ScopeId::ROOT).then(|| slot.parent.unwrap_or(ScopeId::ROOT));
        }
        None
    })
}

fn find_context_in_slot<T: Clone + 'static>(
    slot: &crate::arena::ScopeSlot,
    tid: TypeId,
) -> Option<T> {
    let (_, any_val) = slot.contexts.iter().rev().find(|(id, _)| *id == tid)?;
    any_val.downcast_ref::<T>().cloned()
}

/// Retrieves the nearest ancestor service `T` provided via [`provide_service`].
pub fn use_service<T: Clone + 'static>() -> Option<T> {
    try_use_service::<T>()
}

/// Retrieves the nearest ancestor service `T`, falling back to `T::default()` if none is provided.
pub fn use_service_or_default<T: Clone + Default + 'static>() -> T {
    try_use_service::<T>().unwrap_or_default()
}

/// Runs `f` inside a fresh child `Scope` where `service` is provided via [`provide_service`].
pub fn with_service<T: Clone + 'static, R>(service: T, f: impl FnOnce() -> R) -> R {
    let scope = Scope::new();
    scope.run(|| {
        provide_service(service);
        f()
    })
}

impl Scope {
    /// Provides a shared service value `T` inside this `Scope`.
    pub fn provide_shared<T: Clone + 'static>(self, value: T) {
        self.run(|| provide_shared(value));
    }

    /// Looks up a shared service value `T` from this `Scope` or its ancestors.
    pub fn use_shared<T: Clone + 'static>(self) -> Option<T> {
        self.run(use_shared::<T>)
    }
}
