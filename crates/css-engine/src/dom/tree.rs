//! Tree mutation and disposal operations on [`DomArena`].

use super::{
    CLASS_LEN_OVERFLOW, DomArena, DomSlot, NO_SLOT, SLOT_HAS_ATTRS, SLOT_HAS_CONTAINER_SIZE,
    SLOT_HAS_INLINE_CSS, SLOT_USES_CQ, SLOT_USES_VH, SLOT_USES_VW,
};
use crate::CssNodeId;
use crate::atoms::AtomPool;

pub(crate) struct ReplaceChildrenReport {
    pub prev_empty: bool,
    pub now_empty: bool,
    pub linked: Vec<u32>,
    pub detached_old: Vec<u32>,
    pub detached_from: Vec<(Option<u32>, Option<u32>, Option<u32>)>,
}

impl DomArena {
    pub(crate) fn is_slot_empty(&self, idx: u32) -> bool {
        let Some(slot) = self.slots.get(idx as usize) else {
            return true;
        };
        let mut cur = slot.first_child();
        while let Some(cid) = cur {
            let cs = &self.slots[cid as usize];
            if cs.is_element() || cs.is_text_non_empty() {
                return false;
            }
            cur = cs.next_sibling();
        }
        true
    }

    pub(crate) fn set_root_element(&mut self, root: CssNodeId) {
        let prev = self.root_element;
        let next = self.resolve_live(root);
        self.root_element = next;
        if let Some(p) = prev {
            let live_orphan = self
                .slots
                .get(p as usize)
                .is_some_and(|s| s.is_alive() && s.is_element() && s.parent().is_none());
            if live_orphan && next != Some(p) {
                self.orphan_roots.insert(p);
            }
        }
        if let Some(n) = next {
            self.orphan_roots.remove(&n);
        }
    }

    fn link_detached_as_last(&mut self, parent: u32, child: u32, atoms: &AtomPool) {
        let prev_last = self.slots[parent as usize].last_child();
        let child_slot = &mut self.slots[child as usize];
        child_slot.parent = parent;
        child_slot.prev_sibling = prev_last.unwrap_or(NO_SLOT);
        child_slot.next_sibling = NO_SLOT;
        if let Some(last_idx) = prev_last {
            self.slots[last_idx as usize].next_sibling = child;
        } else {
            self.slots[parent as usize].first_child = child;
        }
        self.slots[parent as usize].last_child = child;
        self.refresh_bloom_subtree(child, atoms);
    }

    pub(crate) fn replace_children(
        &mut self,
        parent: u32,
        child_ids: &[CssNodeId],
        atoms: &AtomPool,
    ) -> ReplaceChildrenReport {
        let prev_empty = self.slots[parent as usize].first_child().is_none();
        let mut old_children = Vec::new();
        let mut existing = self.slots[parent as usize].first_child();
        while let Some(ex) = existing {
            let next = self.slots.get(ex as usize).and_then(DomSlot::next_sibling);
            self.detach_index(ex);
            old_children.push(ex);
            existing = next;
        }
        let mut linked = Vec::with_capacity(child_ids.len());
        let mut detached_from = Vec::new();
        let mut prev_idx: Option<u32> = None;
        for &cid in child_ids {
            let Some(c_idx) = self.resolve_live(cid) else {
                continue;
            };
            if parent == c_idx
                || self.is_ancestor(c_idx, parent)
                || self.slots[c_idx as usize].parent() == Some(parent)
            {
                continue;
            }
            if let Some(old_p) = self.slots[c_idx as usize].parent() {
                let old_prev = self.slots[c_idx as usize].prev_sibling();
                let old_next = self.slots[c_idx as usize].next_sibling();
                detached_from.push((Some(old_p), old_prev, old_next));
                self.detach_index(c_idx);
            }
            self.orphan_roots.remove(&c_idx);
            let child_slot = &mut self.slots[c_idx as usize];
            child_slot.parent = parent;
            child_slot.prev_sibling = prev_idx.unwrap_or(NO_SLOT);
            child_slot.next_sibling = NO_SLOT;
            match prev_idx {
                Some(p_idx) => self.slots[p_idx as usize].next_sibling = c_idx,
                None => self.slots[parent as usize].first_child = c_idx,
            }
            prev_idx = Some(c_idx);
            linked.push(c_idx);
        }
        self.slots[parent as usize].last_child = prev_idx.unwrap_or(NO_SLOT);
        for &c_idx in &linked {
            self.refresh_bloom_subtree(c_idx, atoms);
        }
        let detached_old: Vec<u32> = old_children
            .into_iter()
            .filter(|&ex| self.slots[ex as usize].parent() != Some(parent))
            .collect();
        for &ex in &detached_old {
            self.refresh_bloom_subtree(ex, atoms);
        }
        let now_empty = linked.is_empty();
        ReplaceChildrenReport {
            prev_empty,
            now_empty,
            linked,
            detached_old,
            detached_from,
        }
    }

