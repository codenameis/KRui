//! Keyed `<for>` + `<empty>` reconciliation with zero-clone slice fast-paths for `ViewTree`.

use crate::view_tree::dom::dom_store::remove_flattened_nodes;
use crate::view_tree::node::ElementNode;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_signals::{Effect, Scope, Signal, untracked};
use krui_ui_reactive::for_reconcile::{
    AnchorTarget, ForListState, ForMounters, ForReconcileHost, SlicedForPlan,
    apply_sliced_for_plan, plan_sliced_for_update, reconcile_for_list,
};
use std::cell::RefCell;
use std::hash::Hash;
use std::rc::Rc;

/// Branch mounter closure used by [`ViewTree::mount_for`].
pub type BranchMountFn = Rc<dyn Fn(&mut ViewTree, Option<NodeId>) -> Vec<NodeId>>;

struct ViewTreeReconcileHost<'a>(&'a mut ViewTree);

fn expand_anchor_nodes_recursive(
    inner: &ViewTreeInner,
    nodes: &[NodeId],
    visited: &mut std::collections::HashSet<NodeId>,
    out: &mut Vec<NodeId>,
) {
    for &nid in nodes {
        if !visited.insert(nid) {
            continue;
        }
        let Some(n) = inner.node(nid) else {
            continue;
        };
        if n.is_anchor()
            && let Some(anc) = inner.anchor(nid)
        {
            expand_anchor_nodes_recursive(inner, &anc.mounted_nodes, visited, out);
        }
        out.push(nid);
    }
}

fn set_anchor_owned_scopes(tree: &mut ViewTree, anchor_id: NodeId, scopes: Vec<Scope>) {
    let mut inner = tree.inner.borrow_mut();
    if inner.node(anchor_id).is_some() {
        inner.ensure_anchor(anchor_id).owned_scopes = scopes;
    }
}

fn sync_parent_children_before_anchor(
    inner: &mut ViewTreeInner,
    pid: NodeId,
    anchor_id: NodeId,
    flat_nodes: Vec<NodeId>,
) {
    if inner.node(pid).and_then(|p| p.taffy_node).is_none() {
        return;
    }
    if let Some(pnode) = inner.node_mut(pid) {
        remove_flattened_nodes(&mut pnode.children, &flat_nodes);
        let pos = pnode
            .children
            .iter()
            .position(|&c| c == anchor_id)
            .unwrap_or(pnode.children.len());
        pnode.children.splice(pos..pos, flat_nodes);
    }
    crate::view_tree::layout_modes::sync_container_taffy_children(inner, Some(pid));
    crate::view_tree::layout_modes::sync_root_and_fixed_taffy(inner);
}

fn sync_root_children_before_anchor(
    inner: &mut ViewTreeInner,
    anchor_id: NodeId,
    flat_nodes: Vec<NodeId>,
) {
    inner.dom.splice_roots_before_anchor(anchor_id, flat_nodes);
    crate::view_tree::layout_modes::sync_root_and_fixed_taffy(inner);
}

impl ViewTree {
    /// Allocates a non-layout, non-visual anchor marker node in `parent`.
    pub fn create_anchor_node(&mut self, parent: Option<NodeId>) -> NodeId {
        let mut inner = self.inner.borrow_mut();
        let valid_parent = parent.filter(|&pid| inner.node(pid).is_some());
        let node_id = inner
            .dom
            .alloc_node(|node_id| ElementNode::new_anchor(node_id, valid_parent));
        let _ = inner.ensure_anchor(node_id);

        if let Some(pid) = valid_parent {
            if let Some(pnode) = inner.node_mut(pid) {
                pnode.children.push(node_id);
            }
        } else if parent.is_none() {
            inner.dom.push_root(node_id);
        }
        node_id
    }

