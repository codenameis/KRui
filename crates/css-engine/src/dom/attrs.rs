use super::{DomArena, DomSlot, SLOT_USES_CQ, SLOT_USES_VH, SLOT_USES_VW};
use crate::atoms::{AtomId, AtomPool};
use crate::calc_expr::{UNIT_CQ, VP_UNIT_H, VP_UNIT_W};
use crate::{ElementAttr, ElementNamespace};
use smallvec::SmallVec;

impl DomArena {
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
        self.set_classes_iter(idx, atoms, classes.iter().map(String::as_str))
    }

    pub(crate) fn set_classes_iter<'a>(
        &mut self,
        idx: u32,
        atoms: &mut AtomPool,
        classes: impl Iterator<Item = &'a str>,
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

    pub(crate) fn toggle_class(
        &mut self,
        idx: u32,
        atoms: &mut AtomPool,
        class_name: &str,
        enabled: bool,
    ) -> Option<AtomId> {
        let cls = &mut self.slots[idx as usize].classes;
        let atom = if enabled {
            let a = atoms.intern(class_name);
            if cls.contains(&a) {
                return None;
            }
            cls.push(a);
            a
        } else {
            let a = atoms.lookup(class_name)?;
            let pos = cls.iter().position(|&c| c == a)?;
            cls.remove(pos);
            a
        };
        self.refresh_bloom_subtree(idx, atoms);
        Some(atom)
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
        let cls_changed = new_classes.is_some_and(|c| self.set_classes(idx, atoms, &c));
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

    pub(crate) fn set_slot_unit_deps(&mut self, idx: u32, unit_mask: u8) {
        let Some(slot) = self.slots.get_mut(idx as usize) else {
            return;
        };
        if !slot.is_alive() {
            return;
        }
        sync_dep_bit(
            &mut slot.flags,
            &mut self.vw_dep_count,
            SLOT_USES_VW,
            (unit_mask & VP_UNIT_W) != 0,
        );
        sync_dep_bit(
            &mut slot.flags,
            &mut self.vh_dep_count,
            SLOT_USES_VH,
            (unit_mask & VP_UNIT_H) != 0,
        );
        sync_dep_bit(
            &mut slot.flags,
            &mut self.cq_dep_count,
            SLOT_USES_CQ,
            (unit_mask & UNIT_CQ) != 0,
        );
    }

    pub(crate) fn compact_trailing_dead_slots(&mut self) -> usize {
        while self.slots.last().is_some_and(|slot| !slot.is_alive()) {
            if let Some(popped) = self.slots.pop() {
                self.next_fresh_generation = self
                    .next_fresh_generation
                    .max(popped.generation.wrapping_add(1));
            }
        }
        let new_len = self.slots.len() as u32;
        self.free_list.retain(|&idx| idx < new_len);
        shrink_vec_if_sparse(&mut self.slots);
        shrink_vec_if_sparse(&mut self.free_list);
        if self.orphan_roots.capacity() > 256
            && self.orphan_roots.len() * 4 < self.orphan_roots.capacity()
        {
            self.orphan_roots
                .shrink_to((self.orphan_roots.len() * 2).max(64));
        }
        self.slots.len()
    }
}

fn shrink_vec_if_sparse<T>(v: &mut Vec<T>) {
    if v.capacity() > 256 && v.len() * 4 < v.capacity() {
        v.shrink_to((v.len() * 2).max(64));
    }
}

#[inline]
fn sync_dep_bit(flags: &mut u8, count: &mut usize, bit: u8, active: bool) {
    let was = (*flags & bit) != 0;
    if was == active {
        return;
    }
    if active {
        *flags |= bit;
        *count += 1;
    } else {
        *flags &= !bit;
        *count = count.saturating_sub(1);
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
