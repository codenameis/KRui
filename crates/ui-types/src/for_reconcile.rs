//! Zero-cost generic keyed `<for>` + `<empty>` list reconciliation shared across
//! `krui-core::ViewTree` and `krui-web::WebDomTree`.

use krui_signals::{Scope, Signal};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;

/// Anchor insertion target identifying the optional parent container and trailing marker node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnchorTarget<N> {
    /// Enclosing parent container node, or `None` when mounted at tree root level.
    pub parent: Option<N>,
    /// Comment/marker anchor node immediately after all mounted items.
    pub anchor: N,
}

impl<N> AnchorTarget<N> {
    /// Creates an [`AnchorTarget`] pairing `parent` with marker `anchor`.
    #[must_use]
    pub const fn new(parent: Option<N>, anchor: N) -> Self {
        Self { parent, anchor }
    }
}

/// Static-dispatch host contract implemented by UI tree backends (`ViewTree`, `WebDomTree`).
pub trait ForReconcileHost: Sized {
    /// Lightweight generational or numeric node identifier owned by this backend.
    type NodeId: Copy + Eq + 'static;

    /// Unmounts a row or `<empty>` branch in backend-specific teardown order.
    fn unmount_entry(&mut self, scope: Option<Scope>, nodes: Vec<Self::NodeId>);

    /// Places `ordered_nodes` before `target.anchor` and synchronizes backend metadata.
    fn commit_anchor_nodes(
        &mut self,
        target: AnchorTarget<Self::NodeId>,
        ordered_nodes: &[Self::NodeId],
        owned_scopes: &[Scope],
    );

    /// Clears mounted children when the list becomes empty without an `<empty>` branch.
    fn clear_anchor_empty(&mut self, target: AnchorTarget<Self::NodeId>);
}

struct KeyedForEntry<T: 'static, K, N> {
    key: K,
    scope: Scope,
    item_sig: Signal<T>,
    nodes: Vec<N>,
}

/// Encapsulated keyed `<for>` row and `<empty>` fallback state stored per anchor.
pub struct ForListState<T: 'static, K, N> {
    entries: Vec<KeyedForEntry<T, K, N>>,
    empty_scope: Option<Scope>,
    empty_nodes: Vec<N>,
}

impl<T: 'static, K, N> Default for ForListState<T, K, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: 'static, K, N> ForListState<T, K, N> {
    /// Creates an empty [`ForListState`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            empty_scope: None,
            empty_nodes: Vec::new(),
        }
    }

    /// Drains all tracked scopes and node lists so anchor cleanup can dispose scopes safely
    /// outside any active `RefCell` borrow.
    pub fn take_scopes_for_dispose(&mut self) -> Vec<Scope> {
        self.empty_nodes.clear();
        let mut scopes: Vec<Scope> = self.entries.drain(..).map(|e| e.scope).collect();
        if let Some(escope) = self.empty_scope.take() {
            scopes.push(escope);
        }
        scopes
    }
}

impl<T: 'static, K, N> Drop for ForListState<T, K, N> {
    fn drop(&mut self) {
        for scope in self.take_scopes_for_dispose() {
            scope.dispose();
        }
    }
}

/// Pre-planned delta computed under a borrowed item slice without cloning unchanged rows.
pub enum SlicedForPlan<T, K> {
    /// Neither keys nor item values changed.
    NoOp,
    /// Item slice became empty (transition to `<empty>` fallback or cleared anchor).
    Empty,
    /// Keys match in-order; only changed row signals need updating without DOM/layout churn.
    SameOrder(Vec<(usize, T)>),
    /// Keys were added, removed, or reordered; full keyed diff required.
    Full(Vec<(K, T)>),
}

