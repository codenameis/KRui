//! Keyed `<for>` + `<empty>` reconciliation with zero-clone slice fast-paths for `ViewTree`.

use crate::view_tree::control_flow::{set_anchor_owned_scopes, BranchMountFn};
use crate::view_tree::{NodeId, ViewTree};
use krui_signals::{untracked, Effect, Scope, Signal};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::rc::Rc;

struct KeyedForEntry<T: 'static, K> {
    key: K,
    scope: Scope,
    item_sig: Signal<T>,
    nodes: Vec<NodeId>,
}

struct ForListState<T: 'static, K> {
    entries: Vec<KeyedForEntry<T, K>>,
    empty_scope: Option<Scope>,
    empty_nodes: Vec<NodeId>,
}

impl<T: 'static, K> Drop for ForListState<T, K> {
    fn drop(&mut self) {
        for entry in self.entries.drain(..) {
            entry.scope.dispose();
        }
        if let Some(escope) = self.empty_scope.take() {
            escope.dispose();
        }
    }
}

enum SlicedForPlan<T, K> {
    NoOp,
    Empty,
    SameOrder(Vec<(usize, T)>),
    Full(Vec<(K, T)>),
}

impl ViewTree {
    /// Mounts a reactive keyed `<for each="{item in list}" key="{item.id}">` list (plus optional
    /// `<empty>` fallback) directly into `parent` without creating a wrapper layout box.
    pub fn mount_for<T, K>(
        &mut self,
        parent: Option<NodeId>,
        items_fn: impl Fn() -> Vec<T> + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        item_mounter: impl Fn(&mut ViewTree, Option<NodeId>, Signal<T>) -> Vec<NodeId> + 'static,
        empty_mounter: Option<BranchMountFn>,
    ) -> NodeId
    where
        T: Clone + 'static,
        K: Eq + Clone + 'static,
    {
        let anchor_id = self.create_anchor_node(parent);
        self.attach_for_to_anchor(
            parent,
            anchor_id,
            items_fn,
            key_fn,
            item_mounter,
            empty_mounter,
        )
    }

    /// Attaches a reactive keyed `<for>` controller to an existing pre-allocated anchor node.
    pub fn attach_for_to_anchor<T, K>(
        &mut self,
        parent: Option<NodeId>,
        anchor_id: NodeId,
        items_fn: impl Fn() -> Vec<T> + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        item_mounter: impl Fn(&mut ViewTree, Option<NodeId>, Signal<T>) -> Vec<NodeId> + 'static,
        empty_mounter: Option<BranchMountFn>,
    ) -> NodeId
    where
        T: Clone + 'static,
        K: Eq + Clone + 'static,
    {
        let state = Rc::new(RefCell::new(ForListState::<T, K> {
            entries: Vec::new(),
            empty_scope: None,
            empty_nodes: Vec::new(),
        }));
        let item_mounter = Rc::new(item_mounter);
        let parent_scope = Scope::current();
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let items = items_fn();
            untracked(|| {
                parent_scope.run(|| {
                    let Some(inner_rc) = tree_weak.upgrade() else {
                        return;
                    };
                    let mut tree = ViewTree { inner: inner_rc };
                    reconcile_for_list(
                        &mut tree,
                        parent,
                        anchor_id,
                        &mut state.borrow_mut(),
                        items,
                        &key_fn,
                        &item_mounter,
                        empty_mounter.as_ref(),
                    );
                });
            });
        });

        self.inner.borrow_mut().push_effect(anchor_id, effect);
        anchor_id
    }

    /// Mounts a reactive keyed `<for>` list using slice borrowing and optional `PartialEq` skipping.
    pub fn mount_for_sliced<T, K>(
        &mut self,
        parent: Option<NodeId>,
        with_items: impl Fn(&mut dyn FnMut(&[T])) + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        eq_fn: impl Fn(&T, &T) -> bool + 'static,
        item_mounter: impl Fn(&mut ViewTree, Option<NodeId>, Signal<T>) -> Vec<NodeId> + 'static,
        empty_mounter: Option<BranchMountFn>,
    ) -> NodeId
    where
        T: Clone + 'static,
        K: Eq + Hash + Clone + 'static,
    {
        let anchor_id = self.create_anchor_node(parent);
        self.attach_for_sliced_to_anchor(
            parent,
            anchor_id,
            with_items,
            key_fn,
            eq_fn,
            item_mounter,
            empty_mounter,
        )
    }

    /// Attaches a slice-borrowing keyed `<for>` controller to an existing pre-allocated anchor node.
    #[expect(
        clippy::too_many_arguments,
        reason = "Public mounter takes explicit closures without intermediate wrapper"
    )]
    pub fn attach_for_sliced_to_anchor<T, K>(
        &mut self,
        parent: Option<NodeId>,
        anchor_id: NodeId,
        with_items: impl Fn(&mut dyn FnMut(&[T])) + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        eq_fn: impl Fn(&T, &T) -> bool + 'static,
        item_mounter: impl Fn(&mut ViewTree, Option<NodeId>, Signal<T>) -> Vec<NodeId> + 'static,
        empty_mounter: Option<BranchMountFn>,
    ) -> NodeId
    where
        T: Clone + 'static,
        K: Eq + Hash + Clone + 'static,
    {
        let state = Rc::new(RefCell::new(ForListState::<T, K> {
            entries: Vec::new(),
            empty_scope: None,
            empty_nodes: Vec::new(),
        }));
        let item_mounter = Rc::new(item_mounter);
        let parent_scope = Scope::current();
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let mut plan = SlicedForPlan::NoOp;
            with_items(&mut |items: &[T]| {
                plan =
                    untracked(|| plan_sliced_for_update(&state.borrow(), items, &key_fn, &eq_fn));
            });
            if matches!(plan, SlicedForPlan::NoOp) {
                return;
            }
            untracked(|| {
                parent_scope.run(|| {
                    let Some(inner_rc) = tree_weak.upgrade() else {
                        return;
                    };
                    let mut tree = ViewTree { inner: inner_rc };
                    krui_signals::batch(|| {
                        apply_sliced_for_plan(
                            &mut tree,
                            parent,
                            anchor_id,
                            &state,
                            plan,
                            &eq_fn,
                            &item_mounter,
                            empty_mounter.as_ref(),
                        );
                    });
                });
            });
        });

        self.inner.borrow_mut().push_effect(anchor_id, effect);
        anchor_id
    }
}

