//! Internal DOM mutation, anchor placement, and subtree removal helpers for [`WebDomTree`].

use super::{DomNodeKind, NodeMeta, WebDomTree};
use crate::backend::{DomNodeId, ReconciledDomOrderOp};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnchorOwnership {
    Preserve,
    Detach,
}

fn detach_anchor_owner_locked(
    nodes: &mut HashMap<DomNodeId, NodeMeta>,
    child: DomNodeId,
    new_parent: Option<DomNodeId>,
    new_anchor: Option<DomNodeId>,
) {
    let Some(meta) = nodes.get(&child) else {
        return;
    };
    let Some(owner) = meta.anchor_owner else {
        return;
    };
    if meta.parent == new_parent && new_anchor == Some(owner) {
        return;
    }
    if let Some(om) = nodes.get_mut(&owner) {
        om.anchor_mounted.retain(|&id| id != child);
    }
    if let Some(cm) = nodes.get_mut(&child) {
        cm.anchor_owner = None;
    }
}

pub(crate) fn reconcile_order_op_locked(guard: &mut super::WebDomInner, op: ReconciledDomOrderOp) {
    match op {
        ReconciledDomOrderOp::Append { parent, child } => {
            if !guard.nodes.get(&child).is_some_and(|m| m.parent == parent)
                || parent.is_some_and(|pid| !guard.nodes.contains_key(&pid))
            {
                return;
            }
            if let Some(pid) = parent {
                if let Some(p) = guard.nodes.get_mut(&pid) {
                    p.children.retain(|&c| c != child);
                    p.children.push(child);
                }
            } else {
                guard.roots.retain(|&r| r != child);
                guard.roots.push(child);
            }
        }
        ReconciledDomOrderOp::InsertBefore {
            parent,
            child,
            anchor,
        } => {
            if !guard.nodes.get(&child).is_some_and(|m| m.parent == parent)
                || parent.is_some_and(|pid| !guard.nodes.contains_key(&pid))
            {
                return;
            }
            if let Some(pid) = parent {
                if let Some(p) = guard.nodes.get_mut(&pid) {
                    p.children.retain(|&c| c != child);
                    if let Some(pos) = p.children.iter().position(|&c| c == anchor) {
                        p.children.insert(pos, child);
                    } else {
                        p.children.push(child);
                    }
                }
            } else {
                guard.roots.retain(|&r| r != child);
                if let Some(pos) = guard.roots.iter().position(|&r| r == anchor) {
                    guard.roots.insert(pos, child);
                } else {
                    guard.roots.push(child);
                }
            }
        }
    }
}

pub(crate) fn record_created_node_locked(
    guard: &mut super::WebDomInner,
    id: DomNodeId,
    parent: Option<DomNodeId>,
    kind: DomNodeKind,
    html_id: Option<&str>,
) {
    guard.nodes.insert(
        id,
        NodeMeta {
            parent,
            kind,
            html_id: html_id.map(str::to_string),
            ..NodeMeta::default()
        },
    );
    match parent {
        Some(pid) => {
            if let Some(p) = guard.nodes.get_mut(&pid) {
                p.children.push(id);
            }
        }
        None => guard.roots.push(id),
    }
}

impl WebDomTree {
    pub(crate) fn place_nodes_before_anchor(
        &mut self,
        parent: Option<DomNodeId>,
        anchor: DomNodeId,
        direct_nodes: &[DomNodeId],
    ) {
        let groups: Vec<(DomNodeId, Vec<DomNodeId>)> = {
            let guard = self.inner.borrow();
            if guard.nodes.get(&anchor).is_none_or(|m| m.parent != parent) {
                return;
            }
            let mut visited = std::collections::HashSet::with_capacity(direct_nodes.len());
            let mut out = Vec::with_capacity(direct_nodes.len());
            for &nid in direct_nodes {
                if nid == anchor
                    || !guard.nodes.contains_key(&nid)
                    || is_ancestor_of(&guard.nodes, nid, parent)
                    || is_anchor_ancestor(&guard.nodes, nid, anchor)
                {
                    continue;
                }
                let mut flat = Vec::new();
                expand_anchor_nodes(&guard.nodes, nid, &mut visited, &mut flat);
                if !flat.is_empty() && !flat.contains(&anchor) {
                    out.push((nid, flat));
                }
            }
            out
        };
        let mut inserted_direct = Vec::with_capacity(groups.len());
        for (dn, flat) in groups {
            let mut direct_placed = false;
            for fid in flat {
                let placed = self.insert_node_in_tree_with_ownership(
                    parent,
                    fid,
                    Some(anchor),
                    AnchorOwnership::Preserve,
                );
                if fid == dn && placed {
                    direct_placed = true;
                }
            }
            if direct_placed {
                inserted_direct.push(dn);
            }
        }
        let mut guard = self.inner.borrow_mut();
        if guard.nodes.get(&anchor).is_none_or(|m| m.parent != parent) {
            return;
        }
        inserted_direct.retain(|dn| {
            *dn != anchor
                && guard.nodes.get(dn).is_some_and(|m| m.parent == parent)
                && !is_anchor_ancestor(&guard.nodes, *dn, anchor)
        });
        let old_mounted = guard
            .nodes
            .get_mut(&anchor)
            .map(|m| std::mem::take(&mut m.anchor_mounted))
            .unwrap_or_default();
        for old_id in old_mounted {
            if let Some(om) = guard.nodes.get_mut(&old_id)
                && om.anchor_owner == Some(anchor)
            {
                om.anchor_owner = None;
            }
        }
        for &dn in &inserted_direct {
            let prev_owner = guard.nodes.get(&dn).and_then(|m| m.anchor_owner);
            if let Some(prev) = prev_owner
                && prev != anchor
                && let Some(pm) = guard.nodes.get_mut(&prev)
            {
                pm.anchor_mounted.retain(|&id| id != dn);
            }
            if let Some(dm) = guard.nodes.get_mut(&dn) {
                dm.anchor_owner = Some(anchor);
            }
        }
        if let Some(meta) = guard.nodes.get_mut(&anchor) {
            meta.anchor_mounted = inserted_direct;
        }
    }

