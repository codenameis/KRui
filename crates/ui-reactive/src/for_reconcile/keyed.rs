//! Hashed/linear keyed reconciliation, empty-branch handling, and disposal helpers for `for_reconcile`.

use super::{AnchorTarget, ForListState, ForReconcileHost, KeyedForEntry, unmount_optional_branch};
use krui_signals::{Scope, Signal};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;

pub(super) type HashedReconcileOut<T, K, N> = (
    Vec<KeyedForEntry<T, K, N>>,
    Vec<KeyedForEntry<T, K, N>>,
    Vec<(Signal<T>, T)>,
);

type IndexedForEntry<T, K, N> = (usize, KeyedForEntry<T, K, N>);
type OldKeyedEntryMap<T, K, N> = HashMap<K, VecDeque<IndexedForEntry<T, K, N>>>;

pub(super) fn reconcile_keyed_hashed<H, T, K, M>(
    host: &mut H,
    parent: Option<H::NodeId>,
    old_entries: Vec<KeyedForEntry<T, K, H::NodeId>>,
    keyed_new: Vec<(K, T)>,
    eq_fn: &impl Fn(&T, &T) -> bool,
    item_mounter: &M,
) -> HashedReconcileOut<T, K, H::NodeId>
where
    H: ForReconcileHost,
    T: 'static,
    K: Eq + Hash + Clone,
    M: Fn(&mut H, Option<H::NodeId>, Signal<T>) -> Vec<H::NodeId> + ?Sized,
{
    let mut old_map: OldKeyedEntryMap<T, K, H::NodeId> = HashMap::with_capacity(old_entries.len());
    for (orig_idx, entry) in old_entries.into_iter().enumerate() {
        old_map
            .entry(entry.key.clone())
            .or_default()
            .push_back((orig_idx, entry));
    }
    let mut next_entries = Vec::with_capacity(keyed_new.len());
    let mut sig_updates = Vec::new();
    for (key, item_val) in keyed_new {
        match pop_hashed_entry(&mut old_map, &key) {
            Some((_, entry)) => {
                let unchanged = entry
                    .item_sig
                    .try_with(|prev| eq_fn(prev, &item_val))
                    .unwrap_or(false);
                if !unchanged {
                    sig_updates.push((entry.item_sig, item_val));
                }
                next_entries.push(entry);
            }
            _ => {
                next_entries.push(mount_single_entry(
                    host,
                    parent,
                    key,
                    item_val,
                    item_mounter,
                ));
            }
        }
    }
    let mut indexed_leftovers: Vec<IndexedForEntry<T, K, H::NodeId>> =
        old_map.into_values().flatten().collect();
    indexed_leftovers.sort_unstable_by_key(|(idx, _)| *idx);
    let leftovers = indexed_leftovers
        .into_iter()
        .map(|(_, entry)| entry)
        .collect();
    (next_entries, leftovers, sig_updates)
}

fn pop_hashed_entry<T: 'static, K: Eq + Hash, N>(
    map: &mut OldKeyedEntryMap<T, K, N>,
    key: &K,
) -> Option<IndexedForEntry<T, K, N>> {
    let queue = map.get_mut(key)?;
    let entry = queue.pop_front();
    if queue.is_empty() {
        map.remove(key);
    }
    entry
}

pub(super) type CollectedLinearOut<T, K, N> = (Vec<KeyedForEntry<T, K, N>>, Vec<(Signal<T>, T)>);

pub(super) fn collect_linear_entries<H, T, K, M>(
    host: &mut H,
    parent: Option<H::NodeId>,
    old_slots: &mut [Option<KeyedForEntry<T, K, H::NodeId>>],
    keyed_new: Vec<(K, T)>,
    item_mounter: &M,
) -> CollectedLinearOut<T, K, H::NodeId>
where
    H: ForReconcileHost,
    T: 'static,
    K: Eq,
    M: Fn(&mut H, Option<H::NodeId>, Signal<T>) -> Vec<H::NodeId> + ?Sized,
{
    let mut next_entries = Vec::with_capacity(keyed_new.len());
    let mut sig_updates = Vec::new();
    for (key, item_val) in keyed_new {
        match take_matching_entry(old_slots, &key) {
            Some(entry) => {
                sig_updates.push((entry.item_sig, item_val));
                next_entries.push(entry);
            }
            _ => {
                next_entries.push(mount_single_entry(
                    host,
                    parent,
                    key,
                    item_val,
                    item_mounter,
                ));
            }
        }
    }
    (next_entries, sig_updates)
}

