//! Thread-local reactive arena, generational IDs, and ownership `Scope`.

mod api;
mod guards;
pub(crate) mod propagation;
pub(crate) mod scope;
pub(crate) mod session_hub;

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
pub(crate) use self::api::scope_paused_flag;
pub use self::api::{
    debug_stats, is_scope_paused, reset_reactive_runtime, total_subscriber_executions,
};
pub(crate) use self::api::{
    drain_deferred_drops, drain_deferred_drops_only, register_scope_cleanup, set_scope_paused,
};
pub(crate) use self::guards::{
    BatchDepthGuard, ScopeStackGuard, TrackingFrameGuard, UntrackedGuard,
};
pub(crate) use self::propagation::{ensure_signal_up_to_date, flush_pending_subscribers};
pub use self::scope::{batch, current_scope_id, is_scope_alive, untracked, Scope};
pub(crate) use self::session_hub::RUNTIME;
pub(crate) use crate::arena::ComputedState;
use crate::arena::{
    bump_preserving_tag, CallbackSlot, ScopeSlot, ScopeStackEntry, SignalSlot, SubscriberSlot,
    TrackingFrame, LOCAL_GEN_MASK,
};
pub use crate::arena::{
    CallbackId, ComputedId, EffectId, RuntimeId, RuntimeStats, ScopeId, SignalId, SubscriberId,
};
use std::any::Any;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

pub(crate) struct ResetCleanups {
    pub(crate) scope: Vec<Rc<dyn Fn()>>,
    pub(crate) deferred: Vec<Rc<dyn Fn()>>,
}

const MAX_SCOPE_PAUSE_WALK_DEPTH: usize = 1024;
const CLEANUP_PRUNE_THRESHOLD: usize = 32;

pub(crate) struct ReactiveRuntime {
    pub(crate) runtime_id: RuntimeId,
    pub(crate) runtime_tag_bits: u32,
    pub(crate) generation_base: u32,
    pub(crate) max_local_gen: u32,
    pub(crate) signals: Vec<SignalSlot>,
    pub(crate) free_signals: Vec<u32>,
    pub(crate) initial_values: HashMap<u32, Rc<dyn Any>>,
    pub(crate) subscribers: Vec<SubscriberSlot>,
    pub(crate) free_subscribers: Vec<u32>,
    pub(crate) callbacks: Vec<CallbackSlot>,
    pub(crate) free_callbacks: Vec<u32>,
    pub(crate) scopes: Vec<ScopeSlot>,
    pub(crate) free_scopes: Vec<u32>,
    pub(crate) scope_stack: Vec<ScopeStackEntry>,
    pub(crate) tracking_stack: Vec<TrackingFrame>,
    pub(crate) untracked_in_tracking_depth: usize,
    pub(crate) next_run_id: u64,
    pub(crate) batch_depth: usize,
    pub(crate) pending_subscribers: BTreeSet<(u32, SubscriberId)>,
    pub(crate) effect_executions: u64,
    pub(crate) deferred_drops: Vec<Rc<dyn Fn()>>,
    pub(crate) deferred_value_drops: Vec<Rc<dyn Any>>,
    pub(crate) deferred_cleanups: Vec<Rc<dyn Fn()>>,
    pub(crate) updating_signals: Vec<SignalId>,
}

impl Drop for ReactiveRuntime {
    fn drop(&mut self) {
        for slot in &mut self.scopes {
            for (_, cb) in std::mem::take(&mut slot.cleanups) {
                cb();
            }
        }
        for cb in std::mem::take(&mut self.deferred_cleanups) {
            cb();
        }
    }
}

impl ReactiveRuntime {
    pub(crate) fn new_with_tag(
        runtime_id: RuntimeId,
        runtime_tag_bits: u32,
        generation_base: u32,
    ) -> Self {
        let (effective_base, initial_local) = if runtime_tag_bits != 0 {
            let local = (generation_base & LOCAL_GEN_MASK).max(1);
            (runtime_tag_bits | local, local)
        } else {
            let local = generation_base & LOCAL_GEN_MASK;
            (local, local)
        };
        let root_scope = ScopeSlot::new(0, None);
        Self {
            runtime_id,
            runtime_tag_bits,
            generation_base: effective_base,
            max_local_gen: initial_local,
            signals: Vec::with_capacity(256),
            free_signals: Vec::new(),
            initial_values: HashMap::new(),
            subscribers: Vec::with_capacity(256),
            free_subscribers: Vec::new(),
            callbacks: Vec::with_capacity(64),
            free_callbacks: Vec::new(),
            scopes: vec![root_scope],
            free_scopes: Vec::new(),
            scope_stack: vec![ScopeStackEntry::Real(ScopeId::ROOT)],
            tracking_stack: Vec::with_capacity(16),
            untracked_in_tracking_depth: 0,
            next_run_id: 1,
            batch_depth: 0,
            pending_subscribers: BTreeSet::new(),
            effect_executions: 0,
            deferred_drops: Vec::new(),
            deferred_value_drops: Vec::new(),
            deferred_cleanups: Vec::new(),
            updating_signals: Vec::new(),
        }
    }

