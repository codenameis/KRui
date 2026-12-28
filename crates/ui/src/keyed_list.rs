//! Monomorphic, key-preserving retained list reconciler for `<template each="item in items" key="expr">`.

use krui_ui_types::{BridgeNodeId, RetainedTreeBridge};
use std::any::{Any, TypeId};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

trait DynKey {
    fn key_eq(&self, other: &dyn DynKey) -> bool;
    fn key_hash(&self, state: &mut dyn Hasher);
    fn as_any(&self) -> &dyn Any;
}

impl<K: Eq + Hash + 'static> DynKey for K {
    fn key_eq(&self, other: &dyn DynKey) -> bool {
        other.as_any().downcast_ref::<K>() == Some(self)
    }

    fn key_hash(&self, mut state: &mut dyn Hasher) {
        TypeId::of::<K>().hash(&mut state);
        self.hash(&mut state);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Shareable exact-equality key wrapper enabling monomorphic `KeyedListState<AnyListKey, S>`
/// fields in macro-generated `MountState` structs while keeping `O(N)` hashing and `Rc` clones.
#[derive(Clone)]
pub struct AnyListKey(Rc<dyn DynKey>);

impl AnyListKey {
    /// Wraps any `Eq + Hash + 'static` key value without hashing loss.
    #[must_use]
    pub fn new<K: Eq + Hash + 'static>(key: K) -> Self {
        Self(Rc::new(key))
    }
}

impl PartialEq for AnyListKey {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || self.0.key_eq(other.0.as_ref())
    }
}

impl Eq for AnyListKey {}

impl Hash for AnyListKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.key_hash(state);
    }
}

/// Single keyed item holding its stable key `K` and mounted component/DOM subtree state `S`.
pub struct KeyedListEntry<K, S> {
    pub key: K,
    pub state: S,
}

/// Retained anchor state that preserves existing keyed item instances and local component state
/// across insertions, deletions, and reordering with zero boxing and `O(N)` complexity.
pub struct KeyedListState<K, S> {
    anchor: BridgeNodeId,
    parent: Option<BridgeNodeId>,
    entries: Vec<KeyedListEntry<K, S>>,
}

impl<K, S> KeyedListState<K, S> {
    /// Creates an empty keyed list bound to `anchor` under `parent`.
    #[must_use]
    pub fn new(parent: Option<BridgeNodeId>, anchor: BridgeNodeId) -> Self {
        Self {
            anchor,
            parent,
            entries: Vec::new(),
        }
    }

    /// Returns a slice of mounted entries for event routing, job routing, and emit draining.
    #[inline]
    pub fn entries(&self) -> &[KeyedListEntry<K, S>] {
        &self.entries
    }

    /// Returns a mutable slice of mounted entries.
    #[inline]
    pub fn entries_mut(&mut self) -> &mut [KeyedListEntry<K, S>] {
        &mut self.entries
    }
}

/// Callback mounting a newly inserted keyed item.
pub type KeyedMountFn<'a, T, S> =
    &'a mut dyn FnMut(&mut dyn RetainedTreeBridge, Option<BridgeNodeId>, &T) -> S;
/// Callback updating an existing keyed item in place.
pub type KeyedUpdateFn<'a, T, S> = &'a mut dyn FnMut(&mut dyn RetainedTreeBridge, &mut S, &T);
/// Callback collecting the retained root nodes owned by one keyed item.
pub type KeyedRootsFn<'a, S> = &'a mut dyn FnMut(&S, &mut Vec<BridgeNodeId>);
/// Callback unmounting a removed keyed item.
pub type KeyedUnmountFn<'a, S> = &'a mut dyn FnMut(&mut dyn RetainedTreeBridge, S);

/// Lifecycle callbacks bundled for [`KeyedListState::reconcile`].
pub struct KeyedListOps<'a, T, S> {
    pub mount: KeyedMountFn<'a, T, S>,
    pub update: KeyedUpdateFn<'a, T, S>,
    pub roots_of: KeyedRootsFn<'a, S>,
    pub unmount: KeyedUnmountFn<'a, S>,
}

impl<K: Eq + Hash + Clone, S> KeyedListState<K, S> {
    /// Reconciles `items` by exact key equality in `O(N)` time, taking a zero-allocation
    /// in-place fast path when keys and order match the previous turn.
    pub fn reconcile<T>(
        &mut self,
        tree: &mut dyn RetainedTreeBridge,
        items: Vec<(K, T)>,
        ops: KeyedListOps<'_, T, S>,
    ) {
        if self.entries.len() == items.len()
            && self
                .entries
                .iter()
                .zip(items.iter())
                .all(|(entry, (k, _))| entry.key == *k)
        {
            for (entry, (_, value)) in self.entries.iter_mut().zip(items.iter()) {
                (ops.update)(tree, &mut entry.state, value);
            }
            return;
        }

        let prev_len = self.entries.len();
        let mut old_by_key: HashMap<K, (usize, S)> = HashMap::with_capacity(prev_len);
        for (idx, entry) in self.entries.drain(..).enumerate() {
            old_by_key.insert(entry.key, (idx, entry.state));
        }

        let mut order_changed = items.len() != prev_len;
        let mut seen: HashSet<K> = HashSet::with_capacity(items.len());
        let mut next_entries: Vec<KeyedListEntry<K, S>> = Vec::with_capacity(items.len());

        for (idx, (key, value)) in items.into_iter().enumerate() {
            if !seen.insert(key.clone()) {
                continue;
            }
            let state = match old_by_key.remove(&key) {
                Some((prev_idx, mut existing)) => {
                    if prev_idx != idx {
                        order_changed = true;
                    }
                    (ops.update)(tree, &mut existing, &value);
                    existing
                }
                _ => {
                    order_changed = true;
                    (ops.mount)(tree, self.parent, &value)
                }
            };
            next_entries.push(KeyedListEntry { key, state });
        }

        for (_, (_, stale)) in old_by_key {
            order_changed = true;
            (ops.unmount)(tree, stale);
        }

        if order_changed {
            let mut ordered_nodes = Vec::with_capacity(next_entries.len());
            for entry in &next_entries {
                (ops.roots_of)(&entry.state, &mut ordered_nodes);
            }
            tree.place_nodes_before_anchor(self.parent, self.anchor, &ordered_nodes);
        }

        self.entries = next_entries;
    }

    /// Unmounts every remaining entry when the enclosing component or branch is torn down.
    pub fn unmount_all(
        mut self,
        tree: &mut dyn RetainedTreeBridge,
        mut unmount_item: impl FnMut(&mut dyn RetainedTreeBridge, S),
    ) {
        for entry in self.entries.drain(..) {
            unmount_item(tree, entry.state);
        }
        tree.unmount(self.anchor);
    }
}