    /// Places `ordered_nodes` immediately before `anchor_id` in `parent`'s child list (or root list)
    /// and synchronizes Taffy's layout children in exact sibling order.
    pub fn place_nodes_before_anchor(
        &mut self,
        parent: Option<NodeId>,
        anchor_id: NodeId,
        ordered_nodes: &[NodeId],
    ) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(anchor_id).is_none() {
            return;
        }
        {
            let anchor_data = inner.ensure_anchor(anchor_id);
            anchor_data.mounted_nodes.clear();
            anchor_data.mounted_nodes.extend_from_slice(ordered_nodes);
        }

        let mut flat_nodes = Vec::with_capacity(ordered_nodes.len());
        let mut visited = std::collections::HashSet::with_capacity(ordered_nodes.len() + 1);
        visited.insert(anchor_id);
        expand_anchor_nodes_recursive(&inner, ordered_nodes, &mut visited, &mut flat_nodes);

        if let Some(pid) = parent {
            sync_parent_children_before_anchor(&mut inner, pid, anchor_id, flat_nodes);
            inner.mark_node_structure_dirty(pid);
        } else {
            sync_root_children_before_anchor(&mut inner, anchor_id, flat_nodes);
            inner.mark_dirty();
        }
    }
}

impl ForReconcileHost for ViewTreeReconcileHost<'_> {
    type NodeId = NodeId;
    const TRACKS_OWNED_SCOPES: bool = true;

    fn unmount_entry(&mut self, scope: Option<Scope>, nodes: Vec<Self::NodeId>) {
        self.0.unmount_batch(&nodes);
        if let Some(s) = scope {
            s.dispose();
        }
    }

    fn unmount_entries_batch(&mut self, entries: Vec<(Option<Scope>, Vec<Self::NodeId>)>) {
        let mut all_nodes = Vec::with_capacity(entries.len());
        let mut scopes = Vec::with_capacity(entries.len());
        for (scope, nodes) in entries {
            all_nodes.extend(nodes);
            if let Some(s) = scope {
                scopes.push(s);
            }
        }
        self.0.unmount_batch(&all_nodes);
        for s in scopes {
            s.dispose();
        }
    }

    fn commit_anchor_nodes(
        &mut self,
        target: AnchorTarget<Self::NodeId>,
        ordered_nodes: &[Self::NodeId],
        owned_scopes: Vec<Scope>,
    ) {
        crate::view_tree::flip::capture_flip_first_positions(
            &mut self.0.inner.borrow_mut(),
            ordered_nodes,
        );
        set_anchor_owned_scopes(self.0, target.anchor, owned_scopes);
        self.0
            .place_nodes_before_anchor(target.parent, target.anchor, ordered_nodes);
        self.0.notify_children_selector_mutation(target.parent);
    }

    fn clear_anchor_empty(&mut self, target: AnchorTarget<Self::NodeId>) {
        set_anchor_owned_scopes(self.0, target.anchor, Vec::new());
        self.0
            .place_nodes_before_anchor(target.parent, target.anchor, &[]);
        self.0.notify_children_selector_mutation(target.parent);
    }
}