/// Plans the minimal reconciliation pass while borrowing `items` as a slice.
pub fn plan_sliced_for_update<T, K, N>(
    st: &ForListState<T, K, N>,
    items: &[T],
    key_fn: &impl Fn(&T) -> K,
    eq_fn: &impl Fn(&T, &T) -> bool,
) -> SlicedForPlan<T, K>
where
    T: Clone + 'static,
    K: Eq + Clone,
{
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

/// Executes a pre-computed [`SlicedForPlan`], preserving fast-paths and releasing `RefCell`
/// borrows before invoking backend hooks or signal writes.
pub fn apply_sliced_for_plan<H, T, K, M, E>(
    host: &mut H,
    target: AnchorTarget<H::NodeId>,
    state: &RefCell<ForListState<T, K, H::NodeId>>,
    plan: SlicedForPlan<T, K>,
    eq_fn: &impl Fn(&T, &T) -> bool,
    item_mounter: &M,
    empty_mounter: Option<&E>,
) where
    H: ForReconcileHost,
    T: Clone + 'static,
    K: Eq + Hash + Clone + 'static,
    M: Fn(&mut H, Option<H::NodeId>, Signal<T>) -> Vec<H::NodeId> + ?Sized,
    E: Fn(&mut H, Option<H::NodeId>) -> Vec<H::NodeId> + ?Sized,
{
    match plan {
        SlicedForPlan::NoOp => {}
        SlicedForPlan::Empty => {
            apply_empty_for_list(host, target, state, empty_mounter);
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
            let (old_entries, old_empty_scope, old_empty_nodes) = take_state_for_full_update(state);
            unmount_optional_branch(host, old_empty_scope, old_empty_nodes);
            let (next_entries, leftovers, sig_updates) = reconcile_keyed_hashed(
                host,
                target.parent,
                old_entries,
                keyed_new,
                eq_fn,
                item_mounter,
            );
            dispose_entries(host, leftovers);
            commit_entries_and_flush_signals(host, target, state, next_entries, sig_updates);
        }
    }
}

/// Reconciles an owned `Vec<T>` `<for>` list (non-hashed `K: Eq` fallback) against `state`.
pub fn reconcile_for_list<H, T, K, M, E>(
    host: &mut H,
    target: AnchorTarget<H::NodeId>,
    state: &RefCell<ForListState<T, K, H::NodeId>>,
    items: Vec<T>,
    key_fn: &impl Fn(&T) -> K,
    item_mounter: &M,
    empty_mounter: Option<&E>,
) where
    H: ForReconcileHost,
    T: Clone + 'static,
    K: Eq + Clone + 'static,
    M: Fn(&mut H, Option<H::NodeId>, Signal<T>) -> Vec<H::NodeId> + ?Sized,
    E: Fn(&mut H, Option<H::NodeId>) -> Vec<H::NodeId> + ?Sized,
{
    if items.is_empty() {
        apply_empty_for_list(host, target, state, empty_mounter);
        return;
    }
    let (old_entries, old_empty_scope, old_empty_nodes) = take_state_for_full_update(state);
    unmount_optional_branch(host, old_empty_scope, old_empty_nodes);
    let keyed_new: Vec<(K, T)> = items.into_iter().map(|it| (key_fn(&it), it)).collect();
    let mut old_slots: Vec<Option<KeyedForEntry<T, K, H::NodeId>>> =
        old_entries.into_iter().map(Some).collect();
    prune_removed_entries(host, &mut old_slots, &keyed_new);
    let (next_entries, sig_updates) =
        collect_linear_entries(host, target.parent, &mut old_slots, keyed_new, item_mounter);
    dispose_entries(host, old_slots.into_iter().flatten());
    commit_entries_and_flush_signals(host, target, state, next_entries, sig_updates);
}

type TakenForState<T, K, N> = (Vec<KeyedForEntry<T, K, N>>, Option<Scope>, Vec<N>);

fn take_state_for_full_update<T: 'static, K, N>(
    state: &RefCell<ForListState<T, K, N>>,
) -> TakenForState<T, K, N> {
    let mut st = state.borrow_mut();
    (
        std::mem::take(&mut st.entries),
        st.empty_scope.take(),
        std::mem::take(&mut st.empty_nodes),
    )
}

fn unmount_optional_branch<H: ForReconcileHost>(
    host: &mut H,
    scope: Option<Scope>,
    nodes: Vec<H::NodeId>,
) {
    if scope.is_some() || !nodes.is_empty() {
        host.unmount_entry(scope, nodes);
    }
}

