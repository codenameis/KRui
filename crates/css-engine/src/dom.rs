//! Generational DOM arena mirroring `ViewTree` nodes, attributes, states, and ancestor Bloom filters.

mod attrs;

use crate::atoms::{AtomId, AtomPool};
use crate::{CssNodeId, DomElementState, ElementNamespace};
use smallvec::SmallVec;
use std::collections::HashSet;

const SLOT_ALIVE: u8 = 1 << 0;
const SLOT_ELEMENT: u8 = 1 << 1;
const SLOT_TEXT_NON_EMPTY: u8 = 1 << 2;
const SLOT_DIRTY: u8 = 1 << 3;
pub(super) const SLOT_USES_VW: u8 = 1 << 4;
pub(super) const SLOT_USES_VH: u8 = 1 << 5;
pub(super) const SLOT_USES_CQ: u8 = 1 << 6;

enum SlotKind {
    Element(AtomId),
    Text { non_empty: bool },
}

/// One allocated element or text slot inside [`DomArena`].
pub(crate) struct DomSlot {
    pub(crate) flags: u8,
    pub(crate) generation: u32,
    pub(crate) tag: AtomId,
    pub(crate) namespace: ElementNamespace,
    pub(crate) id_attr: Option<AtomId>,
    pub(crate) classes: SmallVec<[AtomId; 4]>,
    pub(crate) attrs: Vec<(AtomId, String)>,
    pub(crate) inline_css: String,
    pub(crate) state: DomElementState,
    pub(crate) parent: Option<u32>,
    pub(crate) first_child: Option<u32>,
    pub(crate) last_child: Option<u32>,
    pub(crate) prev_sibling: Option<u32>,
    pub(crate) next_sibling: Option<u32>,
    pub(crate) container_size: (Option<f32>, Option<f32>),
    /// Bloom filter summarizing ancestor tags/classes/ids (excluding self) for fast right-to-left rejection.
    pub(crate) ancestor_bloom: u64,
}

impl DomSlot {
    #[inline]
    pub(crate) const fn is_alive(&self) -> bool {
        (self.flags & SLOT_ALIVE) != 0
    }

    #[inline]
    pub(crate) const fn is_element(&self) -> bool {
        (self.flags & SLOT_ELEMENT) != 0
    }

    #[inline]
    pub(crate) const fn is_text_non_empty(&self) -> bool {
        (self.flags & SLOT_TEXT_NON_EMPTY) != 0
    }

    #[inline]
    pub(crate) const fn is_dirty(&self) -> bool {
        (self.flags & SLOT_DIRTY) != 0
    }

    #[inline]
    pub(crate) const fn uses_vw(&self) -> bool {
        (self.flags & SLOT_USES_VW) != 0
    }

    #[inline]
    pub(crate) const fn uses_vh(&self) -> bool {
        (self.flags & SLOT_USES_VH) != 0
    }

    #[inline]
    pub(crate) const fn uses_cq(&self) -> bool {
        (self.flags & SLOT_USES_CQ) != 0
    }

    #[inline]
    pub(crate) fn set_text_non_empty(&mut self, val: bool) {
        if val {
            self.flags |= SLOT_TEXT_NON_EMPTY;
        } else {
            self.flags &= !SLOT_TEXT_NON_EMPTY;
        }
    }

    #[inline]
    pub(crate) fn set_dirty(&mut self, val: bool) {
        if val {
            self.flags |= SLOT_DIRTY;
        } else {
            self.flags &= !SLOT_DIRTY;
        }
    }

    fn reset_slot(&mut self, next_gen: u32) {
        self.flags = 0;
        self.generation = next_gen;
        self.tag = AtomId::INVALID;
        self.namespace = ElementNamespace::Html;
        self.id_attr = None;
        self.classes.clear();
        self.attrs.clear();
        self.inline_css.clear();
        self.state = DomElementState::EMPTY;
        self.parent = None;
        self.first_child = None;
        self.last_child = None;
        self.prev_sibling = None;
        self.next_sibling = None;
        self.container_size = (None, None);
        self.ancestor_bloom = 0;
    }

    #[inline]
    pub(crate) fn attr_value(&self, name: AtomId) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Generational DOM store managing node linkage, attribute sync, and subtree disposal.
pub(crate) struct DomArena {
    pub(crate) slots: Vec<DomSlot>,
    pub(super) free_list: Vec<u32>,
    active_count: usize,
    pub(super) next_fresh_generation: u32,
    pub(crate) active_container_count: usize,
    pub(crate) vw_dep_count: usize,
    pub(crate) vh_dep_count: usize,
    pub(crate) cq_dep_count: usize,
    pub(crate) root_element: Option<u32>,
    pub(crate) orphan_roots: HashSet<u32>,
}

impl Default for DomArena {
    fn default() -> Self {
        Self::new()
    }
}

impl DomArena {
    pub(crate) fn new() -> Self {
        Self {
            slots: Vec::with_capacity(64),
            free_list: Vec::new(),
            active_count: 0,
            next_fresh_generation: 0,
            active_container_count: 0,
            vw_dep_count: 0,
            vh_dep_count: 0,
            cq_dep_count: 0,
            root_element: None,
            orphan_roots: HashSet::new(),
        }
    }

    #[inline]
    pub(crate) fn active_slot_count(&self) -> usize {
        self.active_count
    }

    #[inline]
    pub(crate) fn resolve_live(&self, id: CssNodeId) -> Option<u32> {
        let slot = self.slots.get(id.index() as usize)?;
        (slot.is_alive() && slot.generation == id.generation()).then_some(id.index())
    }

    #[inline]
    pub(crate) fn node_id_at(&self, idx: u32) -> Option<CssNodeId> {
        let slot = self.slots.get(idx as usize)?;
        slot.is_alive()
            .then(|| CssNodeId::new(idx, slot.generation))
    }