pub(super) fn prune_removed_entries<H: ForReconcileHost, T: 'static, K: Eq>(
    host: &mut H,
    old_slots: &mut [Option<KeyedForEntry<T, K, H::NodeId>>],
    keyed_new: &[(K, T)],
) {
    let mut removed = Vec::new();
    for slot in old_slots {
        let should_prune = slot
            .as_ref()
            .is_some_and(|e| !keyed_new.iter().any(|(k, _)| *k == e.key));
        if should_prune && let Some(entry) = slot.take() {
            removed.push((Some(entry.scope), entry.nodes));
        }
    }
    if !removed.is_empty() {
        host.unmount_entries_batch(removed);
    }
}

fn take_matching_entry<T: 'static, K: Eq, N>(
    old_slots: &mut [Option<KeyedForEntry<T, K, N>>],
    key: &K,
) -> Option<KeyedForEntry<T, K, N>> {
    old_slots.iter_mut().find_map(|slot| {
        slot.as_ref()
            .is_some_and(|e| &e.key == key)
            .then(|| slot.take())
            .flatten()
    })
}

pub(super) fn apply_empty_for_list<H, T, K, E>(
    host: &mut H,
    target: AnchorTarget<H::NodeId>,
    state: &RefCell<ForListState<T, K, H::NodeId>>,
    empty_mounter: Option<&E>,
) where
    H: ForReconcileHost,
    T: 'static,
    E: Fn(&mut H, Option<H::NodeId>) -> Vec<H::NodeId> + ?Sized,
{
    let (my_epoch, old_entries, old_empty_scope, old_empty_nodes, has_empty) = {
        let mut st = state.borrow_mut();
        if empty_mounter.is_some() && st.empty_scope.is_some() && st.entries.is_empty() {
            return;
        }
        st.epoch = st.epoch.wrapping_add(1);
        let old_entries = std::mem::take(&mut st.entries);
        let has_empty = st.empty_scope.is_some();
        let (es, en) = if empty_mounter.is_none() {
            (st.empty_scope.take(), std::mem::take(&mut st.empty_nodes))
        } else {
            (None, Vec::new())
        };
        (st.epoch, old_entries, es, en, has_empty)
    };
    dispose_entries(host, old_entries);
    if state.borrow().epoch != my_epoch {
        unmount_optional_branch(host, old_empty_scope, old_empty_nodes);
        return;
    }
    let Some(empty_fn) = empty_mounter else {
        unmount_optional_branch(host, old_empty_scope, old_empty_nodes);
        if state.borrow().epoch == my_epoch {
            host.clear_anchor_empty(target);
        }
        return;
    };
    if has_empty {
        return;
    }
    let escope = Scope::new();
    let enodes = escope.run(|| empty_fn(host, target.parent));
    if state.borrow().epoch != my_epoch {
        host.unmount_entry(Some(escope), enodes);
        return;
    }
    let owned_scopes = if H::TRACKS_OWNED_SCOPES {
        vec![escope]
    } else {
        Vec::new()
    };
    host.commit_anchor_nodes(target, &enodes, owned_scopes);
    let mut st = state.borrow_mut();
    if st.epoch != my_epoch {
        drop(st);
        host.unmount_entry(Some(escope), enodes);
        return;
    }
    st.empty_scope = Some(escope);
    st.empty_nodes = enodes;
}

pub(super) fn mount_single_entry<H, T, K, M>(
    host: &mut H,
    parent: Option<H::NodeId>,
    key: K,
    item_val: T,
    item_mounter: &M,
) -> KeyedForEntry<T, K, H::NodeId>
where
    H: ForReconcileHost,
    T: 'static,
    M: Fn(&mut H, Option<H::NodeId>, Signal<T>) -> Vec<H::NodeId> + ?Sized,
{
    let scope = Scope::new();
    let (item_sig, nodes) = scope.run(|| {
        let sig = Signal::new(item_val);
        let mounted = item_mounter(host, parent, sig);
        (sig, mounted)
    });
    KeyedForEntry {
        key,
        scope,
        item_sig,
        nodes,
    }
}

pub(super) fn dispose_entries<H: ForReconcileHost, T: 'static, K>(
    host: &mut H,
    entries: impl IntoIterator<Item = KeyedForEntry<T, K, H::NodeId>>,
) {
    let batch: Vec<(Option<Scope>, Vec<H::NodeId>)> = entries
        .into_iter()
        .map(|entry| (Some(entry.scope), entry.nodes))
        .collect();
    if !batch.is_empty() {
        host.unmount_entries_batch(batch);
    }
}