fn commit_entries_and_flush_signals<H: ForReconcileHost, T: 'static, K>(
    host: &mut H,
    target: AnchorTarget<H::NodeId>,
    state: &RefCell<ForListState<T, K, H::NodeId>>,
    next_entries: Vec<KeyedForEntry<T, K, H::NodeId>>,
    sig_updates: Vec<(Signal<T>, T)>,
) {
    let ordered_ids: Vec<H::NodeId> = next_entries
        .iter()
        .flat_map(|e| e.nodes.iter().copied())
        .collect();
    let scopes: Vec<Scope> = next_entries.iter().map(|e| e.scope).collect();
    host.commit_anchor_nodes(target, &ordered_ids, &scopes);
    state.borrow_mut().entries = next_entries;
    for (sig, val) in sig_updates {
        sig.set(val);
    }
}

type HashedReconcileOut<T, K, N> = (
    Vec<KeyedForEntry<T, K, N>>,
    Vec<KeyedForEntry<T, K, N>>,
    Vec<(Signal<T>, T)>,
);

fn reconcile_keyed_hashed<H, T, K, M>(
    host: &mut H,
    parent: Option<H::NodeId>,
    old_entries: Vec<KeyedForEntry<T, K, H::NodeId>>,
    keyed_new: Vec<(K, T)>,
    eq_fn: &impl Fn(&T, &T) -> bool,
    item_mounter: &M,
) -> HashedReconcileOut<T, K, H::NodeId>
where
    H: ForReconcileHost,
    T: Clone + 'static,
    K: Eq + Hash + Clone + 'static,
    M: Fn(&mut H, Option<H::NodeId>, Signal<T>) -> Vec<H::NodeId> + ?Sized,
{
    let mut old_map: HashMap<K, VecDeque<KeyedForEntry<T, K, H::NodeId>>> =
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
            next_entries.push(mount_single_entry(
                host,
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

fn pop_hashed_entry<T: 'static, K: Eq + Hash, N>(
    map: &mut HashMap<K, VecDeque<KeyedForEntry<T, K, N>>>,
    key: &K,
) -> Option<KeyedForEntry<T, K, N>> {
    let queue = map.get_mut(key)?;
    let entry = queue.pop_front();
    if queue.is_empty() {
        map.remove(key);
    }
    entry
}

type CollectedLinearOut<T, K, N> = (Vec<KeyedForEntry<T, K, N>>, Vec<(Signal<T>, T)>);

fn collect_linear_entries<H, T, K, M>(
    host: &mut H,
    parent: Option<H::NodeId>,
    old_slots: &mut [Option<KeyedForEntry<T, K, H::NodeId>>],
    keyed_new: Vec<(K, T)>,
    item_mounter: &M,
) -> CollectedLinearOut<T, K, H::NodeId>
where
    H: ForReconcileHost,
    T: Clone + 'static,
    K: Eq + 'static,
    M: Fn(&mut H, Option<H::NodeId>, Signal<T>) -> Vec<H::NodeId> + ?Sized,
{
    let mut next_entries = Vec::with_capacity(keyed_new.len());
    let mut sig_updates = Vec::new();
    for (key, item_val) in keyed_new {
        if let Some(entry) = take_matching_entry(old_slots, &key) {
            sig_updates.push((entry.item_sig, item_val));
            next_entries.push(entry);
        } else {
            next_entries.push(mount_single_entry(
                host,
                parent,
                key,
                item_val,
                item_mounter,
            ));
        }
    }
    (next_entries, sig_updates)
}

fn prune_removed_entries<H: ForReconcileHost, T: 'static, K: Eq>(
    host: &mut H,
    old_slots: &mut [Option<KeyedForEntry<T, K, H::NodeId>>],
    keyed_new: &[(K, T)],
) {
    for slot in old_slots {
        let should_prune = slot
            .as_ref()
            .is_some_and(|e| !keyed_new.iter().any(|(k, _)| *k == e.key));
        if should_prune {
            if let Some(removed) = slot.take() {
                host.unmount_entry(Some(removed.scope), removed.nodes);
            }
        }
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

fn apply_empty_for_list<H, T, K, E>(
    host: &mut H,
    target: AnchorTarget<H::NodeId>,
    state: &RefCell<ForListState<T, K, H::NodeId>>,
    empty_mounter: Option<&E>,
) where
    H: ForReconcileHost,
    T: 'static,
    E: Fn(&mut H, Option<H::NodeId>) -> Vec<H::NodeId> + ?Sized,
{
    let (old_entries, old_empty_scope, old_empty_nodes, has_empty) = {
        let mut st = state.borrow_mut();
        let old_entries = std::mem::take(&mut st.entries);
        let has_empty = st.empty_scope.is_some();
        let (es, en) = if empty_mounter.is_none() {
            (st.empty_scope.take(), std::mem::take(&mut st.empty_nodes))
        } else {
            (None, Vec::new())
        };
        (old_entries, es, en, has_empty)
    };
    dispose_entries(host, old_entries);
    if let Some(empty_fn) = empty_mounter {
        if !has_empty {
            let escope = Scope::new();
            let enodes = escope.run(|| empty_fn(host, target.parent));
            host.commit_anchor_nodes(target, &enodes, &[escope]);
            let mut st = state.borrow_mut();
            st.empty_scope = Some(escope);
            st.empty_nodes = enodes;
        }
    } else {
        unmount_optional_branch(host, old_empty_scope, old_empty_nodes);
        host.clear_anchor_empty(target);
    }
}

fn mount_single_entry<H, T, K, M>(
    host: &mut H,
    parent: Option<H::NodeId>,
    key: K,
    item_val: T,
    item_mounter: &M,
) -> KeyedForEntry<T, K, H::NodeId>
where
    H: ForReconcileHost,
    T: Clone + 'static,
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

fn dispose_entries<H: ForReconcileHost, T: 'static, K>(
    host: &mut H,
    entries: impl IntoIterator<Item = KeyedForEntry<T, K, H::NodeId>>,
) {
    for entry in entries {
        host.unmount_entry(Some(entry.scope), entry.nodes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_signals::Effect;
    use std::rc::Rc;

    struct ScopeDropGuard(String, Rc<RefCell<Vec<String>>>);
    impl Drop for ScopeDropGuard {
        fn drop(&mut self) {
            self.1.borrow_mut().push(self.0.clone());
        }
    }

    fn log_scope_drop(log: &Rc<RefCell<Vec<String>>>, label: String) {
        let guard = ScopeDropGuard(label, Rc::clone(log));
        let _ = Effect::new(move || {
            let _keep = &guard;
        });
    }

    #[derive(Default)]
    struct MockHost {
        next_id: u32,
        live_nodes: Vec<u32>,
        committed_order: Vec<u32>,
        commit_calls: usize,
        clear_calls: usize,
        disposal_log: Rc<RefCell<Vec<String>>>,
        core_order: bool,
    }

    impl MockHost {
        fn new(core_order: bool) -> Self {
            Self {
                core_order,
                ..Self::default()
            }
        }

        fn alloc(&mut self) -> u32 {
            self.next_id += 1;
            self.live_nodes.push(self.next_id);
            self.next_id
        }
    }

    impl ForReconcileHost for MockHost {
        type NodeId = u32;

        fn unmount_entry(&mut self, scope: Option<Scope>, nodes: Vec<Self::NodeId>) {
            if !self.core_order {
                if let Some(s) = scope {
                    s.dispose();
                }
            }
            for id in &nodes {
                self.live_nodes.retain(|&n| n != *id);
                self.disposal_log.borrow_mut().push(format!("node:{id}"));
            }
            if self.core_order {
                if let Some(s) = scope {
                    s.dispose();
                }
            }
        }

        fn commit_anchor_nodes(
            &mut self,
            _target: AnchorTarget<Self::NodeId>,
            ordered_nodes: &[Self::NodeId],
            _owned_scopes: &[Scope],
        ) {
            self.commit_calls += 1;
            self.committed_order = ordered_nodes.to_vec();
        }

        fn clear_anchor_empty(&mut self, _target: AnchorTarget<Self::NodeId>) {
            self.clear_calls += 1;
            self.committed_order.clear();
        }
    }

    type NoEmpty = fn(&mut MockHost, Option<u32>) -> Vec<u32>;

    fn run_list<T: Clone + 'static, K: Eq + Clone + 'static>(
        h: &mut MockHost,
        st: &RefCell<ForListState<T, K, u32>>,
        items: Vec<T>,
        kf: &impl Fn(&T) -> K,
        mf: &impl Fn(&mut MockHost, Option<u32>, Signal<T>) -> Vec<u32>,
    ) {
        let t = AnchorTarget::new(Some(1), 2);
        reconcile_for_list(h, t, st, items, kf, mf, None::<&NoEmpty>);
    }

    fn run_sliced<T: Clone + PartialEq + 'static, K: Eq + Hash + Clone + 'static>(
        h: &mut MockHost,
        st: &RefCell<ForListState<T, K, u32>>,
        items: &[T],
        kf: &impl Fn(&T) -> K,
        mf: &impl Fn(&mut MockHost, Option<u32>, Signal<T>) -> Vec<u32>,
        ef: Option<&impl Fn(&mut MockHost, Option<u32>) -> Vec<u32>>,
    ) {
        let t = AnchorTarget::new(Some(1), 2);
        let plan = plan_sliced_for_update(&st.borrow(), items, kf, &|a, b| a == b);
        apply_sliced_for_plan(h, t, st, plan, &|a, b| a == b, mf, ef);
    }

    #[test]
    fn duplicate_keys_reuse_entries_in_fifo_order() {
        let mut host = MockHost::new(true);
        let state = RefCell::new(ForListState::<(&'static str, i32), &'static str, u32>::new());
        let mount_row = |h: &mut MockHost, _p: Option<u32>, sig: Signal<(&'static str, i32)>| {
            let nid = h.alloc();
            log_scope_drop(&h.disposal_log, format!("scope:{nid}"));
            let _ = sig.get_untracked();
            vec![nid]
        };

        run_list(
            &mut host,
            &state,
            vec![("dup", 10), ("dup", 20), ("tail", 30)],
            &|it| it.0,
            &mount_row,
        );
        let init = host.committed_order.clone();
        assert_eq!(init.len(), 3);

        // Shrink to one "dup": FIFO reuses first ("dup", 10) node, disposes second.
        run_list(
            &mut host,
            &state,
            vec![("tail", 31), ("dup", 99)],
            &|it| it.0,
            &mount_row,
        );
        assert_eq!(host.committed_order, vec![init[2], init[0]]);
        assert_eq!(
            state.borrow().entries[1].item_sig.get_untracked(),
            ("dup", 99)
        );
        assert!(!host.live_nodes.contains(&init[1]));

        // Hashed sliced path also preserves duplicate-key FIFO order.
        run_sliced(
            &mut host,
            &state,
            &[("dup", 100), ("dup", 200)],
            &|it| it.0,
            &mount_row,
            None::<&NoEmpty>,
        );
        assert_eq!(host.committed_order[0], init[0]);
        assert_ne!(host.committed_order[1], init[0]);
    }

    #[test]
    fn same_order_and_noop_skip_commit_anchor_nodes() {
        let mut host = MockHost::new(false);
        let state = RefCell::new(ForListState::<(i32, i32), i32, u32>::new());
        let mount_row =
            |h: &mut MockHost, _p: Option<u32>, _sig: Signal<(i32, i32)>| vec![h.alloc()];

        let init = [(1, 10), (2, 20)];
        run_sliced(
            &mut host,
            &state,
            &init,
            &|it| it.0,
            &mount_row,
            None::<&NoEmpty>,
        );
        assert_eq!(host.commit_calls, 1);

        let noop = plan_sliced_for_update(&state.borrow(), &init, &|it| it.0, &|a, b| a == b);
        assert!(matches!(noop, SlicedForPlan::NoOp));
        run_sliced(
            &mut host,
            &state,
            &init,
            &|it| it.0,
            &mount_row,
            None::<&NoEmpty>,
        );
        assert_eq!(host.commit_calls, 1);

        let upd = [(1, 10), (2, 25)];
        let same = plan_sliced_for_update(&state.borrow(), &upd, &|it| it.0, &|a, b| a == b);
        assert!(matches!(same, SlicedForPlan::SameOrder(_)));
        run_sliced(
            &mut host,
            &state,
            &upd,
            &|it| it.0,
            &mount_row,
            None::<&NoEmpty>,
        );
        assert_eq!(host.commit_calls, 1);
        assert_eq!(host.clear_calls, 0);
        assert_eq!(state.borrow().entries[1].item_sig.get_untracked(), (2, 25));
    }

    #[test]
    fn empty_branch_roundtrip_mounts_and_disposes_cleanly() {
        let mut host = MockHost::new(true);
        let state = RefCell::new(ForListState::<i32, i32, u32>::new());
        let mount_row = |h: &mut MockHost, _p: Option<u32>, _sig: Signal<i32>| vec![h.alloc()];
        let empty_fn = |h: &mut MockHost, _p: Option<u32>| vec![h.alloc()];

        run_sliced(&mut host, &state, &[], &|k| *k, &mount_row, Some(&empty_fn));
        assert_eq!(host.committed_order.len(), 1);
        let empty_id = host.committed_order[0];
        assert!(matches!(
            plan_sliced_for_update(&state.borrow(), &[], &|k| *k, &|a, b| a == b),
            SlicedForPlan::NoOp
        ));
        assert_eq!(host.commit_calls, 1);

        run_sliced(
            &mut host,
            &state,
            &[7],
            &|k| *k,
            &mount_row,
            Some(&empty_fn),
        );
        assert!(!host.live_nodes.contains(&empty_id));
        assert_eq!(host.committed_order.len(), 1);

        // Return to empty without empty mounter: clears cleanly.
        run_sliced(
            &mut host,
            &state,
            &[],
            &|k| *k,
            &mount_row,
            None::<&NoEmpty>,
        );
        assert!(host.live_nodes.is_empty());
        assert_eq!(host.clear_calls, 1);
    }

    #[test]
    fn reentrant_effect_during_signal_update_does_not_borrow_panic() {
        let mut host = MockHost::new(true);
        let state = Rc::new(RefCell::new(ForListState::<(i32, i32), i32, u32>::new()));
        let observed = Rc::new(RefCell::new(Vec::new()));

        let state_ref = Rc::clone(&state);
        let obs_ref = Rc::clone(&observed);
        let mount_row = move |h: &mut MockHost, _p: Option<u32>, sig: Signal<(i32, i32)>| {
            let st_read = Rc::clone(&state_ref);
            let ob = Rc::clone(&obs_ref);
            let _ = Effect::new(move || {
                let val = sig.get();
                let count = st_read.borrow().entries.len();
                ob.borrow_mut().push((val.1, count));
            });
            vec![h.alloc()]
        };

        run_list(&mut host, &state, vec![(1, 10)], &|it| it.0, &mount_row);
        run_list(
            &mut host,
            &state,
            vec![(1, 20), (2, 30)],
            &|it| it.0,
            &mount_row,
        );
        assert_eq!(*observed.borrow(), vec![(10, 0), (30, 0), (20, 2)]);
    }

    #[test]
    fn preserves_distinct_core_and_web_disposal_orders() {
        let run = |core_order: bool| -> Vec<String> {
            let mut host = MockHost::new(core_order);
            let state = RefCell::new(ForListState::<i32, i32, u32>::new());
            let mount_row = |h: &mut MockHost, _p: Option<u32>, _sig: Signal<i32>| {
                let id = h.alloc();
                log_scope_drop(&h.disposal_log, format!("scope:{id}"));
                vec![id]
            };
            run_list(&mut host, &state, vec![1], &|k| *k, &mount_row);
            run_list(&mut host, &state, Vec::new(), &|k| *k, &mount_row);
            let log = host.disposal_log.borrow().clone();
            log
        };

        assert_eq!(run(true), vec!["node:1", "scope:1"]);
        assert_eq!(run(false), vec!["scope:1", "node:1"]);
    }
}
