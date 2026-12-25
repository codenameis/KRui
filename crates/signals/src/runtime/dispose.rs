//! Scope allocation, subscriber dependency clearing, and recursive disposal for [`ReactiveRuntime`].

use super::{ComputedState, ReactiveRuntime};
use crate::arena::{CallbackId, ScopeId, ScopeSlot, SignalId, SubscriberId};

impl ReactiveRuntime {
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
        scope_slot.generation = next_scope_gen;
        let parent_id = scope_slot.parent.take();
        let children = std::mem::take(&mut scope_slot.owned_children);
        let subs = std::mem::take(&mut scope_slot.owned_subscribers);
        let cbs = std::mem::take(&mut scope_slot.owned_callbacks);
        let sigs = std::mem::take(&mut scope_slot.owned_signals);
        let ctxs = std::mem::take(&mut scope_slot.contexts);
        self.record_bumped_gen(next_scope_gen);
        for (_, val) in ctxs {
            self.deferred_value_drops.push(val);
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
        let mut remaining_cleanups = Vec::with_capacity(self.scope_cleanups.len());
        for (sid, active_opt, cb) in std::mem::take(&mut self.scope_cleanups) {
            if sid == scope_id {
                self.deferred_cleanups.push(cb);
            } else if active_opt
                .as_ref()
                .is_none_or(|a| a.load(std::sync::atomic::Ordering::Acquire))
            {
                remaining_cleanups.push((sid, active_opt, cb));
            }
        }
        self.scope_cleanups = remaining_cleanups;
    }
}
