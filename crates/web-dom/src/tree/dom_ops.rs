//! Internal DOM mutation, anchor placement, and subtree removal helpers for [`WebDomTree`].

use super::{DomNodeKind, NodeMeta, WebDomTree};
use crate::backend::DomNodeId;
use std::collections::HashMap;
use std::rc::Rc;

impl WebDomTree {
    pub(crate) fn record_created_node(
        &mut self,
        id: DomNodeId,
        parent: Option<DomNodeId>,
        is_value_control: bool,
        html_id: Option<&str>,
    ) {
        let kind = if is_value_control {
            DomNodeKind::ValueControl
        } else {
            DomNodeKind::Html
        };
        let mut guard = self.inner.borrow_mut();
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

    pub(crate) fn set_anchor_cleanup(&mut self, anchor: DomNodeId, cleanup: impl Fn() + 'static) {
        if let Some(meta) = self.inner.borrow_mut().nodes.get_mut(&anchor) {
            meta.anchor_cleanup = Some(Rc::new(cleanup));
        }
    }

    pub(crate) fn clear_anchor_mounted(&mut self, anchor: DomNodeId) {
        if let Some(meta) = self.inner.borrow_mut().nodes.get_mut(&anchor) {
            meta.anchor_mounted.clear();
        }
    }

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
                {
                    continue;
                }
                let mut flat = Vec::new();
                expand_anchor_nodes(&guard.nodes, nid, &mut visited, &mut flat);
                if !flat.is_empty() {
                    out.push((nid, flat));
                }
            }
            out
        };
        let mut inserted_direct = Vec::with_capacity(groups.len());
        for (dn, flat) in groups {
            let mut placed_any = false;
            for fid in flat {
                placed_any |= self.insert_node_in_tree(parent, fid, Some(anchor));
            }
            if placed_any {
                inserted_direct.push(dn);
            }
        }
        let mut guard = self.inner.borrow_mut();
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
        let mut guard = self.inner.borrow_mut();
        if !guard.nodes.contains_key(&child)
            || anchor.is_some_and(|a| a == child)
            || is_ancestor_of(&guard.nodes, child, parent)
        {
            return false;
        }
        match anchor {
            Some(anc) => {
                if !guard.backend.insert_before(parent, child, anc) {
                    return false;
                }
            }
            None => guard.backend.append_child(parent, child),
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
                if let Some(pos) = anchor.and_then(|a| p.children.iter().position(|&c| c == a)) {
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
    }

    pub(crate) fn remove_subtree(&mut self, root_id: DomNodeId) {
        self.remove_subtrees_batch(&[root_id]);
    }

    pub(crate) fn remove_subtrees_batch(&mut self, root_ids: &[DomNodeId]) {
        if root_ids.is_empty() {
            return;
        }
        let (visited, subtree, root_dirty, parents, slots) = {
            let guard = self.inner.borrow();
            let (visited, order, root_dirty, parent_ids) =
                collect_removed_subtrees(&guard.nodes, root_ids);
            (
                visited,
                order,
                root_dirty,
                parent_ids,
                Rc::clone(&guard.slots),
            )
        };
        for &nid in subtree.iter().rev() {
            crate::slots::notify_slot_unmounting(&slots, nid);
        }
        let mut cleanups_to_run = Vec::new();
        let mut watchers_to_dispose = Vec::new();
        {
            let mut guard = self.inner.borrow_mut();
            for pid in parents {
                if let Some(p) = guard.nodes.get_mut(&pid) {
                    p.children.retain(|c| !visited.contains(c));
                }
            }
            if root_dirty {
                guard.roots.retain(|r| !visited.contains(r));
            }
            for &nid in &subtree {
                if let Some(meta) = guard.nodes.remove(&nid) {
                    if let Some(watcher) = meta.canvas.watcher {
                        watchers_to_dispose.push(watcher);
                    }
                    watchers_to_dispose.extend(meta.effects);
                    if let Some(cleanup) = meta.anchor_cleanup {
                        cleanups_to_run.push(cleanup);
                    }
                }
            }
            for &nid in subtree.iter().rev() {
                guard.backend.remove_node(nid);
            }
        }
        for watcher in watchers_to_dispose {
            watcher.dispose();
        }
        for cleanup in cleanups_to_run {
            cleanup();
        }
    }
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

type RemovedSubtrees = (
    std::collections::HashSet<DomNodeId>,
    Vec<DomNodeId>,
    bool,
    std::collections::HashSet<DomNodeId>,
);

fn collect_removed_subtrees(
    nodes: &HashMap<DomNodeId, NodeMeta>,
    root_ids: &[DomNodeId],
) -> RemovedSubtrees {
    let mut order = Vec::with_capacity(root_ids.len());
    let mut visited = std::collections::HashSet::with_capacity(root_ids.len());
    let mut parent_ids = std::collections::HashSet::new();
    let mut root_dirty = false;
    for &rid in root_ids {
        collect_subtree_ids(nodes, rid, &mut visited, &mut order);
    }
    for &nid in &order {
        match nodes.get(&nid).and_then(|m| m.parent) {
            Some(pid) => {
                parent_ids.insert(pid);
            }
            None => root_dirty = true,
        }
    }
    (visited, order, root_dirty, parent_ids)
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
}
