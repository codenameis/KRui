//! Monomorphic, key-preserving retained list reconciler for `<template each="item in items" key="expr">`.

use krui_ui_types::{BridgeNodeId, RetainedTreeBridge};
use std::any::{Any, TypeId};
use std::collections::HashMap;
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

#[derive(Clone)]
enum ListKeyInner {
    Int { type_id: TypeId, bits: u64 },
    Boxed(Rc<dyn DynKey>),
}

/// Shareable exact-equality key wrapper avoiding heap allocation for integer keys (`W3`).
#[derive(Clone)]
pub struct AnyListKey(ListKeyInner);

impl AnyListKey {
    /// Wraps any `Eq + Hash + 'static` key value without boxing integer primitives.
    #[must_use]
    pub fn new<K: Eq + Hash + 'static>(key: K) -> Self {
        let any_ref: &dyn Any = &key;
        let type_id = TypeId::of::<K>();
        if let Some(&v) = any_ref.downcast_ref::<u64>() {
            return Self(ListKeyInner::Int { type_id, bits: v });
        }
        if let Some(&v) = any_ref.downcast_ref::<usize>() {
            return Self(ListKeyInner::Int {
                type_id,
                bits: v as u64,
            });
        }
        if let Some(&v) = any_ref.downcast_ref::<u32>() {
            return Self(ListKeyInner::Int {
                type_id,
                bits: u64::from(v),
            });
        }
        if let Some(&v) = any_ref.downcast_ref::<u16>() {
            return Self(ListKeyInner::Int {
                type_id,
                bits: u64::from(v),
            });
        }
        if let Some(&v) = any_ref.downcast_ref::<u8>() {
            return Self(ListKeyInner::Int {
                type_id,
                bits: u64::from(v),
            });
        }
        if let Some(&v) = any_ref.downcast_ref::<i64>() {
            return Self(ListKeyInner::Int {
                type_id,
                bits: v as u64,
            });
        }
        if let Some(&v) = any_ref.downcast_ref::<isize>() {
            return Self(ListKeyInner::Int {
                type_id,
                bits: v as u64,
            });
        }
        if let Some(&v) = any_ref.downcast_ref::<i32>() {
            return Self(ListKeyInner::Int {
                type_id,
                bits: v as u64,
            });
        }
        if let Some(&v) = any_ref.downcast_ref::<i16>() {
            return Self(ListKeyInner::Int {
                type_id,
                bits: v as u64,
            });
        }
        if let Some(&v) = any_ref.downcast_ref::<i8>() {
            return Self(ListKeyInner::Int {
                type_id,
                bits: v as u64,
            });
        }
        Self(ListKeyInner::Boxed(Rc::new(key)))
    }
}

impl PartialEq for AnyListKey {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (
                ListKeyInner::Int {
                    type_id: ta,
                    bits: a,
                },
                ListKeyInner::Int {
                    type_id: tb,
                    bits: b,
                },
            ) => ta == tb && a == b,
            (ListKeyInner::Boxed(a), ListKeyInner::Boxed(b)) => {
                Rc::ptr_eq(a, b) || a.key_eq(b.as_ref())
            }
            _ => false,
        }
    }
}

impl Eq for AnyListKey {}

