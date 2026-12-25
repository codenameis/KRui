mod state;

use super::{
    DomArena, CLASS_LEN_OVERFLOW, SLOT_HAS_ATTRS, SLOT_HAS_CONTAINER_SIZE, SLOT_HAS_INLINE_CSS,
};
use crate::atoms::{AtomId, AtomPool};
use crate::ElementNamespace;
use smallvec::SmallVec;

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
}
