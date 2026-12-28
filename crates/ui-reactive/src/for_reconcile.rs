//! Zero-cost generic keyed `<for>` + `<empty>` list reconciliation shared across
//! `krui-core::ViewTree` and `krui-web::WebDomTree`.

mod keyed;

use keyed::{
    apply_empty_for_list, collect_linear_entries, dispose_entries, prune_removed_entries,
    reconcile_keyed_hashed,
};
use krui_signals::{Scope, Signal};
use std::cell::RefCell;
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
            let (my_epoch, sig_updates): (u64, Vec<(Signal<T>, T)>) = {
                let mut st = state.borrow_mut();
                st.epoch = st.epoch.wrapping_add(1);
                let list = updates
                    .into_iter()
                    .filter_map(|(idx, val)| st.entries.get(idx).map(|e| (e.item_sig, val)))
                    .collect();
                (st.epoch, list)
            };
            krui_signals::batch(|| {
                for (sig, val) in sig_updates {
                    if state.borrow().epoch != my_epoch {
                        break;
                    }
                    sig.set(val);
                }
            });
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
    krui_signals::batch(|| {
        for (sig, val) in sig_updates {
            if state.borrow().epoch != my_epoch {
                break;
            }
            sig.set(val);
        }
    });
}