fn plan_sliced_for_update<T: Clone + 'static, K: Eq + Clone>(
    st: &ForListState<T, K>,
    items: &[T],
    key_fn: &impl Fn(&T) -> K,
    eq_fn: &impl Fn(&T, &T) -> bool,
) -> SlicedForPlan<T, K> {
    if items.is_empty() {
        return if st.entries.is_empty() && st.empty_scope.is_some() {
            SlicedForPlan::NoOp
        } else {
            SlicedForPlan::Empty
        };
    }
    if st.empty_scope.is_none()
        && st.entries.len() == items.len()
        && st
            .entries
            .iter()
            .zip(items)
            .all(|(entry, it)| entry.key == key_fn(it))
    {
        let mut updates = Vec::new();
        for (idx, (entry, it)) in st.entries.iter().zip(items).enumerate() {
            let unchanged = entry
                .item_sig
                .try_with(|prev| eq_fn(prev, it))
                .unwrap_or(false);
            if !unchanged {
                updates.push((idx, it.clone()));
            }
        }
        return if updates.is_empty() {
            SlicedForPlan::NoOp
        } else {
            SlicedForPlan::SameOrder(updates)
        };
    }
    SlicedForPlan::Full(items.iter().map(|it| (key_fn(it), it.clone())).collect())
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn apply_sliced_for_plan<T, K>(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    anchor_id: NodeId,
    state: &RefCell<ForListState<T, K>>,
    plan: SlicedForPlan<T, K>,
    eq_fn: &impl Fn(&T, &T) -> bool,
    item_mounter: &Rc<impl Fn(&mut ViewTree, Option<NodeId>, Signal<T>) -> Vec<NodeId> + 'static>,
    empty_mounter: Option<&BranchMountFn>,
) where
    T: Clone + 'static,
    K: Eq + Hash + Clone + 'static,
{
    match plan {
        SlicedForPlan::NoOp => {}
        SlicedForPlan::Empty => {
            apply_empty_for_list(
                tree,
                parent,
                anchor_id,
                &mut state.borrow_mut(),
                empty_mounter,
            );
        }
        SlicedForPlan::SameOrder(updates) => {
            let sigs: Vec<Signal<T>> = {
                let st = state.borrow();
                updates
                    .iter()
                    .filter_map(|(idx, _)| st.entries.get(*idx).map(|e| e.item_sig))
                    .collect()
            };
            for (sig, (_, val)) in sigs.into_iter().zip(updates) {
                sig.set(val);
            }
        }
        SlicedForPlan::Full(keyed_new) => {
            let old_entries = {
                let mut st = state.borrow_mut();
                clear_empty_for_branch(tree, &mut st);
                std::mem::take(&mut st.entries)
            };
            let (next_entries, leftovers, sig_updates) =
                reconcile_keyed_hashed(tree, parent, old_entries, keyed_new, eq_fn, item_mounter);
            dispose_for_entries(tree, leftovers);
            commit_for_entries(
                tree,
                parent,
                anchor_id,
                next_entries,
                &mut state.borrow_mut(),
            );
            for (sig, val) in sig_updates {
                sig.set(val);
            }
        }
    }
}

type HashedReconcileOut<T, K> = (
    Vec<KeyedForEntry<T, K>>,
    Vec<KeyedForEntry<T, K>>,
    Vec<(Signal<T>, T)>,
);

fn reconcile_keyed_hashed<T, K>(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    old_entries: Vec<KeyedForEntry<T, K>>,
    keyed_new: Vec<(K, T)>,
    eq_fn: &impl Fn(&T, &T) -> bool,
    item_mounter: &Rc<impl Fn(&mut ViewTree, Option<NodeId>, Signal<T>) -> Vec<NodeId> + 'static>,
) -> HashedReconcileOut<T, K>
where
    T: Clone + 'static,
    K: Eq + Hash + Clone + 'static,
{
    let mut old_map: HashMap<K, VecDeque<KeyedForEntry<T, K>>> =
        HashMap::with_capacity(old_entries.len());
    for entry in old_entries {
        old_map
            .entry(entry.key.clone())
            .or_default()
            .push_back(entry);
    }
    let mut next_entries = Vec::with_capacity(keyed_new.len());
    let mut sig_updates = Vec::new();
    for (key, item_val) in keyed_new {
        if let Some(entry) = pop_hashed_entry(&mut old_map, &key) {
            let unchanged = entry
                .item_sig
                .try_with(|prev| eq_fn(prev, &item_val))
                .unwrap_or(false);
            if !unchanged {
                sig_updates.push((entry.item_sig, item_val));
            }
            next_entries.push(entry);
        } else {
            next_entries.push(mount_single_for_entry(
                tree,
                parent,
                key,
                item_val,
                item_mounter,
            ));
        }
    }
    let leftovers = old_map.into_values().flatten().collect();
    (next_entries, leftovers, sig_updates)
}

fn pop_hashed_entry<T: 'static, K: Eq + Hash>(
    map: &mut HashMap<K, VecDeque<KeyedForEntry<T, K>>>,
    key: &K,
) -> Option<KeyedForEntry<T, K>> {
    let queue = map.get_mut(key)?;
    let entry = queue.pop_front();
    if queue.is_empty() {
        map.remove(key);
    }
    entry
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn reconcile_for_list<T, K>(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    anchor_id: NodeId,
    st: &mut ForListState<T, K>,
    items: Vec<T>,
    key_fn: &impl Fn(&T) -> K,
    item_mounter: &Rc<impl Fn(&mut ViewTree, Option<NodeId>, Signal<T>) -> Vec<NodeId> + 'static>,
    empty_mounter: Option<&BranchMountFn>,
) where
    T: Clone + 'static,
    K: Eq + Clone + 'static,
{
    if items.is_empty() {
        apply_empty_for_list(tree, parent, anchor_id, st, empty_mounter);
        return;
    }
    clear_empty_for_branch(tree, st);
    let keyed_new: Vec<(K, T)> = items.into_iter().map(|it| (key_fn(&it), it)).collect();
    let mut old_entries: Vec<Option<KeyedForEntry<T, K>>> =
        st.entries.drain(..).map(Some).collect();
    prune_removed_for_entries(tree, &mut old_entries, &keyed_new);
    let mut next_entries = Vec::with_capacity(keyed_new.len());
    for (key, item_val) in keyed_new {
        if let Some(entry) = take_matching_for_entry(&mut old_entries, &key) {
            entry.item_sig.set(item_val);
            next_entries.push(entry);
        } else {
            next_entries.push(mount_single_for_entry(
                tree,
                parent,
                key,
                item_val,
                item_mounter,
            ));
        }
    }
    dispose_for_entries(tree, old_entries.into_iter().flatten().collect());
    commit_for_entries(tree, parent, anchor_id, next_entries, st);
}

fn commit_for_entries<T: 'static, K>(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    anchor_id: NodeId,
    next_entries: Vec<KeyedForEntry<T, K>>,
    st: &mut ForListState<T, K>,
) {
    let ordered_ids: Vec<NodeId> = next_entries
        .iter()
        .flat_map(|e| e.nodes.iter().copied())
        .collect();
    let scopes: Vec<Scope> = next_entries.iter().map(|e| e.scope).collect();
    set_anchor_owned_scopes(tree, anchor_id, scopes);
    tree.place_nodes_before_anchor(parent, anchor_id, &ordered_ids);
    st.entries = next_entries;
    tree.notify_children_selector_mutation(parent);
}

