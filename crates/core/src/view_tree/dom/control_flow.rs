//! Reactive `<if>`/`<else-if>`/`<else>` control-flow mounters and anchor splicing for `ViewTree`.
//!
//! Neither `<if>` nor `<for>` creates a Taffy layout box: they use a lightweight virtual anchor
//! node (`is_anchor() == true`, `taffy_node == None`) inside the parent's `children` list and
//! splice their active child `NodeId`s directly into the parent in exact sibling order.

use crate::view_tree::node::ElementNode;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_signals::{untracked, Effect, Scope};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

/// Branch mounter closure used by [`ViewTree::mount_if`] and [`ViewTree::mount_for`].
pub type BranchMountFn = Rc<dyn Fn(&mut ViewTree, Option<NodeId>) -> Vec<NodeId>>;

struct IfBranchState {
    active_branch: Option<usize>,
    active_scope: Option<Scope>,
    active_nodes: Vec<NodeId>,
    initialized: bool,
}

impl Drop for IfBranchState {
    fn drop(&mut self) {
        if let Some(scope) = self.active_scope.take() {
            scope.dispose();
        }
    }
}

impl ViewTree {
    /// Allocates a non-layout, non-visual anchor marker node in `parent` (used to preserve sibling
    /// insertion order for `<if>` and `<for>` blocks without creating a wrapper layout box).
    pub fn create_anchor_node(&mut self, parent: Option<NodeId>) -> NodeId {
        let mut inner = self.inner.borrow_mut();
        let (slot_idx, generation) = inner.allocate_slot();
        let node_id = NodeId::new(slot_idx, generation);
        let retained = ElementNode::new_anchor(node_id, parent);

        if (slot_idx as usize) < inner.nodes.len() {
            inner.nodes[slot_idx as usize] = retained;
        } else {
            inner.nodes.push(retained);
        }
        let _ = inner.ensure_anchor(node_id);

        if let Some(pid) = parent {
            if let Some(pnode) = inner.node_mut(pid) {
                pnode.children.push(node_id);
            }
        } else {
            inner.roots.push(node_id);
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
        expand_anchor_nodes_recursive(&inner, ordered_nodes, &mut flat_nodes);

        if let Some(pid) = parent {
            sync_parent_children_before_anchor(&mut inner, pid, anchor_id, flat_nodes);
            inner.mark_node_structure_dirty(pid);
        } else {
            sync_root_children_before_anchor(&mut inner, anchor_id, flat_nodes);
            inner.mark_dirty();
        }
    }

    /// Mounts a reactive `<if>` / `<else-if>` / `<else>` block directly into `parent` without
    /// creating a wrapper layout box.
    pub fn mount_if(
        &mut self,
        parent: Option<NodeId>,
        branch_selector: impl Fn() -> Option<usize> + 'static,
        branch_mounters: Vec<BranchMountFn>,
    ) -> NodeId {
        let anchor_id = self.create_anchor_node(parent);
        self.attach_if_to_anchor(parent, anchor_id, branch_selector, branch_mounters)
    }

    /// Attaches a reactive `<if>`/`<else-if>`/`<else>` controller to an existing pre-allocated
    /// control-flow anchor node (used by D1 static UI descriptor mounters).
    pub fn attach_if_to_anchor(
        &mut self,
        parent: Option<NodeId>,
        anchor_id: NodeId,
        branch_selector: impl Fn() -> Option<usize> + 'static,
        branch_mounters: Vec<BranchMountFn>,
    ) -> NodeId {
        let state = Rc::new(RefCell::new(IfBranchState {
            active_branch: None,
            active_scope: None,
            active_nodes: Vec::new(),
            initialized: false,
        }));

        let parent_scope = Scope::current();
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let next_branch = branch_selector();
            untracked(|| {
                parent_scope.run(|| {
                    let Some(inner_rc) = tree_weak.upgrade() else {
                        return;
                    };
                    let mut tree = ViewTree { inner: inner_rc };
                    reconcile_if_branch(
                        &mut tree,
                        parent,
                        anchor_id,
                        &mut state.borrow_mut(),
                        next_branch,
                        &branch_mounters,
                    );
                })
            });
        });

        self.inner.borrow_mut().push_effect(anchor_id, effect);
        anchor_id
    }
}

fn expand_anchor_nodes_recursive(inner: &ViewTreeInner, nodes: &[NodeId], out: &mut Vec<NodeId>) {
    for &nid in nodes {
        let Some(n) = inner.node(nid) else {
            continue;
        };
        if n.is_anchor() {
            if let Some(anc) = inner.anchor(nid) {
                expand_anchor_nodes_recursive(inner, &anc.mounted_nodes, out);
            }
        }
        out.push(nid);
    }
}

pub(super) fn set_anchor_owned_scopes(tree: &mut ViewTree, anchor_id: NodeId, scopes: Vec<Scope>) {
    let mut inner = tree.inner.borrow_mut();
    if inner.node(anchor_id).is_some() {
        inner.ensure_anchor(anchor_id).owned_scopes = scopes;
    }
}

fn reconcile_if_branch(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    anchor_id: NodeId,
    st: &mut IfBranchState,
    next_branch: Option<usize>,
    branch_mounters: &[BranchMountFn],
) {
    if st.initialized && st.active_branch == next_branch {
        return;
    }
    st.initialized = true;
    st.active_branch = next_branch;
    let old_scope = st.active_scope.take();
    for old_nid in std::mem::take(&mut st.active_nodes) {
        tree.unmount(old_nid);
    }
    if let Some(scope) = old_scope {
        scope.dispose();
    }
    if let Some(idx) = next_branch.filter(|&i| i < branch_mounters.len()) {
        let mounter = branch_mounters[idx].clone();
        let new_scope = Scope::new();
        let mounted = new_scope.run(|| mounter(tree, parent));
        tree.place_nodes_before_anchor(parent, anchor_id, &mounted);
        set_anchor_owned_scopes(tree, anchor_id, vec![new_scope]);
        st.active_scope = Some(new_scope);
        st.active_nodes = mounted;
    } else {
        set_anchor_owned_scopes(tree, anchor_id, Vec::new());
        tree.place_nodes_before_anchor(parent, anchor_id, &[]);
    }
    tree.notify_children_selector_mutation(parent);
}

fn remove_flattened_nodes(children: &mut Vec<NodeId>, flat_nodes: &[NodeId]) {
    if flat_nodes.len() > 16 {
        let remove_set: HashSet<NodeId> = flat_nodes.iter().copied().collect();
        children.retain(|cid| !remove_set.contains(cid));
    } else {
        children.retain(|cid| !flat_nodes.contains(cid));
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
    remove_flattened_nodes(&mut inner.roots, &flat_nodes);
    let pos = inner
        .roots
        .iter()
        .position(|&c| c == anchor_id)
        .unwrap_or(inner.roots.len());
    inner.roots.splice(pos..pos, flat_nodes);
    crate::view_tree::layout_modes::sync_root_and_fixed_taffy(inner);
}