    fn record_bumped_gen(&mut self, next_gen: u32) {
        let local = next_gen & LOCAL_GEN_MASK;
        if local > self.max_local_gen {
            self.max_local_gen = local;
        }
    }

    pub(crate) const fn alloc_fresh_gen(&self) -> u32 {
        self.generation_base
    }

    pub(crate) fn next_slot_gen(&mut self, prev_gen: u32) -> (u32, bool) {
        if self.runtime_tag_bits != 0 {
            bump_preserving_tag(prev_gen)
        } else {
            match session_hub::allocate_fallback_gen_for_runtime(self.runtime_id) {
                Some(gen) => (gen, false),
                None => (0, true),
            }
        }
    }

    pub(crate) fn reset_in_place(&mut self) -> (Self, ResetCleanups) {
        let mut scope = Vec::new();
        for slot in &mut self.scopes {
            for (_, cb) in std::mem::take(&mut slot.cleanups) {
                scope.push(cb);
            }
        }
        let deferred = std::mem::take(&mut self.deferred_cleanups);
        let (tag_bits, next_gen) = if self.runtime_tag_bits != 0 {
            if self.max_local_gen < LOCAL_GEN_MASK {
                let next_local = self.max_local_gen.saturating_add(1);
                (self.runtime_tag_bits, self.runtime_tag_bits | next_local)
            } else {
                (
                    0,
                    session_hub::allocate_fallback_gen_for_runtime(self.runtime_id).unwrap_or(0),
                )
            }
        } else {
            (
                0,
                session_hub::allocate_fallback_gen_for_runtime(self.runtime_id).unwrap_or(0),
            )
        };
        let old = std::mem::replace(
            self,
            Self::new_with_tag(self.runtime_id, tag_bits, next_gen),
        );
        (old, ResetCleanups { scope, deferred })
    }

    pub(crate) fn read_active_scope_id(&self) -> ScopeId {
        for &entry in self.scope_stack.iter().rev() {
            match entry {
                ScopeStackEntry::Real(id) if self.is_scope_alive(id) => return id,
                ScopeStackEntry::LazyEffectRun {
                    sub_id,
                    owner_scope,
                } if self.is_subscriber_alive(sub_id) => {
                    return if self.is_scope_alive(owner_scope) {
                        owner_scope
                    } else {
                        ScopeId::ROOT
                    };
                }
                _ => {}
            }
        }
        ScopeId::ROOT
    }

    pub(crate) fn active_scope_id_mut(&mut self) -> ScopeId {
        for idx in (0..self.scope_stack.len()).rev() {
            match self.scope_stack[idx] {
                ScopeStackEntry::Real(id) if self.is_scope_alive(id) => return id,
                ScopeStackEntry::LazyEffectRun {
                    sub_id,
                    owner_scope,
                } if self.is_subscriber_alive(sub_id) => {
                    let child = self.allocate_child_scope(Some(owner_scope));
                    self.subscribers[sub_id.index as usize].run_scope = Some(child);
                    self.scope_stack[idx] = ScopeStackEntry::Real(child);
                    return child;
                }
                _ => {}
            }
        }
        ScopeId::ROOT
    }

    pub(crate) const fn can_flush_immediately(&self) -> bool {
        self.batch_depth == 0
            && self.tracking_stack.is_empty()
            && self.untracked_in_tracking_depth == 0
    }

    pub(crate) fn is_scope_alive(&self, id: ScopeId) -> bool {
        (id == ScopeId::ROOT)
            || (id.generation != 0
                && self
                    .scopes
                    .get(id.index as usize)
                    .is_some_and(|s| s.alive && s.generation == id.generation))
    }

    pub(crate) fn is_scope_paused(&self, id: ScopeId) -> bool {
        if id == ScopeId::ROOT {
            return false;
        }
        let mut cur = Some(id);
        for _ in 0..MAX_SCOPE_PAUSE_WALK_DEPTH {
            let Some(sid) = cur else {
                return false;
            };
            if sid == ScopeId::ROOT {
                return false;
            }
            let Some(slot) = self
                .scopes
                .get(sid.index as usize)
                .filter(|s| s.alive && s.generation == sid.generation)
            else {
                return false;
            };
            if slot.paused {
                return true;
            }
            cur = slot.parent;
        }
        false
    }

    pub(crate) fn is_signal_alive(&self, id: SignalId) -> bool {
        id.generation != 0
            && self
                .signals
                .get(id.index as usize)
                .is_some_and(|s| s.flags.is_alive() && s.generation == id.generation)
    }

    pub(crate) fn is_subscriber_alive(&self, id: SubscriberId) -> bool {
        id.generation != 0
            && self
                .subscribers
                .get(id.index as usize)
                .is_some_and(|s| s.alive && s.generation == id.generation)
    }

    pub(crate) fn is_callback_alive(&self, id: CallbackId) -> bool {
        id != CallbackId::NOOP
            && id.generation != 0
            && self
                .callbacks
                .get(id.index as usize)
                .is_some_and(|c| c.alive && c.generation == id.generation)
    }
}

mod dispose;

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