    pub(crate) fn insert_node_in_tree(
        &mut self,
        parent: Option<DomNodeId>,
        child: DomNodeId,
        anchor: Option<DomNodeId>,
    ) -> bool {
        self.insert_node_in_tree_with_ownership(parent, child, anchor, AnchorOwnership::Detach)
    }

    fn insert_node_in_tree_with_ownership(
        &mut self,
        parent: Option<DomNodeId>,
        child: DomNodeId,
        anchor: Option<DomNodeId>,
        ownership: AnchorOwnership,
    ) -> bool {
        self.with_inner_unborrowed(|guard| {
            if !guard.nodes.contains_key(&child)
                || parent.is_some_and(|pid| !guard.nodes.contains_key(&pid))
                || anchor.is_some_and(|a| {
                    a == child || guard.nodes.get(&a).is_none_or(|m| m.parent != parent)
                })
                || is_ancestor_of(&guard.nodes, child, parent)
            {
                return false;
            }
            // [Perf Why]: Skip DOM `insertBefore` and `Vec` shifts when `child` is already right before `anchor` (W2).
            if let Some(anc) = anchor
                && guard.nodes.get(&child).is_some_and(|m| m.parent == parent)
            {
                let siblings = match parent {
                    Some(pid) => guard.nodes.get(&pid).map(|p| p.children.as_slice()),
                    None => Some(guard.roots.as_slice()),
                };
                if let Some(sibs) = siblings
                    && let Some(pos) = sibs.iter().position(|&c| c == anc)
                    && pos > 0
                    && sibs[pos - 1] == child
                {
                    if ownership == AnchorOwnership::Detach {
                        detach_anchor_owner_locked(&mut guard.nodes, child, parent, anchor);
                    }
                    return true;
                }
            }
            match anchor {
                Some(anc) => {
                    if !guard.backend.insert_before(parent, child, anc) {
                        return false;
                    }
                }
                None => guard.backend.append_child(parent, child),
            }
            if ownership == AnchorOwnership::Detach {
                detach_anchor_owner_locked(&mut guard.nodes, child, parent, anchor);
            }
            let old_parent = if let Some(meta) = guard.nodes.get_mut(&child) {
                let prev = meta.parent;
                meta.parent = parent;
                prev
            } else {
                return false;
            };
            if old_parent != parent {
                match old_parent {
                    Some(op) => {
                        if let Some(p) = guard.nodes.get_mut(&op) {
                            p.children.retain(|&c| c != child);
                        }
                    }
                    None => guard.roots.retain(|&r| r != child),
                }
            }
            if let Some(pid) = parent {
                if let Some(p) = guard.nodes.get_mut(&pid) {
                    p.children.retain(|&c| c != child);
                    if let Some(pos) = anchor.and_then(|a| p.children.iter().position(|&c| c == a))
                    {
                        p.children.insert(pos, child);
                    } else {
                        p.children.push(child);
                    }
                }
            } else {
                guard.roots.retain(|&r| r != child);
                if let Some(pos) = anchor.and_then(|a| guard.roots.iter().position(|&r| r == a)) {
                    guard.roots.insert(pos, child);
                } else {
                    guard.roots.push(child);
                }
            }
            true
        })
    }

