//! Structural tree mutation methods for [`LayoutEngine`].

use crate::layout::host::LayoutNodeSlot;
use crate::layout::LayoutEngine;
use slotmap::{DefaultKey, Key};
use std::collections::HashSet;
use taffy::NodeId;

impl LayoutEngine {
    /// Attaches a top-level user root node under the synthetic root.
    pub fn append_root(&mut self, root_node: NodeId) {
        self.append_child(self.synthetic_root, root_node);
    }

    /// Appends `child` to `parent` in the layout tree (ignoring missing slots, self-loops, and ancestor cycles).
    pub fn append_child(&mut self, parent: NodeId, child: NodeId) {
        if parent == child
            || child == self.synthetic_root
            || !self.slots.contains_key(parent.into())
            || !self.slots.contains_key(child.into())
            || self.is_ancestor(child, parent)
        {
            return;
        }
        let old_parent = self
            .slots
            .get(child.into())
            .and_then(LayoutNodeSlot::parent_id);
        if let Some(old_p) = old_parent {
            if old_p != parent {
                self.detach_child_from_parent(old_p, child);
            } else {
                return;
            }
        }
        if let Some(child_slot) = self.slots.get_mut(child.into()) {
            child_slot.parent = parent.into();
        }
        if let Some(parent_slot) = self.slots.get_mut(parent.into()) {
            parent_slot.children.push(child);
            self.mark_dirty(parent);
        }
    }

    /// Removes `child` from `parent` (or from the synthetic root if `parent` is `None`).
    pub fn remove_child(&mut self, parent: Option<NodeId>, child: NodeId) {
        let p = parent.unwrap_or(self.synthetic_root);
        let p_key: DefaultKey = p.into();
        self.detach_child_from_parent(p, child);
        if let Some(slot) = self.slots.get_mut(child.into()) {
            if slot.parent == p_key {
                slot.parent = DefaultKey::null();
            }
        }
    }

    /// Removes `node` from the layout slab, detaching its parent and clearing children's parent links.
    pub fn remove_node(&mut self, node: NodeId) {
        if node == self.synthetic_root {
            return;
        }
        let key: DefaultKey = node.into();
        let Some(removed) = self.slots.remove(key) else {
            return;
        };
        if removed.flags.is_cv_skipped() {
            self.cv_skipped_count = self.cv_skipped_count.saturating_sub(1);
        }
        self.sparse.remove(key);
        crate::layout::host::remove_override_node_o1(
            &mut self.override_nodes,
            &mut self.override_pos,
            node,
        );
        if let Some(p) = removed.parent_id() {
            self.detach_child_from_parent(p, node);
        }
        for child in removed.children {
            if let Some(child_slot) = self.slots.get_mut(child.into()) {
                if child_slot.parent == key {
                    child_slot.parent = DefaultKey::null();
                }
            }
        }
    }

    /// Recursively removes `node` and all of its descendants from the layout slab.
    pub fn remove_subtree(&mut self, node: NodeId) {
        if node == self.synthetic_root {
            return;
        }
        let parent = self
            .slots
            .get(node.into())
            .and_then(LayoutNodeSlot::parent_id);
        if let Some(p) = parent {
            self.detach_child_from_parent(p, node);
        }
        let mut stack = vec![node];
        while let Some(cur) = stack.pop() {
            if cur == self.synthetic_root {
                continue;
            }
            let key: DefaultKey = cur.into();
            if let Some(removed) = self.slots.remove(key) {
                if removed.flags.is_cv_skipped() {
                    self.cv_skipped_count = self.cv_skipped_count.saturating_sub(1);
                }
                self.sparse.remove(key);
                crate::layout::host::remove_override_node_o1(
                    &mut self.override_nodes,
                    &mut self.override_pos,
                    cur,
                );
                stack.extend(removed.children);
            }
        }
    }

    fn is_ancestor(&self, candidate: NodeId, mut node: NodeId) -> bool {
        let mut hops = 0_usize;
        while let Some(p) = self
            .slots
            .get(node.into())
            .and_then(LayoutNodeSlot::parent_id)
        {
            if p == candidate {
                return true;
            }
            node = p;
            hops += 1;
            if hops > self.slots.len() {
                break;
            }
        }
        false
    }

    /// Replaces the ordered children of `parent` (or the synthetic root if `parent` is `None`).
    pub fn set_children(&mut self, parent: Option<NodeId>, children: &[NodeId]) {
        let p = parent.unwrap_or(self.synthetic_root);
        let Some(slot) = self.slots.get(p.into()) else {
            return;
        };
        if slot.children == children {
            return;
        }
        let old_children = slot.children.clone();
        let next_set: Option<HashSet<NodeId>> = (old_children.len() > 16 && children.len() > 16)
            .then(|| children.iter().copied().collect());
        let p_key: DefaultKey = p.into();
        for old_c in old_children {
            let still_present = next_set
                .as_ref()
                .map_or_else(|| children.contains(&old_c), |s| s.contains(&old_c));
            if !still_present {
                if let Some(cs) = self.slots.get_mut(old_c.into()) {
                    if cs.parent == p_key {
                        cs.parent = DefaultKey::null();
                    }
                }
            }
        }
        let mut attached = Vec::with_capacity(children.len());
        let mut seen: Option<HashSet<NodeId>> =
            (children.len() > 16).then(|| HashSet::with_capacity(children.len()));
        for &c in children {
            if c == self.synthetic_root
                || c == p
                || !self.slots.contains_key(c.into())
                || self.is_ancestor(c, p)
            {
                continue;
            }
            let is_dup = seen
                .as_mut()
                .map_or_else(|| attached.contains(&c), |set| !set.insert(c));
            if is_dup {
                continue;
            }
            if let Some(prev) = self.slots.get(c.into()).and_then(LayoutNodeSlot::parent_id) {
                if prev != p {
                    self.detach_child_from_parent(prev, c);
                }
            }
            if let Some(cs) = self.slots.get_mut(c.into()) {
                cs.parent = p_key;
            }
            attached.push(c);
        }
        if let Some(ps) = self.slots.get_mut(p.into()) {
            ps.children = attached;
        }
        self.mark_dirty(p);
    }

    /// Replaces children of `synthetic_root` with user roots followed by `position: fixed` viewport nodes.
    pub fn set_root_and_fixed_children(
        &mut self,
        root_children: &[NodeId],
        fixed_children: &[NodeId],
    ) {
        if fixed_children.is_empty() {
            self.set_children(None, root_children);
            return;
        }
        let mut seen: std::collections::HashSet<NodeId> = root_children.iter().copied().collect();
        let mut all = Vec::with_capacity(root_children.len() + fixed_children.len());
        all.extend_from_slice(root_children);
        for &nid in fixed_children {
            if seen.insert(nid) {
                all.push(nid);
            }
        }
        self.set_children(None, &all);
    }
}
