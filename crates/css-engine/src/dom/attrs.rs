use super::{
    CLASS_LEN_OVERFLOW, DomArena, DomSlot, SLOT_HAS_ATTRS, SLOT_HAS_CONTAINER_SIZE,
    SLOT_HAS_INLINE_CSS, SLOT_USES_CQ, SLOT_USES_VH, SLOT_USES_VW,
};
use crate::ElementAttr;
use crate::ElementNamespace;
use crate::atoms::{AtomId, AtomPool};
use crate::calc_expr::{UNIT_CQ, VP_UNIT_H, VP_UNIT_W};
use smallvec::SmallVec;
use std::collections::HashMap;
use std::hash::Hash;

impl DomArena {
    #[inline]
    pub(crate) fn slot_classes(&self, idx: u32) -> &[AtomId] {
        let Some(slot) = self.slots.get(idx as usize) else {
            return &[];
        };
        if let Some(inline) = slot.inline_classes() {
            inline
        } else {
            self.classes_overflow.get(&idx).map_or(&[], Vec::as_slice)
        }
    }

    #[inline]
    pub(crate) fn slot_attrs(&self, idx: u32) -> &[(AtomId, String)] {
        let Some(slot) = self.slots.get(idx as usize) else {
            return &[];
        };
        if slot.has_attrs() {
            self.attrs_map.get(&idx).map_or(&[], Vec::as_slice)
        } else {
            &[]
        }
    }

    #[inline]
    pub(crate) fn slot_attr_value(&self, idx: u32, name: AtomId) -> Option<&str> {
        self.slot_attrs(idx)
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.as_str())
    }

    #[inline]
    pub(crate) fn slot_inline_css(&self, idx: u32) -> &str {
        let Some(slot) = self.slots.get(idx as usize) else {
            return "";
        };
        if slot.has_inline_css() {
            self.inline_css_map.get(&idx).map_or("", String::as_str)
        } else {
            ""
        }
    }

    #[inline]
    pub(crate) fn slot_container_size(&self, idx: u32) -> (Option<f32>, Option<f32>) {
        let Some(slot) = self.slots.get(idx as usize) else {
            return (None, None);
        };
        if slot.has_container_size() {
            self.container_sizes
                .get(&idx)
                .copied()
                .unwrap_or((None, None))
        } else {
            (None, None)
        }
    }

    pub(crate) fn set_inline_css(&mut self, idx: u32, css: String) -> bool {
        if css.is_empty() {
            if !self.slots[idx as usize].has_inline_css() {
                return false;
            }
            self.slots[idx as usize].flags &= !SLOT_HAS_INLINE_CSS;
            self.inline_css_map.remove(&idx);
            return true;
        }
        if self.slot_inline_css(idx) == css {
            return false;
        }
        self.slots[idx as usize].flags |= SLOT_HAS_INLINE_CSS;
        self.inline_css_map.insert(idx, css);
        true
    }

    pub(crate) fn set_container_size(
        &mut self,
        idx: u32,
        next: (Option<f32>, Option<f32>),
    ) -> Option<(Option<f32>, Option<f32>)> {
        let prev = self.slot_container_size(idx);
        if prev == next {
            return None;
        }
        let had = prev != (None, None);
        let has = next != (None, None);
        if had != has {
            if has {
                self.active_container_count += 1;
            } else {
                self.active_container_count = self.active_container_count.saturating_sub(1);
            }
        }
        if has {
            self.slots[idx as usize].flags |= SLOT_HAS_CONTAINER_SIZE;
            self.container_sizes.insert(idx, next);
        } else {
            self.slots[idx as usize].flags &= !SLOT_HAS_CONTAINER_SIZE;
            self.container_sizes.remove(&idx);
        }
        Some(prev)
    }

    fn write_classes(&mut self, idx: u32, classes: &[AtomId]) {
        if classes.len() <= 3 {
            if self.slots[idx as usize].class_len == CLASS_LEN_OVERFLOW {
                self.classes_overflow.remove(&idx);
            }
            let slot = &mut self.slots[idx as usize];
            slot.classes_inline = [AtomId::INVALID; 3];
            slot.classes_inline[..classes.len()].copy_from_slice(classes);
            slot.class_len = classes.len() as u8;
        } else {
            let slot = &mut self.slots[idx as usize];
            slot.classes_inline = [AtomId::INVALID; 3];
            slot.class_len = CLASS_LEN_OVERFLOW;
            self.classes_overflow.insert(idx, classes.to_vec());
        }
    }

    fn write_attrs(&mut self, idx: u32, next_attrs: Vec<(AtomId, String)>) {
        if next_attrs.is_empty() {
            self.slots[idx as usize].flags &= !SLOT_HAS_ATTRS;
            self.attrs_map.remove(&idx);
        } else {
            self.slots[idx as usize].flags |= SLOT_HAS_ATTRS;
            self.attrs_map.insert(idx, next_attrs);
        }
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
        if self.slot_classes(idx) == parsed.as_slice() {
            return false;
        }
        self.write_classes(idx, &parsed);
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
        let mut cls: SmallVec<[AtomId; 4]> = SmallVec::from_slice(self.slot_classes(idx));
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
        self.write_classes(idx, &cls);
        self.refresh_bloom_subtree(idx, atoms);
        Some(atom)
    }

    pub(crate) fn set_id(&mut self, idx: u32, atoms: &mut AtomPool, id: Option<&str>) -> bool {
        let next_id = id.filter(|s| !s.is_empty()).map(|s| atoms.intern(s));
        if self.slots[idx as usize].id_attr() == next_id {
            return false;
        }
        self.slots[idx as usize].id_attr = next_id.unwrap_or(AtomId::INVALID);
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