    pub(crate) fn remove_subtree(&mut self, root_id: DomNodeId) {
        self.remove_subtrees_batch(&[root_id]);
    }

    pub(crate) fn remove_subtrees_batch(&mut self, root_ids: &[DomNodeId]) {
        if root_ids.is_empty() {
            return;
        }
        let removed = {
            let mut guard = self.inner.borrow_mut();
            let removed = collect_removed_subtrees(&guard.nodes, root_ids);
            for pid in &removed.parent_ids {
                if let Some(p) = guard.nodes.get_mut(pid) {
                    p.children.retain(|c| !removed.visited.contains(c));
                }
            }
            if removed.root_dirty {
                guard.roots.retain(|r| !removed.visited.contains(r));
            }
            for &nid in &removed.order {
                if let Some(meta) = guard.nodes.remove(&nid) {
                    if let Some(owner) = meta.anchor_owner
                        && !removed.visited.contains(&owner)
                        && let Some(om) = guard.nodes.get_mut(&owner)
                    {
                        om.anchor_mounted.retain(|&id| id != nid);
                    }
                    meta.alive.set(false);
                }
            }
            removed
        };
        self.run_backend_unborrowed(|backend| {
            for &nid in removed.order.iter().rev() {
                backend.clear_node_listeners(nid);
            }
            for &nid in &removed.order {
                if removed.detach_roots.contains(&nid) {
                    backend.remove_node(nid);
                }
            }
            for &nid in removed.order.iter().rev() {
                if !removed.detach_roots.contains(&nid) {
                    backend.remove_node_detached(nid);
                }
            }
        });
    }
}

fn is_anchor_ancestor(
    nodes: &HashMap<DomNodeId, NodeMeta>,
    candidate_anc: DomNodeId,
    start_anchor: DomNodeId,
) -> bool {
    let mut cur = Some(start_anchor);
    for _ in 0..=nodes.len() {
        let Some(nid) = cur else {
            return false;
        };
        if nid == candidate_anc {
            return true;
        }
        cur = nodes.get(&nid).and_then(|m| m.anchor_owner);
    }
    false
}

fn is_ancestor_of(
    nodes: &HashMap<DomNodeId, NodeMeta>,
    anc: DomNodeId,
    start: Option<DomNodeId>,
) -> bool {
    let mut cur = start;
    for _ in 0..=nodes.len() {
        let Some(nid) = cur else {
            return false;
        };
        if nid == anc {
            return true;
        }
        cur = nodes.get(&nid).and_then(|m| m.parent);
    }
    false
}

fn expand_anchor_nodes(
    nodes: &HashMap<DomNodeId, NodeMeta>,
    id: DomNodeId,
    visited: &mut std::collections::HashSet<DomNodeId>,
    out: &mut Vec<DomNodeId>,
) {
    if !visited.insert(id) {
        return;
    }
    if let Some(meta) = nodes.get(&id) {
        for &mounted_child in &meta.anchor_mounted {
            expand_anchor_nodes(nodes, mounted_child, visited, out);
        }
    }
    out.push(id);
}

struct RemovedSubtrees {
    visited: std::collections::HashSet<DomNodeId>,
    order: Vec<DomNodeId>,
    root_dirty: bool,
    parent_ids: std::collections::HashSet<DomNodeId>,
    detach_roots: std::collections::HashSet<DomNodeId>,
}

fn collect_removed_subtrees(
    nodes: &HashMap<DomNodeId, NodeMeta>,
    root_ids: &[DomNodeId],
) -> RemovedSubtrees {
    let mut order = Vec::with_capacity(root_ids.len());
    let mut visited = std::collections::HashSet::with_capacity(root_ids.len());
    let mut parent_ids = std::collections::HashSet::new();
    let mut detach_roots = std::collections::HashSet::new();
    let mut root_dirty = false;
    for &rid in root_ids {
        collect_subtree_ids(nodes, rid, &mut visited, &mut order);
    }
    for &nid in &order {
        match nodes.get(&nid).and_then(|m| m.parent) {
            Some(pid) => {
                parent_ids.insert(pid);
                if !visited.contains(&pid) {
                    detach_roots.insert(nid);
                }
            }
            None => {
                root_dirty = true;
                detach_roots.insert(nid);
            }
        }
    }
    RemovedSubtrees {
        visited,
        order,
        root_dirty,
        parent_ids,
        detach_roots,
    }
}

