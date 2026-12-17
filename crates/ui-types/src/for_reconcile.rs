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

/// Paired item-row and optional `<empty>` branch mounters passed to `<for>` reconciliation.
pub struct ForMounters<'a, M: ?Sized, E: ?Sized> {
    /// Mounts DOM nodes for a keyed `<for>` item row.
    pub item: &'a M,
    /// Optional fallback mounter rendered when the item collection is empty.
    pub empty: Option<&'a E>,
}

/// Static-dispatch host contract implemented by UI tree backends (`ViewTree`, `WebDomTree`).
pub trait ForReconcileHost: Sized {
    /// Lightweight generational or numeric node identifier owned by this backend.
    type NodeId: Copy;

    /// Enables collecting `Vec<Scope>` for `commit_anchor_nodes` when the backend tracks
    /// anchor-owned child scopes separately (such as `ViewTree` unmount traversal).
    const TRACKS_OWNED_SCOPES: bool = false;

    /// Unmounts a row or `<empty>` branch in backend-specific teardown order.
    fn unmount_entry(&mut self, scope: Option<Scope>, nodes: Vec<Self::NodeId>);

    /// Batch-unmounts multiple removed rows in one structural pass before disposing their scopes.
    fn unmount_entries_batch(&mut self, entries: Vec<(Option<Scope>, Vec<Self::NodeId>)>) {
        for (scope, nodes) in entries {
            self.unmount_entry(scope, nodes);
        }
    }

    /// Places `ordered_nodes` before `target.anchor` and synchronizes backend metadata.
    fn commit_anchor_nodes(
        &mut self,
        target: AnchorTarget<Self::NodeId>,
        ordered_nodes: &[Self::NodeId],
        owned_scopes: Vec<Scope>,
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
    epoch: u64,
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
            epoch: 0,
            entries: Vec::new(),
            empty_scope: None,
            empty_nodes: Vec::new(),
        }
    }

    /// Drains all tracked scopes and node lists and invalidates any in-flight reconcile so anchor
    /// cleanup can dispose scopes safely outside any active `RefCell` borrow.
    pub fn take_scopes_for_dispose(&mut self) -> Vec<Scope> {
        self.epoch = self.epoch.wrapping_add(1);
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
        self.epoch = self.epoch.wrapping_add(1);
        self.empty_nodes.clear();
        for entry in self.entries.drain(..) {
            entry.scope.dispose();
        }
        if let Some(escope) = self.empty_scope.take() {
            escope.dispose();
        }
    }
}

enum SlicedForPlanKind<T, K> {
    NoOp,
    Empty,
    SameOrder(Vec<(usize, T)>),
    Full(Vec<(K, T)>),
}

/// Opaque pre-planned delta computed under a borrowed item slice without cloning unchanged rows.
pub struct SlicedForPlan<T, K>(SlicedForPlanKind<T, K>);

impl<T, K> SlicedForPlan<T, K> {
    /// Returns an unexecuted no-op placeholder plan.
    #[must_use]
    pub const fn noop() -> Self {
        Self(SlicedForPlanKind::NoOp)
    }

