//! Epoch-scoped lowering cache and performance counters for [`crate::StyloStyleEngine`].

use std::cell::Cell;
use std::collections::HashMap;

use krui_style::{InheritedTextProps, LayoutStyle, PaintStyle, TextStyle};
use style::properties::ComputedValues;

use crate::computed_to_layout::extract_layout_style;
use crate::computed_to_paint::{extract_box_meta, extract_paint_style};
use crate::computed_to_text::extract_text_style;
use crate::engine::StyloStyleEngine;
use crate::BoxMeta;

const MAX_LOWERING_CACHE_ENTRIES: usize = 8_192;

/// Diagnostic counters tracking Stylo restyle bypasses, passes, and lowering cache reuse.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StyloPerfCounters {
    /// Number of DOM mutations bypassed by `SelectorDepIndex` without dirtying Stylo.
    pub restyle_skipped_by_filter: u64,
    /// Number of queries satisfied from the epoch-scoped `ComputedValues` lowering cache.
    pub lowering_cache_hits: u64,
    /// Number of queries that missed the lowering cache and ran full extraction.
    pub lowering_cache_misses: u64,
    /// Number of actual Stylo `traverse_dom` passes executed inside `restyle()`.
    pub restyle_passes: u64,
}

#[derive(Default)]
struct CachedComputedEntry {
    paint: Option<PaintStyle>,
    text: Option<(TextStyle, InheritedTextProps)>,
    meta: Option<BoxMeta>,
    layout: Option<LayoutStyle>,
}

/// Epoch-scoped cache keyed by the pointer identity of live `Arc<ComputedValues>`.
///
/// Cleared at the start of `restyle()`, on `DisposeSubtree`, on stylesheet changes, and on
/// device rebuilds so freed allocations can never collide via ABA pointer reuse.
#[derive(Default)]
pub(crate) struct LoweringCache {
    entries: HashMap<usize, CachedComputedEntry>,
}

impl LoweringCache {
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    fn cached_or_compute<T: Clone>(
        &mut self,
        counters: &Cell<StyloPerfCounters>,
        cv: &ComputedValues,
        get: fn(&CachedComputedEntry) -> Option<&T>,
        set: fn(&mut CachedComputedEntry, T),
        compute: fn(&ComputedValues) -> T,
    ) -> T {
        let ptr: *const ComputedValues = cv;
        let key = ptr as usize;
        if let Some(hit) = self.entries.get(&key).and_then(get).cloned() {
            let mut c = counters.get();
            c.lowering_cache_hits += 1;
            counters.set(c);
            return hit;
        }
        let mut c = counters.get();
        c.lowering_cache_misses += 1;
        counters.set(c);
        let val = compute(cv);
        if !self.entries.contains_key(&key) && self.entries.len() >= MAX_LOWERING_CACHE_ENTRIES {
            self.entries.clear();
        }
        set(self.entries.entry(key).or_default(), val.clone());
        val
    }
}

impl StyloStyleEngine {
    /// Returns accumulated Stylo pre-filter and lowering cache performance counters.
    #[must_use]
    pub fn perf_counters(&self) -> StyloPerfCounters {
        self.perf_counters.get()
    }

    /// Resets accumulated Stylo pre-filter and lowering cache performance counters to zero.
    pub fn reset_perf_counters(&mut self) {
        self.perf_counters.set(StyloPerfCounters::default());
    }

    pub(crate) fn cached_base_paint_style(&self, cv: &ComputedValues) -> PaintStyle {
        self.lowering_cache.borrow_mut().cached_or_compute(
            &self.perf_counters,
            cv,
            |e| e.paint.as_ref(),
            |e, v| e.paint = Some(v),
            extract_paint_style,
        )
    }

    pub(crate) fn cached_text_style(&self, cv: &ComputedValues) -> (TextStyle, InheritedTextProps) {
        self.lowering_cache.borrow_mut().cached_or_compute(
            &self.perf_counters,
            cv,
            |e| e.text.as_ref(),
            |e, v| e.text = Some(v),
            extract_text_style,
        )
    }

    pub(crate) fn cached_box_meta(&self, cv: &ComputedValues) -> BoxMeta {
        self.lowering_cache.borrow_mut().cached_or_compute(
            &self.perf_counters,
            cv,
            |e| e.meta.as_ref(),
            |e, v| e.meta = Some(v),
            extract_box_meta,
        )
    }

    pub(crate) fn cached_layout_style(&self, cv: &ComputedValues) -> LayoutStyle {
        self.lowering_cache.borrow_mut().cached_or_compute(
            &self.perf_counters,
            cv,
            |e| e.layout.as_ref(),
            |e, v| e.layout = Some(v),
            extract_layout_style,
        )
    }
}