impl ViewTree {
    /// Mounts a reactive keyed `<for each={item in list} key={item.id}>` list (plus optional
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
            AnchorTarget::new(parent, anchor_id),
            items_fn,
            key_fn,
            item_mounter,
            empty_mounter,
        )
    }

    /// Attaches a reactive keyed `<for>` controller to an existing pre-allocated anchor node.
    pub fn attach_for_to_anchor<T, K>(
        &mut self,
        target: AnchorTarget<NodeId>,
        items_fn: impl Fn() -> Vec<T> + 'static,
        key_fn: impl Fn(&T) -> K + 'static,
        item_mounter: impl Fn(&mut ViewTree, Option<NodeId>, Signal<T>) -> Vec<NodeId> + 'static,
        empty_mounter: Option<BranchMountFn>,
    ) -> NodeId
    where
        T: Clone + 'static,
        K: Eq + Clone + 'static,
    {
        let anchor_id = target.anchor;
        let state = Rc::new(RefCell::new(ForListState::<T, K, NodeId>::new()));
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
                    let mut host = ViewTreeReconcileHost(&mut tree);
                    let mount_item =
                        |h: &mut ViewTreeReconcileHost<'_>, p, sig| item_mounter(h.0, p, sig);
                    let mount_empty = empty_mounter
                        .as_deref()
                        .map(|f| move |h: &mut ViewTreeReconcileHost<'_>, p| f(h.0, p));
                    reconcile_for_list(
                        &mut host,
                        target,
                        &state,
                        items,
                        &key_fn,
                        ForMounters {
                            item: &mount_item,
                            empty: mount_empty.as_ref(),
                        },
                    );
                });
            });
        });

        self.attach_effect(anchor_id, effect);
        anchor_id
    }

    /// Mounts a reactive keyed `<for>` list using slice borrowing and optional `PartialEq` skipping.
    pub fn mount_for_sliced<T, K>(
        &mut self,
        parent: Option<NodeId>,
        with_items: impl Fn(&mut dyn FnMut(&[T])) + 'static,
        key_eq: (
            impl Fn(&T) -> K + 'static,
            impl Fn(&T, &T) -> bool + 'static,
        ),
        item_mounter: impl Fn(&mut ViewTree, Option<NodeId>, Signal<T>) -> Vec<NodeId> + 'static,
        empty_mounter: Option<BranchMountFn>,
    ) -> NodeId
    where
        T: Clone + 'static,
        K: Eq + Hash + Clone + 'static,
    {
        let anchor_id = self.create_anchor_node(parent);
        self.attach_for_sliced_to_anchor(
            AnchorTarget::new(parent, anchor_id),
            with_items,
            key_eq,
            item_mounter,
            empty_mounter,
        )
    }

    /// Attaches a slice-borrowing keyed `<for>` controller to an existing pre-allocated anchor node.
    pub fn attach_for_sliced_to_anchor<T, K>(
        &mut self,
        target: AnchorTarget<NodeId>,
        with_items: impl Fn(&mut dyn FnMut(&[T])) + 'static,
        (key_fn, eq_fn): (
            impl Fn(&T) -> K + 'static,
            impl Fn(&T, &T) -> bool + 'static,
        ),
        item_mounter: impl Fn(&mut ViewTree, Option<NodeId>, Signal<T>) -> Vec<NodeId> + 'static,
        empty_mounter: Option<BranchMountFn>,
    ) -> NodeId
    where
        T: Clone + 'static,
        K: Eq + Hash + Clone + 'static,
    {
        let anchor_id = target.anchor;
        let state = Rc::new(RefCell::new(ForListState::<T, K, NodeId>::new()));
        let item_mounter = Rc::new(item_mounter);
        let parent_scope = Scope::current();
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let mut plan = SlicedForPlan::noop();
            with_items(&mut |items: &[T]| {
                plan =
                    untracked(|| plan_sliced_for_update(&state.borrow(), items, &key_fn, &eq_fn));
            });
            if plan.is_noop() {
                return;
            }
            untracked(|| {
                parent_scope.run(|| {
                    let Some(inner_rc) = tree_weak.upgrade() else {
                        return;
                    };
                    let mut tree = ViewTree { inner: inner_rc };
                    let mut host = ViewTreeReconcileHost(&mut tree);
                    let mount_item =
                        |h: &mut ViewTreeReconcileHost<'_>, p, sig| item_mounter(h.0, p, sig);
                    let mount_empty = empty_mounter
                        .as_deref()
                        .map(|f| move |h: &mut ViewTreeReconcileHost<'_>, p| f(h.0, p));
                    krui_signals::batch(|| {
                        apply_sliced_for_plan(
                            &mut host,
                            target,
                            &state,
                            plan,
                            &eq_fn,
                            ForMounters {
                                item: &mount_item,
                                empty: mount_empty.as_ref(),
                            },
                        );
                    });
                });
            });
        });

        self.attach_effect(anchor_id, effect);
        anchor_id
    }
}