    pub(crate) fn alloc_element(&mut self, atoms: &mut AtomPool, local_name: &str) -> CssNodeId {
        let tag = atoms.intern_ascii_lower(local_name);
        self.alloc_slot(SlotKind::Element(tag))
    }

    pub(crate) fn alloc_text(&mut self, non_empty: bool) -> CssNodeId {
        self.alloc_slot(SlotKind::Text { non_empty })
    }

    fn alloc_slot(&mut self, kind: SlotKind) -> CssNodeId {
        let (tag, flags) = match kind {
            SlotKind::Element(t) => (t, SLOT_ALIVE | SLOT_ELEMENT | SLOT_DIRTY),
            SlotKind::Text { non_empty } => {
                let mut f = SLOT_ALIVE | SLOT_DIRTY;
                if non_empty {
                    f |= SLOT_TEXT_NON_EMPTY;
                }
                (AtomId::INVALID, f)
            }
        };
        let idx = if let Some(free_idx) = self.free_list.pop() {
            let slot = &mut self.slots[free_idx as usize];
            slot.flags = flags;
            slot.tag = tag;
            free_idx
        } else {
            let idx = self.slots.len() as u32;
            self.slots.push(DomSlot {
                flags,
                generation: self.next_fresh_generation,
                tag,
                namespace: ElementNamespace::Html,
                id_attr: None,
                classes: SmallVec::new(),
                attrs: Vec::new(),
                inline_css: String::new(),
                state: DomElementState::EMPTY,
                parent: None,
                first_child: None,
                last_child: None,
                prev_sibling: None,
                next_sibling: None,
                container_size: (None, None),
                ancestor_bloom: 0,
            });
            idx
        };
        self.active_count += 1;
        if self.slots[idx as usize].is_element() {
            self.orphan_roots.insert(idx);
        }
        CssNodeId::new(idx, self.slots[idx as usize].generation)
    }

    pub(crate) fn set_root_element(&mut self, root: CssNodeId) {
        let prev = self.root_element;
        let next = self.resolve_live(root);
        self.root_element = next;
        if let Some(p) = prev {
            let live_orphan = self
                .slots
                .get(p as usize)
                .is_some_and(|s| s.is_alive() && s.is_element() && s.parent.is_none());
            if live_orphan && next != Some(p) {
                self.orphan_roots.insert(p);
            }
        }
        if let Some(n) = next {
            self.orphan_roots.remove(&n);
        }
    }

    pub(crate) fn append_child(&mut self, parent: u32, child: u32, atoms: &AtomPool) {
        if parent == child || self.is_ancestor(child, parent) {
            return;
        }
        self.detach_index(child);
        self.orphan_roots.remove(&child);
        let prev_last = self.slots[parent as usize].last_child;
        let child_slot = &mut self.slots[child as usize];
        child_slot.parent = Some(parent);
        child_slot.prev_sibling = prev_last;
        child_slot.next_sibling = None;
        if let Some(last_idx) = prev_last {
            self.slots[last_idx as usize].next_sibling = Some(child);
        } else {
            self.slots[parent as usize].first_child = Some(child);
        }
        self.slots[parent as usize].last_child = Some(child);
        self.refresh_bloom_subtree(child, atoms);
    }

    pub(crate) fn insert_before(
        &mut self,
        parent: u32,
        child: u32,
        before: Option<u32>,
        atoms: &AtomPool,
    ) {
        let Some(before_idx) = before.filter(|&b| {
            b != child && self.slots.get(b as usize).and_then(|s| s.parent) == Some(parent)
        }) else {
            self.append_child(parent, child, atoms);
            return;
        };
        if parent == child || self.is_ancestor(child, parent) {
            return;
        }
        self.detach_index(child);
        self.orphan_roots.remove(&child);
        let prev = self.slots[before_idx as usize].prev_sibling;
        let child_slot = &mut self.slots[child as usize];
        child_slot.parent = Some(parent);
        child_slot.prev_sibling = prev;
        child_slot.next_sibling = Some(before_idx);
        self.slots[before_idx as usize].prev_sibling = Some(child);
        match prev {
            Some(p_idx) => self.slots[p_idx as usize].next_sibling = Some(child),
            None => self.slots[parent as usize].first_child = Some(child),
        }
        self.refresh_bloom_subtree(child, atoms);
    }

    pub(crate) fn detach_index(&mut self, idx: u32) {
        let Some(slot) = self.slots.get_mut(idx as usize) else {
            return;
        };
        let Some(parent) = slot.parent.take() else {
            return;
        };
        let prev = slot.prev_sibling.take();
        let next = slot.next_sibling.take();
        match prev {
            Some(p) => self.slots[p as usize].next_sibling = next,
            None => self.slots[parent as usize].first_child = next,
        }
        match next {
            Some(n) => self.slots[n as usize].prev_sibling = prev,
            None => self.slots[parent as usize].last_child = prev,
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
            let mut child = slot.first_child;
            while let Some(cid) = child {
                stack.push(cid);
                child = self.slots.get(cid as usize).and_then(|c| c.next_sibling);
            }
            if self.slots[cur as usize].container_size != (None, None) {
                self.active_container_count = self.active_container_count.saturating_sub(1);
            }
            if self.slots[cur as usize].uses_vw() {
                self.vw_dep_count = self.vw_dep_count.saturating_sub(1);
            }
            if self.slots[cur as usize].uses_vh() {
                self.vh_dep_count = self.vh_dep_count.saturating_sub(1);
            }
            if self.slots[cur as usize].uses_cq() {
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
        while let Some(p) = self.slots.get(cur as usize).and_then(|s| s.parent) {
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
