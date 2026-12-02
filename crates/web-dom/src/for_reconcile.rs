//! Keyed `<for>` + `<empty>` reconciliation with slice-borrowing fast-paths for `WebDomTree`.

use crate::backend::DomNodeId;
use crate::tree::{WebBranchMountFn, WebDomTree};
use krui_signals::{untracked, Effect, Scope, Signal};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::rc::Rc;

impl WebDomTree {
    /// Mounts a standalone `<for>` control-flow anchor under `parent` and attaches keyed list items.
    pub fn mount_for<T, K>(
        &mut self,
        parent: Option<DomNodeId>,
        list_fn: impl Fn() -> Vec<T> + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        body_fn: impl Fn(&mut Self, Option<DomNodeId>, Signal<T>) -> Vec<DomNodeId> + 'static,
        empty_fn: Option<WebBranchMountFn>,
    ) -> DomNodeId
    where
        T: Clone + 'static,
        K: Eq + Clone + 'static,
    {
        let anchor = self.inner.borrow_mut().backend.create_comment("for");
        self.record_created_node(anchor, parent, "#anchor", false, None);
        self.inner.borrow_mut().backend.append_child(parent, anchor);
        self.attach_for_to_anchor(parent, anchor, list_fn, key_fn, body_fn, empty_fn)
    }

    /// Reconciles keyed `<for>` children before `anchor` preserving DOM node identity and focus.
    pub fn attach_for_to_anchor<T, K>(
        &mut self,
        parent: Option<DomNodeId>,
        anchor: DomNodeId,
        list_fn: impl Fn() -> Vec<T> + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        body_fn: impl Fn(&mut Self, Option<DomNodeId>, Signal<T>) -> Vec<DomNodeId> + 'static,
        empty_fn: Option<WebBranchMountFn>,
    ) -> DomNodeId
    where
        T: Clone + 'static,
        K: Eq + Clone + 'static,
    {
        let tree = self.clone();
        let body_rc = Rc::new(body_fn);
        let state: Rc<RefCell<ForState<T, K>>> = Rc::new(RefCell::new(ForState::default()));
        install_for_cleanup(self, anchor, &state);
        let parent_scope = Scope::current();
        let _effect = Effect::new(move || {
            let items = list_fn();
            untracked(|| {
                parent_scope.run(|| {
                    let next_keys: Vec<K> = items.iter().map(&key_fn).collect();
                    let mut tree_mut = tree.clone();
                    reconcile_for_items(
                        &mut tree_mut,
                        parent,
                        anchor,
                        &state,
                        items,
                        next_keys,
                        &body_rc,
                        &empty_fn,
                    );
                });
            });
        });
        anchor
    }

    /// Mounts a slice-borrowing keyed `<for>` list directly under `parent`.
    pub fn mount_for_sliced<T, K>(
        &mut self,
        parent: Option<DomNodeId>,
        with_items: impl Fn(&mut dyn FnMut(&[T])) + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        eq_fn: impl Fn(&T, &T) -> bool + 'static,
        body_fn: impl Fn(&mut Self, Option<DomNodeId>, Signal<T>) -> Vec<DomNodeId> + 'static,
        empty_fn: Option<WebBranchMountFn>,
    ) -> DomNodeId
    where
        T: Clone + 'static,
        K: Eq + Hash + Clone + 'static,
    {
        let anchor = self.inner.borrow_mut().backend.create_comment("for");
        self.record_created_node(anchor, parent, "#anchor", false, None);
        self.inner.borrow_mut().backend.append_child(parent, anchor);
        self.attach_for_sliced_to_anchor(
            parent, anchor, with_items, key_fn, eq_fn, body_fn, empty_fn,
        )
    }

