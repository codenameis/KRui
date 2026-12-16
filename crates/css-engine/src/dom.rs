//! Generational DOM arena mirroring `ViewTree` nodes, attributes, states, and ancestor Bloom filters.

use crate::atoms::{AtomId, AtomPool};
use crate::{CssNodeId, DomElementState, ElementAttr, ElementNamespace};
use smallvec::SmallVec;
use std::collections::HashSet;

const SLOT_ALIVE: u8 = 1 << 0;
const SLOT_ELEMENT: u8 = 1 << 1;
const SLOT_TEXT_NON_EMPTY: u8 = 1 << 2;
const SLOT_DIRTY: u8 = 1 << 3;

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
    free_list: Vec<u32>,
    active_count: usize,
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
                generation: 0,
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

    pub(crate) fn set_tag(
        &mut self,
        idx: u32,
        atoms: &mut AtomPool,
        tag_name: &str,
        namespace: ElementNamespace,
    ) -> bool {
        let new_tag = atoms.intern_ascii_lower(tag_name);
        let slot = &mut self.slots[idx as usize];
        if slot.tag == new_tag && slot.namespace == namespace {
            return false;
        }
        slot.tag = new_tag;
        slot.namespace = namespace;
        self.refresh_bloom_subtree(idx, atoms);
        true
    }

    pub(crate) fn set_classes(
        &mut self,
        idx: u32,
        atoms: &mut AtomPool,
        classes: &[String],
    ) -> bool {
        let mut parsed: SmallVec<[AtomId; 4]> = SmallVec::new();
        for item in classes {
            for tok in item.split_ascii_whitespace() {
                if !tok.is_empty() {
                    let atom = atoms.intern(tok);
                    if !parsed.contains(&atom) {
                        parsed.push(atom);
                    }
                }
            }
        }
        if self.slots[idx as usize].classes == parsed {
            return false;
        }
        self.slots[idx as usize].classes = parsed;
        self.refresh_bloom_subtree(idx, atoms);
        true
    }

    pub(crate) fn set_id(&mut self, idx: u32, atoms: &mut AtomPool, id: Option<&str>) -> bool {
        let next_id = id.filter(|s| !s.is_empty()).map(|s| atoms.intern(s));
        if self.slots[idx as usize].id_attr == next_id {
            return false;
        }
        self.slots[idx as usize].id_attr = next_id;
        self.refresh_bloom_subtree(idx, atoms);
        true
    }

    pub(crate) fn set_attributes(
        &mut self,
        idx: u32,
        atoms: &mut AtomPool,
        attrs: &[ElementAttr],
    ) -> bool {
        let mut new_id = None;
        let mut new_classes: Option<Vec<String>> = None;
        let mut next_attrs = Vec::with_capacity(attrs.len());
        for a in attrs {
            let key = atoms.intern_ascii_lower(&a.name);
            if key == atoms.wk.id {
                new_id = (!a.value.is_empty()).then(|| atoms.intern(&a.value));
            } else if key == atoms.wk.class {
                new_classes = Some(vec![a.value.clone()]);
            }
            if let Some(pos) = next_attrs
                .iter()
                .position(|(k, _): &(AtomId, String)| *k == key)
            {
                next_attrs[pos].1.clone_from(&a.value);
            } else {
                next_attrs.push((key, a.value.clone()));
            }
        }
        let had_id_attr = self.slots[idx as usize].attr_value(atoms.wk.id).is_some();
        let next_id_attr = match new_id {
            Some(id) => Some(id),
            None if had_id_attr => None,
            None => self.slots[idx as usize].id_attr,
        };
        let changed = self.slots[idx as usize].attrs != next_attrs
            || self.slots[idx as usize].id_attr != next_id_attr;
        self.slots[idx as usize].attrs = next_attrs;
        self.slots[idx as usize].id_attr = next_id_attr;
        let cls_changed = if let Some(c) = new_classes {
            self.set_classes(idx, atoms, &c)
        } else if !self.slots[idx as usize].classes.is_empty() {
            // Preserve classes set via `SetClasses` unless `class` attribute was explicitly managed?
            // Notice `SetAttributes` in `sync.rs` passes `entry.attrs` which does NOT store `class`.
            // Wait: in `data_theme_switch.rs`, `SetAttributes` includes `id` and `data-theme`, NOT `class`,
            // while preserving classes set via `SetClasses`!
            false
        } else {
            false
        };
        if changed && !cls_changed {
            self.refresh_bloom_subtree(idx, atoms);
        }
        changed || cls_changed
    }

    pub(crate) fn set_single_attribute(
        &mut self,
        idx: u32,
        atoms: &mut AtomPool,
        name: &str,
        value: Option<&str>,
    ) -> bool {
        let key = atoms.intern_ascii_lower(name);
        if key == atoms.wk.id {
            self.set_id(idx, atoms, value);
        } else if key == atoms.wk.class {
            let cls = value.map_or_else(Vec::new, |v| vec![v.to_string()]);
            self.set_classes(idx, atoms, &cls);
        }
        let attrs = &mut self.slots[idx as usize].attrs;
        let changed = match (attrs.iter().position(|(k, _)| *k == key), value) {
            (Some(pos), Some(val)) if attrs[pos].1 == val => false,
            (Some(pos), Some(val)) => {
                attrs[pos].1 = val.to_string();
                true
            }
            (Some(pos), None) => {
                attrs.swap_remove(pos);
                true
            }
            (None, Some(val)) => {
                attrs.push((key, val.to_string()));
                true
            }
            (None, None) => false,
        };
        if changed {
            self.refresh_bloom_subtree(idx, atoms);
        }
        changed
    }

    pub(crate) fn refresh_bloom_subtree(&mut self, start_idx: u32, atoms: &AtomPool) {
        let parent_bloom = self
            .slots
            .get(start_idx as usize)
            .and_then(|s| s.parent)
            .and_then(|p| self.slots.get(p as usize))
            .map_or(0, |p| p.ancestor_bloom | self_bloom_mask(p, atoms));
        let mut stack = vec![(start_idx, parent_bloom)];
        while let Some((idx, anc_mask)) = stack.pop() {
            let Some(slot) = self.slots.get_mut(idx as usize) else {
                continue;
            };
            if !slot.is_alive() {
                continue;
            }
            slot.ancestor_bloom = anc_mask;
            let next_mask = anc_mask | self_bloom_mask(slot, atoms);
            let mut child = slot.first_child;
            while let Some(cid) = child {
                stack.push((cid, next_mask));
                child = self.slots.get(cid as usize).and_then(|c| c.next_sibling);
            }
        }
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

fn self_bloom_mask(slot: &DomSlot, atoms: &AtomPool) -> u64 {
    if !slot.is_element() {
        return 0;
    }
    let mut m = atoms.bloom_mask(slot.tag);
    if let Some(id) = slot.id_attr {
        m |= atoms.bloom_mask(id);
    }
    for &cls in &slot.classes {
        m |= atoms.bloom_mask(cls);
    }
    m
}
