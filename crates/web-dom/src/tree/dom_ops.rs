//! Internal DOM mutation, anchor placement, and subtree removal helpers for [`WebDomTree`].

use super::{CanvasMeta, DomNodeKind, NodeMeta, WebDomTree};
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
                children: Vec::new(),
                anchor_mounted: Vec::new(),
                anchor_cleanup: None,
                canvas: CanvasMeta::default(),
                effects: Vec::new(),
                kind,
                html_id: html_id.map(str::to_string),
                paint_translate: [0.0, 0.0, 0.0],
                paint_scale: [1.0, 1.0],
                animate_flip: false,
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
        let flat = {
            let mut guard = self.inner.borrow_mut();
            if let Some(meta) = guard.nodes.get_mut(&anchor) {
                meta.anchor_mounted = direct_nodes.to_vec();
            }
            let mut out = Vec::with_capacity(direct_nodes.len());
            for &nid in direct_nodes {
                expand_anchor_nodes(&guard.nodes, nid, &mut out);
            }
            out
        };
        for fid in flat {
            self.insert_node_in_tree(parent, fid, Some(anchor));
        }
    }

    pub(crate) fn insert_node_in_tree(
        &mut self,
        parent: Option<DomNodeId>,
        child: DomNodeId,
        anchor: Option<DomNodeId>,
    ) {
        let mut guard = self.inner.borrow_mut();
        match anchor {
            Some(anc) => guard.backend.insert_before(parent, child, anc),
            None => guard.backend.append_child(parent, child),
        }
        if let Some(meta) = guard.nodes.get_mut(&child) {
            meta.parent = parent;
        } else {
            return;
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
    }

    pub(crate) fn remove_subtree(&mut self, root_id: DomNodeId) {
        self.remove_subtrees_batch(&[root_id]);
    }

    pub(crate) fn remove_subtrees_batch(&mut self, root_ids: &[DomNodeId]) {
        if root_ids.is_empty() {
            return;
        }
        let mut top_set = std::collections::HashSet::with_capacity(root_ids.len());
        let (all_nodes, parents, slots) = {
            let guard = self.inner.borrow();
            let mut order = Vec::with_capacity(root_ids.len());
            let mut parent_ids = std::collections::HashSet::new();
            let mut root_dirty = false;
            for &rid in root_ids {
                top_set.insert(rid);
                collect_subtree_ids(&guard.nodes, rid, &mut order);
                match guard.nodes.get(&rid).and_then(|m| m.parent) {
                    Some(pid) => {
                        parent_ids.insert(pid);
                    }
                    None => root_dirty = true,
                }
            }
            ((order, root_dirty), parent_ids, Rc::clone(&guard.slots))
        };
        let (subtree, root_dirty) = all_nodes;
        for &nid in subtree.iter().rev() {
            crate::slots::notify_slot_unmounting(&slots, nid);
        }
        let mut cleanups_to_run = Vec::new();
        let mut watchers_to_dispose = Vec::new();
        {
            let mut guard = self.inner.borrow_mut();
            for pid in parents {
                if let Some(p) = guard.nodes.get_mut(&pid) {
                    p.children.retain(|c| !top_set.contains(c));
                }
            }
            if root_dirty {
                guard.roots.retain(|r| !top_set.contains(r));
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

fn expand_anchor_nodes(
    nodes: &HashMap<DomNodeId, NodeMeta>,
    id: DomNodeId,
    out: &mut Vec<DomNodeId>,
) {
    if let Some(meta) = nodes.get(&id) {
        for &mounted_child in &meta.anchor_mounted {
            expand_anchor_nodes(nodes, mounted_child, out);
        }
    }
    out.push(id);
}

fn collect_subtree_ids(
    nodes: &HashMap<DomNodeId, NodeMeta>,
    id: DomNodeId,
    out: &mut Vec<DomNodeId>,
) {
    out.push(id);
    if let Some(meta) = nodes.get(&id) {
        for &mounted in &meta.anchor_mounted {
            collect_subtree_ids(nodes, mounted, out);
        }
        for &child in &meta.children {
            collect_subtree_ids(nodes, child, out);
        }
    }
}