    /// Returns `true` when neither keys nor item values require reconciliation.
    #[must_use]
    pub const fn is_noop(&self) -> bool {
        matches!(self.0, SlicedForPlanKind::NoOp)
    }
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
    K: Eq,
{
    if items.is_empty() {
        let kind = if st.entries.is_empty() && st.empty_scope.is_some() {
            SlicedForPlanKind::NoOp
        } else {
            SlicedForPlanKind::Empty
        };
        return SlicedForPlan(kind);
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
        let kind = if updates.is_empty() {
            SlicedForPlanKind::NoOp
        } else {
            SlicedForPlanKind::SameOrder(updates)
        };
        return SlicedForPlan(kind);
    }
    SlicedForPlan(SlicedForPlanKind::Full(
        items.iter().map(|it| (key_fn(it), it.clone())).collect(),
    ))
}

/// Executes a pre-computed [`SlicedForPlan`], preserving fast-paths and releasing `RefCell`
/// borrows before invoking backend hooks or signal writes.
pub fn apply_sliced_for_plan<H, T, K, M, E>(
    host: &mut H,
    target: AnchorTarget<H::NodeId>,
    state: &RefCell<ForListState<T, K, H::NodeId>>,
    plan: SlicedForPlan<T, K>,
    eq_fn: &impl Fn(&T, &T) -> bool,
    mounters: ForMounters<'_, M, E>,
) where
    H: ForReconcileHost,
    T: 'static,
    K: Eq + Hash + Clone,
    M: Fn(&mut H, Option<H::NodeId>, Signal<T>) -> Vec<H::NodeId> + ?Sized,
    E: Fn(&mut H, Option<H::NodeId>) -> Vec<H::NodeId> + ?Sized,
{
    match plan.0 {
        SlicedForPlanKind::NoOp => {}
        SlicedForPlanKind::Empty => {
            apply_empty_for_list(host, target, state, mounters.empty);
        }
        SlicedForPlanKind::SameOrder(updates) => {
            let sig_updates: Vec<(Signal<T>, T)> = {
                let st = state.borrow();
                updates
                    .into_iter()
                    .filter_map(|(idx, val)| st.entries.get(idx).map(|e| (e.item_sig, val)))
                    .collect()
            };
            for (sig, val) in sig_updates {
                sig.set(val);
            }
        }
        SlicedForPlanKind::Full(keyed_new) => {
            let (my_epoch, old_entries, old_empty_scope, old_empty_nodes) =
                take_state_for_full_update(state);
            unmount_optional_branch(host, old_empty_scope, old_empty_nodes);
            if state.borrow().epoch != my_epoch {
                dispose_entries(host, old_entries);
                return;
            }
            let (next_entries, leftovers, sig_updates) = reconcile_keyed_hashed(
                host,
                target.parent,
                old_entries,
                keyed_new,
                eq_fn,
                mounters.item,
            );
            dispose_entries(host, leftovers);
            commit_entries_and_flush_signals(
                host,
                target,
                state,
                my_epoch,
                next_entries,
                sig_updates,
            );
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
    mounters: ForMounters<'_, M, E>,
) where
    H: ForReconcileHost,
    T: 'static,
    K: Eq,
    M: Fn(&mut H, Option<H::NodeId>, Signal<T>) -> Vec<H::NodeId> + ?Sized,
    E: Fn(&mut H, Option<H::NodeId>) -> Vec<H::NodeId> + ?Sized,
{
    if items.is_empty() {
        apply_empty_for_list(host, target, state, mounters.empty);
        return;
    }
    let (my_epoch, old_entries, old_empty_scope, old_empty_nodes) =
        take_state_for_full_update(state);
    unmount_optional_branch(host, old_empty_scope, old_empty_nodes);
    if state.borrow().epoch != my_epoch {
        dispose_entries(host, old_entries);
        return;
    }
    let keyed_new: Vec<(K, T)> = items.into_iter().map(|it| (key_fn(&it), it)).collect();
    let mut old_slots: Vec<Option<KeyedForEntry<T, K, H::NodeId>>> =
        old_entries.into_iter().map(Some).collect();
    prune_removed_entries(host, &mut old_slots, &keyed_new);
    if state.borrow().epoch != my_epoch {
        dispose_entries(host, old_slots.into_iter().flatten());
        return;
    }
    let (next_entries, sig_updates) = collect_linear_entries(
        host,
        target.parent,
        &mut old_slots,
        keyed_new,
        mounters.item,
    );
    dispose_entries(host, old_slots.into_iter().flatten());
    commit_entries_and_flush_signals(host, target, state, my_epoch, next_entries, sig_updates);
}

type TakenForState<T, K, N> = (u64, Vec<KeyedForEntry<T, K, N>>, Option<Scope>, Vec<N>);

fn take_state_for_full_update<T: 'static, K, N>(
    state: &RefCell<ForListState<T, K, N>>,
) -> TakenForState<T, K, N> {
    let mut st = state.borrow_mut();
    st.epoch = st.epoch.wrapping_add(1);
    (
        st.epoch,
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

fn collect_owned_scopes<H: ForReconcileHost, T: 'static, K>(
    entries: &[KeyedForEntry<T, K, H::NodeId>],
) -> Vec<Scope> {
    if !H::TRACKS_OWNED_SCOPES {
        return Vec::new();
    }
    let mut scopes = Vec::with_capacity(entries.len());
    scopes.extend(entries.iter().map(|e| e.scope));
    scopes
}

fn commit_entries_and_flush_signals<H: ForReconcileHost, T: 'static, K>(
    host: &mut H,
    target: AnchorTarget<H::NodeId>,
    state: &RefCell<ForListState<T, K, H::NodeId>>,
    my_epoch: u64,
    next_entries: Vec<KeyedForEntry<T, K, H::NodeId>>,
    sig_updates: Vec<(Signal<T>, T)>,
) {
    if state.borrow().epoch != my_epoch {
        dispose_entries(host, next_entries);
        return;
    }
    let total_nodes: usize = next_entries.iter().map(|e| e.nodes.len()).sum();
    let mut ordered_ids = Vec::with_capacity(total_nodes);
    for entry in &next_entries {
        ordered_ids.extend_from_slice(&entry.nodes);
    }
    let scopes = collect_owned_scopes::<H, T, K>(&next_entries);
    host.commit_anchor_nodes(target, &ordered_ids, scopes);
    {
        let mut st = state.borrow_mut();
        if st.epoch != my_epoch {
            drop(st);
            dispose_entries(host, next_entries);
            return;
        }
        st.entries = next_entries;
    }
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
    T: 'static,
    K: Eq + Hash + Clone,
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
    T: 'static,
    K: Eq,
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
    let mut removed = Vec::new();
    for slot in old_slots {
        let should_prune = slot
            .as_ref()
            .is_some_and(|e| !keyed_new.iter().any(|(k, _)| *k == e.key));
        if should_prune {
            if let Some(entry) = slot.take() {
                removed.push((Some(entry.scope), entry.nodes));
            }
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

fn mount_single_entry<H, T, K, M>(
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

fn dispose_entries<H: ForReconcileHost, T: 'static, K>(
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
