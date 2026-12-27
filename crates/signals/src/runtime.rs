//! Pure facade for the thread-local reactive arena, generational IDs, and ownership `Scope`.

mod api;
pub(crate) mod propagation;
pub(crate) mod scope;
pub(crate) mod session_hub;
pub(crate) mod state;

pub(crate) use self::api::register_scope_cleanup;
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
pub(crate) use self::api::scope_paused_flag;
pub use self::api::{
    debug_stats, is_scope_paused, reset_reactive_runtime, total_subscriber_executions,
};
pub(crate) use self::propagation::{
    ensure_signal_up_to_date, flush_pending_subscribers, BatchDepthGuard,
};
pub use self::scope::{batch, current_scope_id, is_scope_alive, untracked, Scope};
pub(crate) use self::session_hub::{drain_deferred_drops, RUNTIME};
pub(crate) use self::state::ReactiveRuntime;
pub use crate::arena::{
    CallbackId, ComputedId, EffectId, RuntimeId, RuntimeStats, ScopeId, SignalId, SubscriberId,
};

#[cfg(test)]
mod tests {
    use super::register_scope_cleanup;
    use crate::{Scope, Signal};

    #[test]
    fn register_scope_cleanup_on_disposed_scope_runs_outside_runtime_borrow() {
        let scope = Scope::new();
        let disposed_id = scope.id();
        scope.dispose();
        let created = std::rc::Rc::new(std::cell::Cell::new(None));
        let created_c = std::rc::Rc::clone(&created);
        register_scope_cleanup(disposed_id, None, move || {
            let sig = Signal::new(42_i32);
            created_c.set(Some(sig.get()));
        });
        assert_eq!(created.get(), Some(42));
    }
}
