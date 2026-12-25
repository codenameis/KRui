//! Generational DOM arena mirroring `ViewTree` nodes, attributes, states, and ancestor Bloom filters.

mod attrs;
mod tree;

use crate::atoms::{AtomId, AtomPool};
use crate::{CssNodeId, DomElementState, ElementNamespace};
use std::collections::{HashMap, HashSet};

const SLOT_ALIVE: u16 = 1 << 0;
const SLOT_ELEMENT: u16 = 1 << 1;
const SLOT_TEXT_NON_EMPTY: u16 = 1 << 2;
const SLOT_DIRTY: u16 = 1 << 3;
pub(super) const SLOT_USES_VW: u16 = 1 << 4;
pub(super) const SLOT_USES_VH: u16 = 1 << 5;
pub(super) const SLOT_USES_CQ: u16 = 1 << 6;
pub(super) const SLOT_QUARANTINED: u16 = 1 << 7;
pub(super) const SLOT_DEFERRED_STYLE_DIRTY: u16 = 1 << 8;
pub(super) const SLOT_USES_VAR: u16 = 1 << 9;
pub(super) const SLOT_DEFINES_CUSTOM_PROP: u16 = 1 << 10;
pub(super) const SLOT_HAS_ATTRS: u16 = 1 << 11;
pub(super) const SLOT_HAS_INLINE_CSS: u16 = 1 << 12;
pub(super) const SLOT_HAS_CONTAINER_SIZE: u16 = 1 << 13;
pub(super) const SLOT_USES_EXPLICIT_INHERIT: u16 = 1 << 14;

pub(super) const NO_SLOT: u32 = u32::MAX;
pub(super) const CLASS_LEN_OVERFLOW: u8 = u8::MAX;

enum SlotKind {
    Element(AtomId),
    Text { non_empty: bool },
}

/// One allocated element or text slot inside [`DomArena`] (`<= 64 B` single cache line).
pub(crate) struct DomSlot {
    /// Bloom filter summarizing ancestor tags/classes/ids (excluding self) for fast right-to-left rejection.
    pub(crate) ancestor_bloom: u64,
    pub(crate) generation: u32,
    pub(crate) tag: AtomId,
    pub(super) id_attr: AtomId,
    pub(super) classes_inline: [AtomId; 3],
    pub(crate) state: DomElementState,
    pub(super) parent: u32,
    pub(super) first_child: u32,
    pub(super) last_child: u32,
    pub(super) prev_sibling: u32,
    pub(super) next_sibling: u32,
    pub(crate) flags: u16,
    pub(crate) namespace: ElementNamespace,
    pub(super) class_len: u8,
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
    fn set_flag(&mut self, bit: u16, val: bool) {
        if val {
            self.flags |= bit;
        } else {
            self.flags &= !bit;
        }
    }

    #[inline]
    pub(crate) fn set_text_non_empty(&mut self, val: bool) {
        self.set_flag(SLOT_TEXT_NON_EMPTY, val);
    }

    #[inline]
    pub(crate) fn set_dirty(&mut self, val: bool) {
        self.set_flag(SLOT_DIRTY, val);
    }

    #[inline]
    pub(crate) const fn is_quarantined(&self) -> bool {
        (self.flags & SLOT_QUARANTINED) != 0
    }

    #[inline]
    pub(crate) fn set_quarantined(&mut self, val: bool) {
        self.set_flag(SLOT_QUARANTINED, val);
    }

    #[inline]
    pub(crate) const fn is_deferred_style_dirty(&self) -> bool {
        (self.flags & SLOT_DEFERRED_STYLE_DIRTY) != 0
    }

    #[inline]
    pub(crate) fn set_deferred_style_dirty(&mut self, val: bool) {
        self.set_flag(SLOT_DEFERRED_STYLE_DIRTY, val);
    }

    #[inline]
    pub(crate) const fn uses_var(&self) -> bool {
        (self.flags & SLOT_USES_VAR) != 0
    }

    #[inline]
    pub(crate) fn set_uses_var(&mut self, val: bool) {
        self.set_flag(SLOT_USES_VAR, val);
    }

    #[inline]
    pub(crate) const fn defines_custom_prop(&self) -> bool {
        (self.flags & SLOT_DEFINES_CUSTOM_PROP) != 0
    }

    #[inline]
    pub(crate) fn set_defines_custom_prop(&mut self, val: bool) {
        self.set_flag(SLOT_DEFINES_CUSTOM_PROP, val);
    }