impl Hash for AnyListKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match &self.0 {
            ListKeyInner::Int { type_id, bits } => {
                0_u8.hash(state);
                type_id.hash(state);
                bits.hash(state);
            }
            ListKeyInner::Boxed(k) => {
                1_u8.hash(state);
                k.key_hash(state);
            }
        }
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
    /// Reconciles `items` by exact key equality using prefix/suffix trim and `O(M log M)` LIS
    /// minimal DOM moves via [`RetainedTreeBridge::insert_before`] (`W2`).
    pub fn reconcile<T>(
        &mut self,
        tree: &mut dyn RetainedTreeBridge,
        mut items: Vec<(K, T)>,
        ops: KeyedListOps<'_, T, S>,
    ) {
        let old_len = self.entries.len();
        let new_len = items.len();
        let mut start = 0_usize;
        while start < old_len && start < new_len && self.entries[start].key == items[start].0 {
            (ops.update)(tree, &mut self.entries[start].state, &items[start].1);
            start += 1;
        }
        let mut old_end = old_len;
        let mut new_end = new_len;
        while old_end > start
            && new_end > start
            && self.entries[old_end - 1].key == items[new_end - 1].0
        {
            old_end -= 1;
            new_end -= 1;
            (ops.update)(tree, &mut self.entries[old_end].state, &items[new_end].1);
        }
        if start == old_end && start == new_end {
            return;
        }
        let mut roots_buf = Vec::new();
        let tail_ref = |entries: &[KeyedListEntry<K, S>],
                        idx: usize,
                        anchor: BridgeNodeId,
                        roots_of: &mut dyn FnMut(&S, &mut Vec<BridgeNodeId>),
                        buf: &mut Vec<BridgeNodeId>| {
            if let Some(next_entry) = entries.get(idx) {
                buf.clear();
                roots_of(&next_entry.state, buf);
                buf.first().copied().unwrap_or(anchor)
            } else {
                anchor
            }
        };
        // Pure deletion inside middle window (0 DOM moves).
        if start == new_end {
            for removed in self.entries.drain(start..old_end) {
                (ops.unmount)(tree, removed.state);
            }
            return;
        }
        // Pure insertion inside middle window (1 insert_before per new root node).
        if start == old_end {
            self.insert_middle_unique(
                tree,
                (start, old_end),
                items.drain(start..new_end),
                (ops.mount, ops.update, ops.roots_of),
            );
            return;
        }
        // General middle reorder: update survivors, mount new, unmount stale, move only non-LIS items.
        let mut old_by_key: HashMap<K, (usize, S)> = HashMap::with_capacity(old_end - start);
        for (rel_idx, entry) in self.entries.drain(start..old_end).enumerate() {
            old_by_key.insert(entry.key, (rel_idx, entry.state));
        }
        let mut next_mid: Vec<KeyedListEntry<K, S>> = Vec::with_capacity(new_end - start);
        let mut new_to_old: Vec<Option<usize>> = Vec::with_capacity(new_end - start);
        let mut seen = retained_key_set(&self.entries, start, start, new_end - start);
        for (key, value) in items.drain(start..new_end) {
            if !seen.insert(key.clone()) {
                continue;
            }
            match old_by_key.remove(&key) {
                Some((prev_rel, mut existing)) => {
                    (ops.update)(tree, &mut existing, &value);
                    new_to_old.push(Some(prev_rel));
                    next_mid.push(KeyedListEntry {
                        key,
                        state: existing,
                    });
                }
                None => {
                    let mut state = (ops.mount)(tree, self.parent, &value);
                    (ops.update)(tree, &mut state, &value);
                    new_to_old.push(None);
                    next_mid.push(KeyedListEntry { key, state });
                }
            }
        }
        for (_, (_, stale)) in old_by_key {
            (ops.unmount)(tree, stale);
        }
        let in_lis = compute_lis_mask(&new_to_old);
        let mut next_ref = tail_ref(
            &self.entries,
            start,
            self.anchor,
            ops.roots_of,
            &mut roots_buf,
        );
        for (i, entry) in next_mid.iter().enumerate().rev() {
            roots_buf.clear();
            (ops.roots_of)(&entry.state, &mut roots_buf);
            if in_lis[i] {
                if let Some(&first) = roots_buf.first() {
                    next_ref = first;
                }
            } else {
                for &r in roots_buf.iter().rev() {
                    tree.insert_before(self.parent, r, next_ref);
                    next_ref = r;
                }
            }
        }
        self.entries.splice(start..start, next_mid);
    }

    fn insert_middle_unique<T>(
        &mut self,
        tree: &mut dyn RetainedTreeBridge,
        (start, old_end): (usize, usize),
        items: std::vec::Drain<'_, (K, T)>,
        (mount, update, roots_of): (
            KeyedMountFn<'_, T, S>,
            KeyedUpdateFn<'_, T, S>,
            KeyedRootsFn<'_, S>,
        ),
    ) {
        let mut roots_buf = Vec::new();
        let mut next_ref = self.entries.get(old_end).map_or(self.anchor, |e| {
            roots_of(&e.state, &mut roots_buf);
            roots_buf.first().copied().unwrap_or(self.anchor)
        });
        let mut seen = retained_key_set(&self.entries, start, old_end, items.len());
        let mut inserted: Vec<KeyedListEntry<K, S>> = Vec::with_capacity(items.len());
        for (key, value) in items {
            if !seen.insert(key.clone()) {
                continue;
            }
            let mut state = mount(tree, self.parent, &value);
            update(tree, &mut state, &value);
            inserted.push(KeyedListEntry { key, state });
        }
        for entry in inserted.iter().rev() {
            roots_buf.clear();
            roots_of(&entry.state, &mut roots_buf);
            for &r in roots_buf.iter().rev() {
                tree.insert_before(self.parent, r, next_ref);
                next_ref = r;
            }
        }
        self.entries.splice(start..start, inserted);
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

fn retained_key_set<K: Eq + Hash + Clone, S>(
    entries: &[KeyedListEntry<K, S>],
    prefix_end: usize,
    suffix_start: usize,
    extra: usize,
) -> std::collections::HashSet<K> {
    let suffix_len = entries.len().saturating_sub(suffix_start);
    let mut seen = std::collections::HashSet::with_capacity(prefix_end + suffix_len + extra);
    for entry in &entries[..prefix_end] {
        seen.insert(entry.key.clone());
    }
    for entry in &entries[suffix_start..] {
        seen.insert(entry.key.clone());
    }
    seen
}

/// Computes an `O(M log M)` Longest Increasing Subsequence mask over surviving old indices.
fn compute_lis_mask(new_to_old: &[Option<usize>]) -> Vec<bool> {
    let mut keep = vec![false; new_to_old.len()];
    let mut tails: Vec<(usize, usize)> = Vec::new();
    let mut prev: Vec<Option<usize>> = vec![None; new_to_old.len()];
    for (i, &opt_old) in new_to_old.iter().enumerate() {
        let Some(old_pos) = opt_old else {
            continue;
        };
        let pos = tails.partition_point(|&(val, _)| val < old_pos);
        if pos > 0 {
            prev[i] = Some(tails[pos - 1].1);
        }
        if pos == tails.len() {
            tails.push((old_pos, i));
        } else {
            tails[pos] = (old_pos, i);
        }
    }
    let mut cur = tails.last().map(|&(_, idx)| idx);
    while let Some(idx) = cur {
        keep[idx] = true;
        cur = prev[idx];
    }
    keep
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::hash_map::DefaultHasher;

    fn hash_key(k: &AnyListKey) -> u64 {
        let mut h = DefaultHasher::new();
        k.hash(&mut h);
        h.finish()
    }

    #[test]
    fn any_list_key_preserves_integer_type_identity() {
        assert!(AnyListKey::new(1_u32) != AnyListKey::new(1_u64));
        assert!(AnyListKey::new(1_i32) != AnyListKey::new(1_u32));
        assert!(AnyListKey::new(-1_i8) != AnyListKey::new(-1_i32));
        let a = AnyListKey::new(42_u32);
        let b = AnyListKey::new(42_u32);
        assert!(a == b);
        assert_eq!(hash_key(&a), hash_key(&b));
    }

    #[test]
    fn reconcile_calls_update_after_mount_for_inserted_items() {
        struct DummyBridge(u32);
        impl RetainedTreeBridge for DummyBridge {
            fn register_scoped_stylesheet(&mut self, _: &'static str, _: &str) {}
            fn create_element(&mut self, _: Option<BridgeNodeId>, _: &'static str) -> BridgeNodeId {
                self.0 += 1;
                BridgeNodeId::new(self.0, 0)
            }
            fn create_anchor(&mut self, _: Option<BridgeNodeId>) -> BridgeNodeId {
                self.create_element(None, "anchor")
            }
            fn place_nodes_before_anchor(
                &mut self,
                _: Option<BridgeNodeId>,
                _: BridgeNodeId,
                _: &[BridgeNodeId],
            ) {
            }
            fn unmount(&mut self, _: BridgeNodeId) {}
            fn set_text(&mut self, _: BridgeNodeId, _: &str) {}
            fn set_attr(&mut self, _: BridgeNodeId, _: &str, _: &str) {}
            fn remove_attr(&mut self, _: BridgeNodeId, _: &str) {}
            fn set_classes(&mut self, _: BridgeNodeId, _: &[&str]) {}
            fn set_css_var(&mut self, _: BridgeNodeId, _: &str, _: &str) {}
            fn set_disabled(&mut self, _: BridgeNodeId, _: bool) {}
            fn set_event_listener(
                &mut self,
                _: BridgeNodeId,
                _: krui_ui_types::UiDomEventKind,
                _: krui_ui_types::EventModifiers,
                _: krui_ui_types::EventTargetId,
            ) {
            }
            fn drain_events(&mut self) -> Vec<krui_ui_types::DispatchedEvent> {
                Vec::new()
            }
        }

        let mut bridge = DummyBridge(0);
        let anchor = bridge.create_anchor(None);
        let mut list = KeyedListState::<u32, (BridgeNodeId, Vec<String>)>::new(None, anchor);
        let log = std::cell::RefCell::new(Vec::new());
        let mut run = |items: Vec<(u32, &'static str)>| {
            list.reconcile(
                &mut bridge,
                items,
                KeyedListOps {
                    mount: &mut |b, _, v| {
                        log.borrow_mut().push(format!("mount:{v}"));
                        (b.create_element(None, "div"), Vec::new())
                    },
                    update: &mut |_, st, v| {
                        log.borrow_mut().push(format!("update:{v}"));
                        st.1.push((*v).to_string());
                    },
                    roots_of: &mut |st, out| out.push(st.0),
                    unmount: &mut |_, _| {},
                },
            );
        };
        run(vec![(1, "a"), (2, "b")]);
        assert_eq!(
            *log.borrow(),
            vec!["mount:a", "update:a", "mount:b", "update:b"]
        );
        log.borrow_mut().clear();
        run(vec![(2, "b2"), (3, "c")]);
        assert_eq!(*log.borrow(), vec!["update:b2", "mount:c", "update:c"]);
    }
}