fn collect_subtree_ids(
    nodes: &HashMap<DomNodeId, NodeMeta>,
    id: DomNodeId,
    visited: &mut std::collections::HashSet<DomNodeId>,
    out: &mut Vec<DomNodeId>,
) {
    if !visited.insert(id) {
        return;
    }
    out.push(id);
    if let Some(meta) = nodes.get(&id) {
        for &mounted in &meta.anchor_mounted {
            collect_subtree_ids(nodes, mounted, visited, out);
        }
        for &child in &meta.children {
            collect_subtree_ids(nodes, child, visited, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_anchor_nodes_terminates_on_cycle() {
        let mut nodes = HashMap::new();
        let a = DomNodeId(1);
        let b = DomNodeId(2);
        nodes.insert(
            a,
            NodeMeta {
                anchor_mounted: vec![b],
                ..NodeMeta::default()
            },
        );
        nodes.insert(
            b,
            NodeMeta {
                anchor_mounted: vec![a],
                ..NodeMeta::default()
            },
        );
        let mut visited = std::collections::HashSet::new();
        let mut out = Vec::new();
        expand_anchor_nodes(&nodes, a, &mut visited, &mut out);
        assert_eq!(out, vec![b, a]);
    }

    #[test]
    fn collect_removed_subtrees_detaches_anchor_mounted_siblings() {
        let mut nodes = HashMap::new();
        let parent = DomNodeId(1);
        let anchor = DomNodeId(2);
        let sibling = DomNodeId(3);
        let nested_child = DomNodeId(4);
        nodes.insert(
            parent,
            NodeMeta {
                children: vec![anchor, sibling],
                ..NodeMeta::default()
            },
        );
        nodes.insert(
            anchor,
            NodeMeta {
                parent: Some(parent),
                anchor_mounted: vec![sibling],
                ..NodeMeta::default()
            },
        );
        nodes.insert(
            sibling,
            NodeMeta {
                parent: Some(parent),
                children: vec![nested_child],
                ..NodeMeta::default()
            },
        );
        nodes.insert(
            nested_child,
            NodeMeta {
                parent: Some(sibling),
                ..NodeMeta::default()
            },
        );
        let removed = collect_removed_subtrees(&nodes, &[anchor]);
        assert!(removed.detach_roots.contains(&anchor));
        assert!(removed.detach_roots.contains(&sibling));
        assert!(!removed.detach_roots.contains(&nested_child));
    }

    #[test]
    fn collect_removed_subtrees_excludes_covered_descendant_from_detach_roots() {
        let mut nodes = HashMap::new();
        let parent = DomNodeId(1);
        let child = DomNodeId(2);
        nodes.insert(
            parent,
            NodeMeta {
                children: vec![child],
                ..NodeMeta::default()
            },
        );
        nodes.insert(
            child,
            NodeMeta {
                parent: Some(parent),
                ..NodeMeta::default()
            },
        );
        let removed = collect_removed_subtrees(&nodes, &[parent, child]);
        assert!(removed.detach_roots.contains(&parent));
        assert!(!removed.detach_roots.contains(&child));
    }

    #[test]
    fn reparented_anchor_mounted_node_survives_old_anchor_removal() {
        let mut tree = WebDomTree::new();
        let root = tree.create_html_element(None, "div");
        let other = tree.create_html_element(None, "div");
        let anchor_a = tree.create_anchor_node(Some(root));
        let child = tree.create_html_element(Some(root), "span");
        tree.place_dom_nodes_before_anchor(Some(root), anchor_a, &[child]);
        assert!(tree.insert_node_in_tree(Some(other), child, None));
        tree.remove_subtree(anchor_a);
        let guard = tree.inner.borrow();
        assert!(guard.nodes.contains_key(&child));
        assert_eq!(guard.nodes[&other].children, vec![child]);
        drop(guard);

        let outer = tree.create_anchor_node(Some(root));
        let inner = tree.create_anchor_node(Some(root));
        let nested_item = tree.create_html_element(Some(root), "p");
        tree.place_dom_nodes_before_anchor(Some(root), inner, &[nested_item]);
        tree.place_dom_nodes_before_anchor(Some(root), outer, &[inner]);
        tree.remove_subtree(outer);
        assert!(!tree.inner.borrow().nodes.contains_key(&nested_item));
    }

    #[test]
    fn place_nodes_before_anchor_rejects_anchor_ownership_cycle() {
        let mut tree = WebDomTree::new();
        let root = tree.create_html_element(None, "div");
        let outer = tree.create_anchor_node(Some(root));
        let inner = tree.create_anchor_node(Some(root));
        tree.place_dom_nodes_before_anchor(Some(root), outer, &[inner]);
        tree.place_dom_nodes_before_anchor(Some(root), inner, &[outer]);
        let guard = tree.inner.borrow();
        assert_eq!(guard.nodes[&outer].anchor_owner, None);
        assert!(guard.nodes[&inner].anchor_mounted.is_empty());
        assert_eq!(guard.nodes[&outer].anchor_mounted, vec![inner]);
    }
}