    #[inline]
    pub(crate) const fn uses_explicit_inherit(&self) -> bool {
        (self.flags & SLOT_USES_EXPLICIT_INHERIT) != 0
    }

    #[inline]
    pub(crate) fn set_uses_explicit_inherit(&mut self, val: bool) {
        self.set_flag(SLOT_USES_EXPLICIT_INHERIT, val);
    }

    #[inline]
    pub(crate) const fn id_attr(&self) -> Option<AtomId> {
        if self.id_attr.0 == AtomId::INVALID.0 {
            None
        } else {
            Some(self.id_attr)
        }
    }

    #[inline]
    const fn opt_slot(raw: u32) -> Option<u32> {
        if raw == NO_SLOT {
            None
        } else {
            Some(raw)
        }
    }

    #[inline]
    pub(crate) const fn parent(&self) -> Option<u32> {
        Self::opt_slot(self.parent)
    }

    #[inline]
    pub(crate) const fn first_child(&self) -> Option<u32> {
        Self::opt_slot(self.first_child)
    }

    #[inline]
    pub(crate) const fn last_child(&self) -> Option<u32> {
        Self::opt_slot(self.last_child)
    }

    #[inline]
    pub(crate) const fn prev_sibling(&self) -> Option<u32> {
        Self::opt_slot(self.prev_sibling)
    }

    #[inline]
    pub(crate) const fn next_sibling(&self) -> Option<u32> {
        Self::opt_slot(self.next_sibling)
    }

    #[inline]
    pub(crate) const fn has_attrs(&self) -> bool {
        (self.flags & SLOT_HAS_ATTRS) != 0
    }

    #[inline]
    pub(crate) const fn has_inline_css(&self) -> bool {
        (self.flags & SLOT_HAS_INLINE_CSS) != 0
    }

    #[inline]
    pub(crate) const fn has_container_size(&self) -> bool {
        (self.flags & SLOT_HAS_CONTAINER_SIZE) != 0
    }

    #[inline]
    pub(super) fn inline_classes(&self) -> Option<&[AtomId]> {
        (self.class_len <= 3).then(|| &self.classes_inline[..self.class_len as usize])
    }

    pub(super) fn reset_slot(&mut self, next_gen: u32) {
        self.flags = 0;
        self.generation = next_gen;
        self.tag = AtomId::INVALID;
        self.namespace = ElementNamespace::Html;
        self.id_attr = AtomId::INVALID;
        self.classes_inline = [AtomId::INVALID; 3];
        self.class_len = 0;
        self.state = DomElementState::EMPTY;
        self.parent = NO_SLOT;
        self.first_child = NO_SLOT;
        self.last_child = NO_SLOT;
        self.prev_sibling = NO_SLOT;
        self.next_sibling = NO_SLOT;
        self.ancestor_bloom = 0;
    }
}

/// Generational DOM store managing node linkage, attribute sync, and subtree disposal.
pub(crate) struct DomArena {
    pub(crate) slots: Vec<DomSlot>,
    pub(super) classes_overflow: HashMap<u32, Vec<AtomId>>,
    pub(super) attrs_map: HashMap<u32, Vec<(AtomId, String)>>,
    pub(super) inline_css_map: HashMap<u32, String>,
    pub(super) container_sizes: HashMap<u32, (Option<f32>, Option<f32>)>,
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
            classes_overflow: HashMap::new(),
            attrs_map: HashMap::new(),
            inline_css_map: HashMap::new(),
            container_sizes: HashMap::new(),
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
                ancestor_bloom: 0,
                generation: self.next_fresh_generation,
                tag,
                id_attr: AtomId::INVALID,
                classes_inline: [AtomId::INVALID; 3],
                state: DomElementState::EMPTY,
                parent: NO_SLOT,
                first_child: NO_SLOT,
                last_child: NO_SLOT,
                prev_sibling: NO_SLOT,
                next_sibling: NO_SLOT,
                flags,
                namespace: ElementNamespace::Html,
                class_len: 0,
            });
            idx
        };
        self.active_count += 1;
        if self.slots[idx as usize].is_element() {
            self.orphan_roots.insert(idx);
        }
        CssNodeId::new(idx, self.slots[idx as usize].generation)
    }
}

#[cfg(test)]
mod tests {
    use super::DomSlot;

    #[test]
    fn dom_slot_fits_in_single_cache_line() {
        assert!(std::mem::size_of::<DomSlot>() <= 64);
    }
}