    /// Attaches slice-borrowing keyed `<for>` reconciliation before `anchor`.
    #[expect(
        clippy::too_many_arguments,
        reason = "Public mounter takes explicit closures without intermediate wrapper"
    )]
    pub fn attach_for_sliced_to_anchor<T, K>(
        &mut self,
        parent: Option<DomNodeId>,
        anchor: DomNodeId,
        with_items: impl Fn(&mut dyn FnMut(&[T])) + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        eq_fn: impl Fn(&T, &T) -> bool + 'static,
        body_fn: impl Fn(&mut Self, Option<DomNodeId>, Signal<T>) -> Vec<DomNodeId> + 'static,
        empty_fn: Option<WebBranchMountFn>,
    ) -> DomNodeId
    where
        T: Clone + 'static,
        K: Eq + Hash + Clone + 'static,
    {
        let tree = self.clone();
        let body_rc = Rc::new(body_fn);
        let state: Rc<RefCell<ForState<T, K>>> = Rc::new(RefCell::new(ForState::default()));
        install_for_cleanup(self, anchor, &state);
        let parent_scope = Scope::current();
        let _effect = Effect::new(move || {
            let mut plan = WebSlicedPlan::NoOp;
            with_items(&mut |items: &[T]| {
                plan = untracked(|| plan_web_for_update(&state.borrow(), items, &key_fn, &eq_fn));
            });
            if matches!(plan, WebSlicedPlan::NoOp) {
                return;
            }
            untracked(|| {
                parent_scope.run(|| {
                    let mut tree_mut = tree.clone();
                    krui_signals::batch(|| {
                        apply_web_sliced_plan(
                            &mut tree_mut,
                            parent,
                            anchor,
                            &state,
                            plan,
                            &eq_fn,
                            &body_rc,
                            &empty_fn,
                        );
                    });
                });
            });
        });
        anchor
    }
}

fn install_for_cleanup<T: 'static, K: 'static>(
    tree: &mut WebDomTree,
    anchor: DomNodeId,
    state: &Rc<RefCell<ForState<T, K>>>,
) {
    let cleanup_state = Rc::clone(state);
    tree.set_anchor_cleanup(anchor, move || {
        let (rows, empty_scope) = {
            let mut st = cleanup_state.borrow_mut();
            st.empty_nodes.clear();
            (std::mem::take(&mut st.rows), st.empty_scope.take())
        };
        for row in rows {
            row.scope.dispose();
        }
        if let Some(escope) = empty_scope {
            escope.dispose();
        }
    });
}

struct KeyedRow<T: 'static, K> {
    key: K,
    scope: Scope,
    item_sig: Signal<T>,
    nodes: Vec<DomNodeId>,
}

struct ForState<T: 'static, K> {
    rows: Vec<KeyedRow<T, K>>,
    empty_scope: Option<Scope>,
    empty_nodes: Vec<DomNodeId>,
}

impl<T: 'static, K> Default for ForState<T, K> {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            empty_scope: None,
            empty_nodes: Vec::new(),
        }
    }
}

enum WebSlicedPlan<T, K> {
    NoOp,
    Empty,
    SameOrder(Vec<(usize, T)>),
    Full(Vec<(K, T)>),
}