    pub(crate) fn append_child(&mut self, parent: u32, child: u32, atoms: &AtomPool) {
        if parent == child || self.is_ancestor(child, parent) {
            return;
        }
        self.detach_index(child);
        self.orphan_roots.remove(&child);
        self.link_detached_as_last(parent, child, atoms);
    }

    pub(crate) fn insert_before(
        &mut self,
        parent: u32,
        child: u32,
        before: Option<u32>,
        atoms: &AtomPool,
    ) {
        if parent == child || self.is_ancestor(child, parent) {
            return;
        }
        let valid_before = before.filter(|&b| {
            b != child && self.slots.get(b as usize).and_then(DomSlot::parent) == Some(parent)
        });
        self.detach_index(child);
        self.orphan_roots.remove(&child);
        let Some(before_idx) = valid_before else {
            self.link_detached_as_last(parent, child, atoms);
            return;
        };
        let prev = self.slots[before_idx as usize].prev_sibling();
        let child_slot = &mut self.slots[child as usize];
        child_slot.parent = parent;
        child_slot.prev_sibling = prev.unwrap_or(NO_SLOT);
        child_slot.next_sibling = before_idx;
        self.slots[before_idx as usize].prev_sibling = child;
        match prev {
            Some(p_idx) => self.slots[p_idx as usize].next_sibling = child,
            None => self.slots[parent as usize].first_child = child,
        }
        self.refresh_bloom_subtree(child, atoms);
    }

    pub(crate) fn detach_index(&mut self, idx: u32) {
        let Some(slot) = self.slots.get_mut(idx as usize) else {
            return;
        };
        let Some(parent) = slot.parent() else {
            return;
        };
        let prev = slot.prev_sibling();
        let next = slot.next_sibling();
        slot.parent = NO_SLOT;
        slot.prev_sibling = NO_SLOT;
        slot.next_sibling = NO_SLOT;
        match prev {
            Some(p) => self.slots[p as usize].next_sibling = next.unwrap_or(NO_SLOT),
            None => self.slots[parent as usize].first_child = next.unwrap_or(NO_SLOT),
        }
        match next {
            Some(n) => self.slots[n as usize].prev_sibling = prev.unwrap_or(NO_SLOT),
            None => self.slots[parent as usize].last_child = prev.unwrap_or(NO_SLOT),
        }
        self.slots[idx as usize].ancestor_bloom = 0;
        if self.slots[idx as usize].is_alive()
            && self.slots[idx as usize].is_element()
            && self.root_element != Some(idx)
        {
            self.orphan_roots.insert(idx);
        }
    }

    pub(crate) fn dispose_subtree(&mut self, root_idx: u32) -> Vec<u32> {
        self.detach_index(root_idx);
        let mut stack = vec![root_idx];
        let mut disposed = Vec::new();
        while let Some(cur) = stack.pop() {
            let Some(slot) = self.slots.get_mut(cur as usize) else {
                continue;
            };
            if !slot.is_alive() {
                continue;
            }
            let mut child = slot.first_child();
            while let Some(cid) = child {
                stack.push(cid);
                child = self.slots.get(cid as usize).and_then(DomSlot::next_sibling);
            }
            let slot_flags = self.slots[cur as usize].flags;
            if (slot_flags & SLOT_HAS_CONTAINER_SIZE) != 0 {
                self.container_sizes.remove(&cur);
                self.active_container_count = self.active_container_count.saturating_sub(1);
            }
            if (slot_flags & SLOT_HAS_ATTRS) != 0 {
                self.attrs_map.remove(&cur);
            }
            if (slot_flags & SLOT_HAS_INLINE_CSS) != 0 {
                self.inline_css_map.remove(&cur);
            }
            if self.slots[cur as usize].class_len == CLASS_LEN_OVERFLOW {
                self.classes_overflow.remove(&cur);
            }
            if (slot_flags & SLOT_USES_VW) != 0 {
                self.vw_dep_count = self.vw_dep_count.saturating_sub(1);
            }
            if (slot_flags & SLOT_USES_VH) != 0 {
                self.vh_dep_count = self.vh_dep_count.saturating_sub(1);
            }
            if (slot_flags & SLOT_USES_CQ) != 0 {
                self.cq_dep_count = self.cq_dep_count.saturating_sub(1);
            }
            let next_gen = self.slots[cur as usize].generation.wrapping_add(1);
            self.slots[cur as usize].reset_slot(next_gen);
            if self.root_element == Some(cur) {
                self.root_element = None;
            }
            self.orphan_roots.remove(&cur);
            self.free_list.push(cur);
            self.active_count = self.active_count.saturating_sub(1);
            disposed.push(cur);
        }
        disposed
    }

    fn is_ancestor(&self, candidate: u32, mut cur: u32) -> bool {
        let mut hops = 0usize;
        while let Some(p) = self.slots.get(cur as usize).and_then(DomSlot::parent) {
            if p == candidate {
                return true;
            }
            cur = p;
            hops += 1;
            if hops > self.slots.len() {
                break;
            }
        }
        false
    }
}
