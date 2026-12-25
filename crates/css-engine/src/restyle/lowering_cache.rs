use super::damage::computed_visually_eq;
use super::RestyleStore;
use crate::computed_style::ComputedNodeStyle;
use crate::BoxMeta;
use krui_style::{CompiledStyle, InheritedTextProps};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

const MAX_LOWERING_CACHE_ENTRIES: usize = 4096;

#[derive(Clone)]
pub(crate) struct LoweredOutputs {
    pub(crate) compiled: Rc<CompiledStyle>,
    pub(crate) inherited_text: InheritedTextProps,
    pub(crate) box_meta: BoxMeta,
}

impl LoweredOutputs {
    fn from_computed(c: &ComputedNodeStyle) -> Self {
        let mut layout = c.layout_style();
        if !layout.has_z_index {
            layout.z_index = 0;
        }
        let paint = c.paint_style();
        let (text, inherited_text) = c.text_style();
        Self {
            compiled: Rc::new(CompiledStyle {
                layout,
                paint,
                text,
            }),
            inherited_text,
            box_meta: c.box_meta(),
        }
    }
}

pub(super) type LoweringEntry = (Weak<ComputedNodeStyle>, Rc<LoweredOutputs>);

pub(super) struct LoweringCacheInner {
    epoch: u64,
    total_entries: usize,
    max_entries: usize,
    buckets: HashMap<u64, Vec<LoweringEntry>>,
}

impl Default for LoweringCacheInner {
    fn default() -> Self {
        Self {
            epoch: u64::MAX,
            total_entries: 0,
            max_entries: MAX_LOWERING_CACHE_ENTRIES,
            buckets: HashMap::new(),
        }
    }
}

fn prune_dead_buckets(cache: &mut LoweringCacheInner) {
    let mut live = 0_usize;
    cache.buckets.retain(|_, list| {
        list.retain(|(w, _)| w.strong_count() > 0);
        live += list.len();
        !list.is_empty()
    });
    cache.total_entries = live;
    if cache.buckets.capacity() > 256 && cache.buckets.len() * 4 < cache.buckets.capacity() {
        cache.buckets.shrink_to((cache.buckets.len() * 2).max(64));
    }
}

fn shrink_slot_vec<T>(v: &mut Vec<T>, new_len: usize) {
    if v.len() > new_len {
        drop(v.drain(new_len..));
    }
    if v.capacity() > 256 && v.len() * 4 < v.capacity() {
        v.shrink_to((v.len() * 2).max(64));
    }
}

impl RestyleStore {
    pub(crate) fn compact_to_len(&mut self, new_len: usize) {
        shrink_slot_vec(&mut self.computed, new_len);
        shrink_slot_vec(&mut self.node_keys, new_len);
        shrink_slot_vec(&mut self.has_dirty_descendant, new_len);
        self.pseudos.retain(|&idx, _| (idx as usize) < new_len);
        if self.pseudos.capacity() > 256 && self.pseudos.len() * 4 < self.pseudos.capacity() {
            self.pseudos.shrink_to((self.pseudos.len() * 2).max(64));
        }
    }

    pub(crate) fn set_lowering_cache_limit(&mut self, max_entries: usize) {
        let bounded = max_entries.max(64);
        let mut cache = self.lowering.borrow_mut();
        cache.max_entries = bounded;
        if cache.total_entries > bounded {
            cache.buckets.clear();
            cache.total_entries = 0;
        }
    }

    pub(crate) fn invalidate_lowering_cache(&self) {
        let mut cache = self.lowering.borrow_mut();
        cache.buckets.clear();
        cache.total_entries = 0;
        cache.epoch = u64::MAX;
    }

    pub(super) fn prune_dead_lowering_entries(&self) {
        let mut cache = self.lowering.borrow_mut();
        prune_dead_buckets(&mut cache);
    }

    /// Queries cached lowered outputs for `node_idx`, computing & recording cache hit/miss counters.
    pub(crate) fn query_lowered(&self, node_idx: u32, epoch: u64) -> Option<Rc<LoweredOutputs>> {
        let comp = self.computed.get(node_idx as usize)?.as_ref()?;
        let key = self.node_keys.get(node_idx as usize).copied().unwrap_or(0);
        let mut cache = self.lowering.borrow_mut();
        if cache.epoch != epoch {
            cache.buckets.clear();
            cache.total_entries = 0;
            cache.epoch = epoch;
        }
        let mut perf = self.counters.get();
        let mut pruned = 0_usize;
        let mut hit = None;
        let mut bucket_empty = false;
        if let Some(list) = cache.buckets.get_mut(&key) {
            let mut i = 0;
            while i < list.len() {
                if let Some(c) = list[i].0.upgrade() {
                    if Rc::ptr_eq(&c, comp) || computed_visually_eq(&c, comp) {
                        hit = Some(Rc::clone(&list[i].1));
                        break;
                    }
                    i += 1;
                } else {
                    drop(list.swap_remove(i));
                    pruned += 1;
                }
            }
            bucket_empty = list.is_empty();
        }
        cache.total_entries = cache.total_entries.saturating_sub(pruned);
        if bucket_empty {
            cache.buckets.remove(&key);
        }
        if let Some(entry) = hit {
            perf.lowering_cache_hits = perf.lowering_cache_hits.saturating_add(1);
            self.counters.set(perf);
            return Some(entry);
        }
        perf.lowering_cache_misses = perf.lowering_cache_misses.saturating_add(1);
        self.counters.set(perf);
        if cache.total_entries >= cache.max_entries {
            prune_dead_buckets(&mut cache);
            if cache.total_entries >= cache.max_entries {
                cache.buckets.clear();
                cache.total_entries = 0;
            }
        }
        let entry = Rc::new(LoweredOutputs::from_computed(comp));
        cache
            .buckets
            .entry(key)
            .or_default()
            .push((Rc::downgrade(comp), Rc::clone(&entry)));
        cache.total_entries += 1;
        Some(entry)
    }
}