fn plan_web_for_update<T: Clone + 'static, K: Eq + Clone>(
    st: &ForState<T, K>,
    items: &[T],
    key_fn: &impl Fn(&T) -> K,
    eq_fn: &impl Fn(&T, &T) -> bool,
) -> WebSlicedPlan<T, K> {
    if items.is_empty() {
        return if st.rows.is_empty() && st.empty_scope.is_some() {
            WebSlicedPlan::NoOp
        } else {
            WebSlicedPlan::Empty
        };
    }
    if st.empty_scope.is_none()
        && st.rows.len() == items.len()
        && st.rows.iter().zip(items).all(|(r, it)| r.key == key_fn(it))
    {
        let mut updates = Vec::new();
        for (idx, (row, it)) in st.rows.iter().zip(items).enumerate() {
            let unchanged = row
                .item_sig
                .try_with(|prev| eq_fn(prev, it))
                .unwrap_or(false);
            if !unchanged {
                updates.push((idx, it.clone()));
            }
        }
        return if updates.is_empty() {
            WebSlicedPlan::NoOp
        } else {
            WebSlicedPlan::SameOrder(updates)
        };
    }
    WebSlicedPlan::Full(items.iter().map(|it| (key_fn(it), it.clone())).collect())
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn apply_web_sliced_plan<T, K>(
    tree: &mut WebDomTree,
    parent: Option<DomNodeId>,
    anchor: DomNodeId,
    state: &Rc<RefCell<ForState<T, K>>>,
    plan: WebSlicedPlan<T, K>,
    eq_fn: &impl Fn(&T, &T) -> bool,
    body_rc: &Rc<
        impl Fn(&mut WebDomTree, Option<DomNodeId>, Signal<T>) -> Vec<DomNodeId> + 'static,
    >,
    empty_fn: &Option<WebBranchMountFn>,
) where
    T: Clone + 'static,
    K: Eq + Hash + Clone + 'static,
{
    match plan {
        WebSlicedPlan::NoOp => {}
        WebSlicedPlan::Empty => {
            let (old_rows, old_empty_scope, old_empty_nodes) = {
                let mut st = state.borrow_mut();
                (
                    std::mem::take(&mut st.rows),
                    st.empty_scope.take(),
                    std::mem::take(&mut st.empty_nodes),
                )
            };
            dispose_web_empty_branch(tree, old_empty_scope, old_empty_nodes);
            clear_rows_and_mount_empty(tree, parent, anchor, state, old_rows, empty_fn);
        }
        WebSlicedPlan::SameOrder(updates) => {
            let sigs: Vec<Signal<T>> = {
                let st = state.borrow();
                updates
                    .iter()
                    .filter_map(|(idx, _)| st.rows.get(*idx).map(|r| r.item_sig))
                    .collect()
            };
            for (sig, (_, val)) in sigs.into_iter().zip(updates) {
                sig.set(val);
            }
        }
        WebSlicedPlan::Full(keyed_new) => {
            let (old_rows, old_empty_scope, old_empty_nodes) = {
                let mut st = state.borrow_mut();
                (
                    std::mem::take(&mut st.rows),
                    st.empty_scope.take(),
                    std::mem::take(&mut st.empty_nodes),
                )
            };
            dispose_web_empty_branch(tree, old_empty_scope, old_empty_nodes);
            reconcile_web_full_hashed(
                tree, parent, anchor, state, old_rows, keyed_new, eq_fn, body_rc,
            );
        }
    }
}

fn dispose_web_empty_branch(
    tree: &mut WebDomTree,
    empty_scope: Option<Scope>,
    empty_nodes: Vec<DomNodeId>,
) {
    if let Some(es) = empty_scope {
        es.dispose();
    }
    for eid in empty_nodes {
        tree.remove_subtree(eid);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn reconcile_web_full_hashed<T, K>(
    tree: &mut WebDomTree,
    parent: Option<DomNodeId>,
    anchor: DomNodeId,
    state: &Rc<RefCell<ForState<T, K>>>,
    old_rows: Vec<KeyedRow<T, K>>,
    keyed_new: Vec<(K, T)>,
    eq_fn: &impl Fn(&T, &T) -> bool,
    body_rc: &Rc<
        impl Fn(&mut WebDomTree, Option<DomNodeId>, Signal<T>) -> Vec<DomNodeId> + 'static,
    >,
) where
    T: Clone + 'static,
    K: Eq + Hash + Clone + 'static,
{
    let mut old_map: HashMap<K, VecDeque<KeyedRow<T, K>>> = HashMap::with_capacity(old_rows.len());
    for row in old_rows {
        old_map.entry(row.key.clone()).or_default().push_back(row);
    }
    let mut next_rows = Vec::with_capacity(keyed_new.len());
    let mut direct_nodes = Vec::new();
    let mut sig_updates = Vec::new();
    for (key, item) in keyed_new {
        let row = if let Some(existing) = pop_web_hashed_row(&mut old_map, &key) {
            if !existing
                .item_sig
                .try_with(|prev| eq_fn(prev, &item))
                .unwrap_or(false)
            {
                sig_updates.push((existing.item_sig, item));
            }
            existing
        } else {
            mount_web_row(tree, parent, key, item, body_rc)
        };
        direct_nodes.extend_from_slice(&row.nodes);
        next_rows.push(row);
    }
    for leftover in old_map.into_values().flatten() {
        leftover.scope.dispose();
        for nid in leftover.nodes {
            tree.remove_subtree(nid);
        }
    }
    tree.place_nodes_before_anchor(parent, anchor, &direct_nodes);
    state.borrow_mut().rows = next_rows;
    for (sig, val) in sig_updates {
        sig.set(val);
    }
}

fn pop_web_hashed_row<T: 'static, K: Eq + Hash>(
    map: &mut HashMap<K, VecDeque<KeyedRow<T, K>>>,
    key: &K,
) -> Option<KeyedRow<T, K>> {
    let q = map.get_mut(key)?;
    let row = q.pop_front();
    if q.is_empty() {
        map.remove(key);
    }
    row
}

fn mount_web_row<T: Clone + 'static, K>(
    tree: &mut WebDomTree,
    parent: Option<DomNodeId>,
    key: K,
    item: T,
    body_rc: &Rc<
        impl Fn(&mut WebDomTree, Option<DomNodeId>, Signal<T>) -> Vec<DomNodeId> + 'static,
    >,
) -> KeyedRow<T, K> {
    let scope = Scope::new();
    let (item_sig, nodes) = scope.run(|| {
        let sig = Signal::new(item);
        let mounted = body_rc(tree, parent, sig);
        (sig, mounted)
    });
    KeyedRow {
        key,
        scope,
        item_sig,
        nodes,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn reconcile_for_items<T, K>(
    tree: &mut WebDomTree,
    parent: Option<DomNodeId>,
    anchor: DomNodeId,
    state: &Rc<RefCell<ForState<T, K>>>,
    items: Vec<T>,
    next_keys: Vec<K>,
    body_rc: &Rc<
        impl Fn(&mut WebDomTree, Option<DomNodeId>, Signal<T>) -> Vec<DomNodeId> + 'static,
    >,
    empty_fn: &Option<WebBranchMountFn>,
) where
    T: Clone + 'static,
    K: Eq + Clone + 'static,
{
    let (mut old_rows, old_empty_scope, old_empty_nodes) = {
        let mut st = state.borrow_mut();
        (
            std::mem::take(&mut st.rows),
            st.empty_scope.take(),
            std::mem::take(&mut st.empty_nodes),
        )
    };
    dispose_web_empty_branch(tree, old_empty_scope, old_empty_nodes);
    if items.is_empty() {
        clear_rows_and_mount_empty(tree, parent, anchor, state, old_rows, empty_fn);
        return;
    }

    let mut next_rows = Vec::with_capacity(items.len());
    let mut direct_nodes = Vec::new();
    for (item, key) in items.into_iter().zip(next_keys) {
        let reused_idx = old_rows.iter().position(|r| r.key == key);
        let row = if let Some(idx) = reused_idx {
            let existing = old_rows.swap_remove(idx);
            existing.item_sig.set(item);
            existing
        } else {
            mount_web_row(tree, parent, key, item, body_rc)
        };
        direct_nodes.extend_from_slice(&row.nodes);
        next_rows.push(row);
    }
    for leftover in old_rows {
        leftover.scope.dispose();
        for nid in leftover.nodes {
            tree.remove_subtree(nid);
        }
    }
    tree.place_nodes_before_anchor(parent, anchor, &direct_nodes);
    state.borrow_mut().rows = next_rows;
}

fn clear_rows_and_mount_empty<T: 'static, K>(
    tree: &mut WebDomTree,
    parent: Option<DomNodeId>,
    anchor: DomNodeId,
    state: &Rc<RefCell<ForState<T, K>>>,
    old_rows: Vec<KeyedRow<T, K>>,
    empty_fn: &Option<WebBranchMountFn>,
) {
    for row in old_rows {
        row.scope.dispose();
        for nid in row.nodes {
            tree.remove_subtree(nid);
        }
    }
    let mut empty_nodes = Vec::new();
    let mut empty_scope = None;
    if let Some(efn) = empty_fn {
        let child_scope = Scope::new();
        let nodes = child_scope.run(|| efn(tree, parent));
        tree.place_nodes_before_anchor(parent, anchor, &nodes);
        empty_nodes = nodes;
        empty_scope = Some(child_scope);
    } else {
        tree.clear_anchor_mounted(anchor);
    }
    let mut st = state.borrow_mut();
    st.empty_scope = empty_scope;
    st.empty_nodes = empty_nodes;
}