fn clear_empty_for_branch<T, K>(tree: &mut ViewTree, st: &mut ForListState<T, K>) {
    if let Some(escope) = st.empty_scope.take() {
        for nid in std::mem::take(&mut st.empty_nodes) {
            tree.unmount(nid);
        }
        escope.dispose();
    }
}

fn prune_removed_for_entries<T: 'static, K: Eq>(
    tree: &mut ViewTree,
    old_entries: &mut [Option<KeyedForEntry<T, K>>],
    keyed_new: &[(K, T)],
) {
    for slot in old_entries {
        if slot
            .as_ref()
            .is_some_and(|e| !keyed_new.iter().any(|(k, _)| *k == e.key))
        {
            if let Some(removed) = slot.take() {
                dispose_single_for_entry(tree, removed);
            }
        }
    }
}

fn take_matching_for_entry<T: 'static, K: Eq>(
    old_entries: &mut [Option<KeyedForEntry<T, K>>],
    key: &K,
) -> Option<KeyedForEntry<T, K>> {
    old_entries.iter_mut().find_map(|slot| {
        slot.as_ref()
            .is_some_and(|e| &e.key == key)
            .then(|| slot.take())
            .flatten()
    })
}

fn apply_empty_for_list<T: 'static, K>(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    anchor_id: NodeId,
    st: &mut ForListState<T, K>,
    empty_mounter: Option<&BranchMountFn>,
) {
    dispose_for_entries(tree, std::mem::take(&mut st.entries));
    if let Some(empty_fn) = empty_mounter {
        if st.empty_scope.is_none() {
            let escope = Scope::new();
            let enodes = escope.run(|| empty_fn(tree, parent));
            tree.place_nodes_before_anchor(parent, anchor_id, &enodes);
            set_anchor_owned_scopes(tree, anchor_id, vec![escope]);
            st.empty_scope = Some(escope);
            st.empty_nodes = enodes;
        }
    } else {
        set_anchor_owned_scopes(tree, anchor_id, Vec::new());
        tree.place_nodes_before_anchor(parent, anchor_id, &[]);
    }
    tree.notify_children_selector_mutation(parent);
}

fn mount_single_for_entry<T: Clone + 'static, K>(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    key: K,
    item_val: T,
    item_mounter: &Rc<impl Fn(&mut ViewTree, Option<NodeId>, Signal<T>) -> Vec<NodeId> + 'static>,
) -> KeyedForEntry<T, K> {
    let iscope = Scope::new();
    let mounter = item_mounter.clone();
    let (item_sig, nodes) = iscope.run(|| {
        let sig = Signal::new(item_val);
        let mounted = mounter(tree, parent, sig);
        (sig, mounted)
    });
    KeyedForEntry {
        key,
        scope: iscope,
        item_sig,
        nodes,
    }
}

fn dispose_single_for_entry<T: 'static, K>(tree: &mut ViewTree, entry: KeyedForEntry<T, K>) {
    for nid in entry.nodes {
        tree.unmount(nid);
    }
    entry.scope.dispose();
}

fn dispose_for_entries<T: 'static, K>(tree: &mut ViewTree, entries: Vec<KeyedForEntry<T, K>>) {
    for entry in entries {
        dispose_single_for_entry(tree, entry);
    }
}
