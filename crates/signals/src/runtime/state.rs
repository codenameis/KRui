//! Core [`ReactiveRuntime`] arena state, generational slot helpers, and recursive disposal.

pub(crate) use crate::arena::ComputedState;
use crate::arena::{
    bump_preserving_tag, CallbackId, CallbackSlot, RuntimeId, ScopeId, ScopeSlot, ScopeStackEntry,
    SignalId, SignalSlot, SubscriberId, SubscriberSlot, TrackingFrame, LOCAL_GEN_MASK,
};
use std::any::Any;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

pub(crate) const CLEANUP_PRUNE_THRESHOLD: usize = 32;
const MAX_SCOPE_PAUSE_WALK_DEPTH: usize = 1024;

pub(crate) struct ResetCleanups {
    pub(crate) scope: Vec<Rc<dyn Fn()>>,
    pub(crate) deferred: Vec<Rc<dyn Fn()>>,
}

pub(crate) struct ReactiveRuntime {
    pub(crate) runtime_id: RuntimeId,
    pub(crate) runtime_tag_bits: u32,
    pub(crate) generation_base: u32,
    pub(crate) max_local_gen: u32,
    pub(crate) fallback_gen_alloc: fn(RuntimeId) -> Option<u32>,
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
        fallback_gen_alloc: fn(RuntimeId) -> Option<u32>,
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
            fallback_gen_alloc,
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
            match (self.fallback_gen_alloc)(self.runtime_id) {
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
                (0, (self.fallback_gen_alloc)(self.runtime_id).unwrap_or(0))
            }
        } else {
            (0, (self.fallback_gen_alloc)(self.runtime_id).unwrap_or(0))
        };
        let old = std::mem::replace(
            self,
            Self::new_with_tag(self.runtime_id, tag_bits, next_gen, self.fallback_gen_alloc),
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

    pub(crate) fn clear_subscriber_dependencies(&mut self, sub_id: SubscriberId) {
        let Some(sub_slot) = self.subscribers.get(sub_id.index as usize) else {
            return;
        };
        if sub_slot.generation != sub_id.generation {
            return;
        }
        self.clear_subscriber_dependencies_unchecked(sub_id.index as usize, sub_id);
    }

    pub(crate) fn dispose_subscriber(&mut self, sub_id: SubscriberId) {
        if !self.is_subscriber_alive(sub_id) {
            return;
        }
        let prev_gen = self.subscribers[sub_id.index as usize].generation;
        let (next_gen, saturated) = self.next_slot_gen(prev_gen);
        let (owner_scope, run_scope, old_cb) = {
            let sub_slot = &mut self.subscribers[sub_id.index as usize];
            sub_slot.alive = false;
            sub_slot.state = ComputedState::Clean;
            sub_slot.produced_signal = None;
            let cb = sub_slot.callback.take();
            sub_slot.generation = next_gen;
            (sub_slot.owner_scope, sub_slot.run_scope.take(), cb)
        };
        self.record_bumped_gen(next_gen);
        if let Some(cb) = old_cb {
            self.deferred_drops.push(cb);
        }
        self.clear_subscriber_dependencies_unchecked(sub_id.index as usize, sub_id);
        self.pending_subscribers.retain(|&(_, s)| s != sub_id);
        if !saturated {
            self.free_subscribers.push(sub_id.index);
        }

        if owner_scope != ScopeId::ROOT {
            if let Some(scope_slot) = self
                .scopes
                .get_mut(owner_scope.index as usize)
                .filter(|s| s.alive && s.generation == owner_scope.generation)
            {
                scope_slot.owned_subscribers.retain(|&s| s != sub_id);
            }
        }
        if let Some(rscope) = run_scope {
            self.dispose_scope_recursive(rscope);
        }
    }

    fn clear_subscriber_dependencies_unchecked(&mut self, sub_idx: usize, sub_id: SubscriberId) {
        let Some(sub_slot) = self.subscribers.get_mut(sub_idx) else {
            return;
        };
        let deps = std::mem::take(&mut sub_slot.dependencies);
        for sig_id in deps {
            if let Some(sig_slot) = self.signals.get_mut(sig_id.index as usize) {
                if sig_slot.generation == sig_id.generation {
                    sig_slot.subscribers.retain(|&s| s != sub_id);
                    if sig_slot.last_subscribed_run_id != 0
                        && sig_slot.last_subscribed_sub == sub_id
                    {
                        sig_slot.last_subscribed_run_id = 0;
                    }
                }
            }
        }
    }

    pub(crate) fn allocate_child_scope(&mut self, parent: Option<ScopeId>) -> ScopeId {
        let effective_parent = parent.filter(|&p| p != ScopeId::ROOT && self.is_scope_alive(p));
        let (index, generation) = if let Some(idx) = self.free_scopes.pop() {
            let slot = &mut self.scopes[idx as usize];
            slot.alive = true;
            slot.paused = false;
            slot.paused_flag = None;
            slot.parent = effective_parent;
            slot.owned_signals.clear();
            slot.owned_subscribers.clear();
            slot.owned_callbacks.clear();
            slot.owned_children.clear();
            slot.contexts.clear();
            (idx, slot.generation)
        } else {
            let idx = self.scopes.len() as u32;
            let gen = self.generation_base;
            self.scopes.push(ScopeSlot::new(gen, effective_parent));
            (idx, gen)
        };
        let new_id = ScopeId { index, generation };
        if let Some(pid) = effective_parent {
            if let Some(p) = self.scopes.get_mut(pid.index as usize) {
                p.owned_children.push(new_id);
            }
        }
        new_id
    }

    pub(crate) fn dispose_scope_recursive(&mut self, scope_id: ScopeId) {
        if scope_id == ScopeId::ROOT {
            return;
        }
        let Some(scope_slot) = self.scopes.get_mut(scope_id.index as usize) else {
            return;
        };
        if !scope_slot.alive || scope_slot.generation != scope_id.generation {
            return;
        }
        let prev_scope_gen = scope_slot.generation;
        let (next_scope_gen, scope_saturated) = self.next_slot_gen(prev_scope_gen);
        let scope_slot = &mut self.scopes[scope_id.index as usize];
        scope_slot.alive = false;
        scope_slot.paused = false;
        scope_slot.paused_flag = None;
        scope_slot.generation = next_scope_gen;
        let parent_id = scope_slot.parent.take();
        let children = std::mem::take(&mut scope_slot.owned_children);
        let subs = std::mem::take(&mut scope_slot.owned_subscribers);
        let cbs = std::mem::take(&mut scope_slot.owned_callbacks);
        let sigs = std::mem::take(&mut scope_slot.owned_signals);
        let ctxs = std::mem::take(&mut scope_slot.contexts);
        let cleanups = std::mem::take(&mut scope_slot.cleanups);
        self.record_bumped_gen(next_scope_gen);
        for (_, val) in ctxs {
            self.deferred_value_drops.push(val);
        }
        for (active_opt, cb) in cleanups {
            if active_opt
                .as_ref()
                .is_none_or(|a| a.load(std::sync::atomic::Ordering::Acquire))
            {
                self.deferred_cleanups.push(cb);
            }
        }
        if !scope_saturated {
            self.free_scopes.push(scope_id.index);
        }

        if let Some(pid) = parent_id {
            if let Some(parent_slot) = self
                .scopes
                .get_mut(pid.index as usize)
                .filter(|p| p.alive && p.generation == pid.generation)
            {
                parent_slot.owned_children.retain(|&c| c != scope_id);
            }
        }

        for child_id in children {
            self.dispose_scope_recursive(child_id);
        }
        for sub_id in subs {
            self.dispose_subscriber(sub_id);
        }
        self.dispose_owned_callbacks(cbs);
        self.dispose_owned_signals_and_cleanups(scope_id, sigs);
    }

    fn dispose_owned_callbacks(&mut self, cbs: Vec<CallbackId>) {
        let mut bumped = Vec::new();
        for cb_id in cbs {
            let prev_opt = self
                .callbacks
                .get(cb_id.index as usize)
                .filter(|c| c.alive && c.generation == cb_id.generation)
                .map(|c| c.generation);
            if let Some(prev_gen) = prev_opt {
                let (next_gen, saturated) = self.next_slot_gen(prev_gen);
                let slot = &mut self.callbacks[cb_id.index as usize];
                slot.dispose(&mut self.deferred_value_drops, next_gen);
                bumped.push(next_gen);
                if !saturated {
                    self.free_callbacks.push(cb_id.index);
                }
            }
        }
        for next_gen in bumped {
            self.record_bumped_gen(next_gen);
        }
    }

    fn dispose_owned_signals_and_cleanups(&mut self, scope_id: ScopeId, sigs: Vec<SignalId>) {
        let mut bumped_sigs = Vec::new();
        for sig_id in sigs {
            let prev_opt = self
                .signals
                .get(sig_id.index as usize)
                .filter(|s| s.flags.is_alive() && s.generation == sig_id.generation)
                .map(|s| s.generation);
            if let Some(prev_gen) = prev_opt {
                let (next_sig_gen, sig_saturated) = self.next_slot_gen(prev_gen);
                let slot = &mut self.signals[sig_id.index as usize];
                slot.dispose(&mut self.deferred_value_drops, next_sig_gen);
                if let Some(init) = self.initial_values.remove(&sig_id.index) {
                    self.deferred_value_drops.push(init);
                }
                bumped_sigs.push(next_sig_gen);
                if !sig_saturated {
                    self.free_signals.push(sig_id.index);
                }
            }
        }
        for next_sig_gen in bumped_sigs {
            self.record_bumped_gen(next_sig_gen);
        }
        let _ = scope_id;
    }
}
