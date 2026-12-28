//! Attribute map commits, ancestor Bloom refresh, unit dependency flags, and arena compaction.

use super::super::{DomArena, DomSlot, SLOT_HAS_ATTRS, SLOT_USES_CQ, SLOT_USES_VH, SLOT_USES_VW};
use crate::ElementAttr;
use crate::atoms::{AtomId, AtomPool};
use crate::calc_expr::{UNIT_CQ, VP_UNIT_H, VP_UNIT_W};
use std::collections::HashMap;
use std::hash::Hash;

impl DomArena {
    pub(crate) fn set_attributes(
        &mut self,
        idx: u32,
        atoms: &mut AtomPool,
        attrs: &[ElementAttr],
    ) -> bool {
        let mut new_id = None;
        let mut saw_id_attr = false;
        let mut new_classes: Option<Vec<String>> = None;
        let mut new_style: Option<String> = None;
        let mut next_attrs = Vec::with_capacity(attrs.len());
        for a in attrs {
            let key = atoms.intern_ascii_lower(&a.name);
            if key == atoms.wk.id {
                saw_id_attr = true;
                new_id = (!a.value.is_empty()).then(|| atoms.intern(&a.value));
            } else if key == atoms.wk.class {
                new_classes = Some(vec![a.value.clone()]);
            } else if key == atoms.wk.style {
                new_style = Some(a.value.clone());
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
        let had_id_attr;
        let had_class_attr;
        let had_style_attr;
        let changed_attrs;
        {
            let old_attrs = self.slot_attrs(idx);
            had_id_attr = old_attrs.iter().any(|(k, _)| *k == atoms.wk.id);
            had_class_attr = old_attrs.iter().any(|(k, _)| *k == atoms.wk.class);
            had_style_attr = old_attrs.iter().any(|(k, _)| *k == atoms.wk.style);
            changed_attrs = old_attrs != next_attrs.as_slice();
        }
        let next_id_attr = if saw_id_attr {
            new_id
        } else if had_id_attr {
            None
        } else {
            self.slots[idx as usize].id_attr()
        };
        let changed = changed_attrs || self.slots[idx as usize].id_attr() != next_id_attr;
        self.write_attrs(idx, next_attrs);
        self.slots[idx as usize].id_attr = next_id_attr.unwrap_or(AtomId::INVALID);
        let cls_changed = if let Some(c) = new_classes {
            self.set_classes(idx, atoms, &c)
        } else if had_class_attr {
            self.set_classes(idx, atoms, &[])
        } else {
            false
        };
        let style_changed = if let Some(css) = new_style {
            self.set_inline_css(idx, css)
        } else if had_style_attr {
            self.set_inline_css(idx, String::new())
        } else {
            false
        };
        if changed && !cls_changed {
            self.refresh_bloom_subtree(idx, atoms);
        }
        changed || cls_changed || style_changed
    }

    pub(crate) fn set_single_attribute(
        &mut self,
        idx: u32,
        atoms: &mut AtomPool,
        name: &str,
        value: Option<&str>,
    ) -> bool {
        let key = atoms.intern_ascii_lower(name);
        let mut extra_changed = false;
        if key == atoms.wk.id {
            extra_changed |= self.set_id(idx, atoms, value);
        } else if key == atoms.wk.class {
            let cls = value.map_or_else(Vec::new, |v| vec![v.to_string()]);
            extra_changed |= self.set_classes(idx, atoms, &cls);
        } else if key == atoms.wk.style {
            extra_changed |= self.set_inline_css(idx, value.unwrap_or_default().to_string());
        }
        let changed = match value {
            None => {
                if !self.slots[idx as usize].has_attrs() {
                    false
                } else if let Some(attrs) = self.attrs_map.get_mut(&idx) {
                    if let Some(pos) = attrs.iter().position(|(k, _)| *k == key) {
                        attrs.swap_remove(pos);
                        if attrs.is_empty() {
                            self.attrs_map.remove(&idx);
                            self.slots[idx as usize].flags &= !SLOT_HAS_ATTRS;
                        }
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            Some(val) => {
                let attrs = self.attrs_map.entry(idx).or_default();
                self.slots[idx as usize].flags |= SLOT_HAS_ATTRS;
                if let Some(pos) = attrs.iter().position(|(k, _)| *k == key) {
                    if attrs[pos].1 == val {
                        false
                    } else {
                        attrs[pos].1 = val.to_string();
                        true
                    }
                } else {
                    attrs.push((key, val.to_string()));
                    true
                }
            }
        };
        if changed {
            self.refresh_bloom_subtree(idx, atoms);
        }
        changed || extra_changed
    }

    pub(crate) fn refresh_bloom_subtree(&mut self, start_idx: u32, atoms: &AtomPool) {
        let parent_bloom = self
            .slots
            .get(start_idx as usize)
            .and_then(DomSlot::parent)
            .map_or(0, |p| {
                self.slots[p as usize].ancestor_bloom
                    | self_bloom_mask(&self.slots[p as usize], self.slot_classes(p), atoms)
            });
        let mut stack = vec![(start_idx, parent_bloom)];
        while let Some((idx, anc_mask)) = stack.pop() {
            let Some(slot) = self.slots.get(idx as usize) else {
                continue;
            };
            if !slot.is_alive() {
                continue;
            }
            let next_mask = anc_mask | self_bloom_mask(slot, self.slot_classes(idx), atoms);
            let mut child = slot.first_child();
            self.slots[idx as usize].ancestor_bloom = anc_mask;
            while let Some(cid) = child {
                stack.push((cid, next_mask));
                child = self.slots.get(cid as usize).and_then(DomSlot::next_sibling);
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
        shrink_map_if_sparse(&mut self.classes_overflow);
        shrink_map_if_sparse(&mut self.attrs_map);
        shrink_map_if_sparse(&mut self.inline_css_map);
        shrink_map_if_sparse(&mut self.container_sizes);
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

fn shrink_map_if_sparse<K: Eq + Hash, V>(m: &mut HashMap<K, V>) {
    if m.capacity() > 256 && m.len() * 4 < m.capacity() {
        m.shrink_to((m.len() * 2).max(64));
    }
}

#[inline]
fn sync_dep_bit(flags: &mut u16, count: &mut usize, bit: u16, active: bool) {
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

fn self_bloom_mask(slot: &DomSlot, classes: &[AtomId], atoms: &AtomPool) -> u64 {
    if !slot.is_element() {
        return 0;
    }
    let mut m = atoms.bloom_mask(slot.tag);
    if let Some(id) = slot.id_attr() {
        m |= atoms.bloom_mask(id);
    }
    for &cls in classes {
        m |= atoms.bloom_mask(cls);
    }
    m
}
