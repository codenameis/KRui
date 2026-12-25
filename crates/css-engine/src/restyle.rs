//! Incremental DOM restyle engine, O(1) selector dependency pre-filtering, epoch-scoped
//! lowering cache, `StyleDamage` classification, and pseudo-element resolution.

mod damage;
pub(crate) mod fast_paths;
mod interner;
pub(crate) mod invalidation;
mod lowering_cache;
mod pass;
mod pseudos;
mod sharing;

use crate::computed_style::ComputedNodeStyle;
use crate::custom_props::CustomPropMap;
use crate::dom::DomArena;
use crate::rule_index::{RawDeclaration, RuleIndex};
use crate::CssPerfCounters;
pub(crate) use invalidation::{
    mark_has_anchors, mark_mutation_dirty, mark_next_siblings_dirty, mark_prev_siblings_dirty,
    mark_single_node_dirty, mark_subtree_dirty, MutationKind,
};
use krui_style::DEFAULT_FONT_SIZE_PX;
use lowering_cache::LoweringCacheInner;
pub(super) use pseudos::sync_pseudo_paint_fields;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

const MAX_INLINE_CACHE_ENTRIES: usize = 1024;

/// Incremental computed-style store + epoch-scoped lowering cache + dependency pre-filter state.
pub(crate) struct RestyleStore {
    pub(crate) computed: Vec<Option<Rc<ComputedNodeStyle>>>,
    pub(crate) pseudos: HashMap<u32, [Option<Rc<ComputedNodeStyle>>; 5]>,
    pub(crate) node_keys: Vec<u64>,
    pub(crate) has_dirty_descendant: Vec<bool>,
    pub(crate) all_dirty: bool,
    pub(crate) cached_root_font_size: f32,
    pub(crate) empty_custom_props: Rc<CustomPropMap>,
    pub(crate) counters: Cell<CssPerfCounters>,
    pub(crate) interner: interner::ComputedStyleInterner,
    inline_cache: HashMap<String, Rc<[RawDeclaration]>>,
    lowering: RefCell<LoweringCacheInner>,
}

impl Default for RestyleStore {
    fn default() -> Self {
        Self {
            computed: Vec::new(),
            pseudos: HashMap::new(),
            node_keys: Vec::new(),
            has_dirty_descendant: Vec::new(),
            all_dirty: true,
            cached_root_font_size: DEFAULT_FONT_SIZE_PX,
            empty_custom_props: Rc::new(CustomPropMap::new()),
            counters: Cell::new(CssPerfCounters::default()),
            interner: interner::ComputedStyleInterner::default(),
            inline_cache: HashMap::new(),
            lowering: RefCell::new(LoweringCacheInner::default()),
        }
    }
}

impl RestyleStore {
    pub(crate) fn ensure_capacity(&mut self, len: usize) {
        if self.computed.len() < len {
            self.computed.resize(len, None);
            self.node_keys.resize(len, 0);
            self.has_dirty_descendant.resize(len, false);
        }
    }

    pub(crate) fn clear_slot(&mut self, idx: u32) {
        let i = idx as usize;
        if i < self.computed.len() {
            self.computed[i] = None;
            self.node_keys[i] = 0;
            self.has_dirty_descendant[i] = false;
        }
        self.pseudos.remove(&idx);
    }

    pub(crate) fn mark_mutation(
        &mut self,
        dom: &mut DomArena,
        rules: &RuleIndex,
        idx: u32,
        kind: MutationKind<'_>,
    ) {
        self.ensure_capacity(dom.slots.len());
        mark_mutation_dirty(dom, &mut self.has_dirty_descendant, rules, idx, kind);
    }

    pub(crate) fn mark_single(&mut self, dom: &mut DomArena, idx: u32) {
        self.ensure_capacity(dom.slots.len());
        mark_single_node_dirty(dom, &mut self.has_dirty_descendant, idx);
    }

    pub(crate) fn mark_subtree(&mut self, dom: &mut DomArena, root_idx: u32) {
        self.ensure_capacity(dom.slots.len());
        mark_subtree_dirty(dom, &mut self.has_dirty_descendant, root_idx);
    }

    pub(crate) fn record_skip(&self) {
        let mut c = self.counters.get();
        c.restyle_skipped_by_filter = c.restyle_skipped_by_filter.saturating_add(1);
        self.counters.set(c);
    }

    pub(crate) fn parse_inline_cached(&mut self, css: &str) -> Rc<[RawDeclaration]> {
        if let Some(cached) = self.inline_cache.get(css) {
            return Rc::clone(cached);
        }
        let parsed: Rc<[RawDeclaration]> =
            Rc::from(crate::sheet_parse::parse_inline_declarations(css));
        if self.inline_cache.len() >= MAX_INLINE_CACHE_ENTRIES {
            self.inline_cache.clear();
        }
        self.inline_cache.insert(css.to_owned(), Rc::clone(&parsed));
        parsed
    }

    pub(crate) fn prune_dead_caches(&mut self) {
        self.interner.prune_dead();
        self.prune_dead_lowering_entries();
        self.inline_cache.clear();
        self.inline_cache.shrink_to_fit();
    }

    fn slot_needs_work(&self, dom: &DomArena, idx: u32, force_all: bool) -> bool {
        let i = idx as usize;
        dom.slots.get(i).is_some_and(|slot| {
            slot.is_alive()
                && (force_all
                    || slot.is_dirty()
                    || self.computed.get(i).is_none_or(Option::is_none)
                    || self.has_dirty_descendant.get(i).copied().unwrap_or(false))
        })
    }

    fn has_any_dirty_work(&self, dom: &DomArena) -> bool {
        if let Some(root_idx) = dom.root_element {
            if self.slot_needs_work(dom, root_idx, false) {
                return true;
            }
        }
        dom.orphan_roots
            .iter()
            .copied()
            .any(|idx| Some(idx) != dom.root_element && self.slot_needs_work(dom, idx, false))
    }
}
