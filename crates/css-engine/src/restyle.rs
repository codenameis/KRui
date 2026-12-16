//! Incremental DOM restyle engine, O(1) selector dependency pre-filtering, epoch-scoped
//! lowering cache, `StyleDamage` classification, and pseudo-element resolution.

mod damage;
pub(crate) mod invalidation;

use crate::atoms::AtomPool;
use crate::cascade::{compute_element_style, compute_pseudo_style, CascadeEnv};
use crate::computed_style::{pseudo_idx, ComputedNodeStyle};
use crate::custom_props::CustomPropMap;
use crate::dom::DomArena;
use crate::rule_index::RuleIndex;
use crate::{
    BoxMeta, CssPerfCounters, DeviceConfig, PseudoElementKind, RestyleReport, StyleDamage,
};
use damage::{classify_damage, compute_style_key, computed_visually_eq};
pub(crate) use invalidation::{
    mark_has_anchors, mark_mutation_dirty, mark_next_siblings_dirty, mark_prev_siblings_dirty,
    mark_single_node_dirty, mark_subtree_dirty, MutationKind,
};
use krui_style::{
    DisplayMode, InheritedTextProps, LayoutStyle, PaintStyle, TextStyle, DEFAULT_FONT_SIZE_PX,
};
use smallvec::SmallVec;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

const MAX_LOWERING_CACHE_ENTRIES: usize = 4096;

#[derive(Clone)]
pub(crate) struct LoweredOutputs {
    pub(crate) paint: PaintStyle,
    pub(crate) text: (TextStyle, InheritedTextProps),
    pub(crate) box_meta: BoxMeta,
    pub(crate) layout: LayoutStyle,
}

impl LoweredOutputs {
    fn from_computed(c: &ComputedNodeStyle) -> Self {
        Self {
            paint: c.paint_style(),
            text: c.text_style(),
            box_meta: c.box_meta(),
            layout: c.layout_style(),
        }
    }
}

type LoweringEntry = (Rc<ComputedNodeStyle>, Rc<LoweredOutputs>);

struct LoweringCacheInner {
    epoch: u64,
    total_entries: usize,
    buckets: HashMap<u64, Vec<LoweringEntry>>,
}

impl Default for LoweringCacheInner {
    fn default() -> Self {
        Self {
            epoch: u64::MAX,
            total_entries: 0,
            buckets: HashMap::new(),
        }
    }
}

/// Incremental computed-style store + epoch-scoped lowering cache + dependency pre-filter state.
pub(crate) struct RestyleStore {
    pub(crate) computed: Vec<Option<Rc<ComputedNodeStyle>>>,
    pub(crate) pseudos: Vec<[Option<Rc<ComputedNodeStyle>>; 5]>,
    pub(crate) node_keys: Vec<u64>,
    pub(crate) has_dirty_descendant: Vec<bool>,
    pub(crate) all_dirty: bool,
    pub(crate) cached_root_font_size: f32,
    pub(crate) empty_custom_props: Rc<CustomPropMap>,
    pub(crate) counters: Cell<CssPerfCounters>,
    lowering: RefCell<LoweringCacheInner>,
}

impl Default for RestyleStore {
    fn default() -> Self {
        Self {
            computed: Vec::new(),
            pseudos: Vec::new(),
            node_keys: Vec::new(),
            has_dirty_descendant: Vec::new(),
            all_dirty: true,
            cached_root_font_size: DEFAULT_FONT_SIZE_PX,
            empty_custom_props: Rc::new(CustomPropMap::new()),
            counters: Cell::new(CssPerfCounters::default()),
            lowering: RefCell::new(LoweringCacheInner::default()),
        }
    }
}

impl RestyleStore {
    pub(crate) fn ensure_capacity(&mut self, len: usize) {
        if self.computed.len() < len {
            self.computed.resize(len, None);
            self.pseudos.resize(len, [None, None, None, None, None]);
            self.node_keys.resize(len, 0);
            self.has_dirty_descendant.resize(len, false);
        }
    }

    pub(crate) fn clear_slot(&mut self, idx: u32) {
        let i = idx as usize;
        if i < self.computed.len() {
            self.computed[i] = None;
            self.pseudos[i] = [None, None, None, None, None];
            self.node_keys[i] = 0;
            self.has_dirty_descendant[i] = false;
        }
    }

    pub(crate) fn invalidate_lowering_cache(&self) {
        let mut cache = self.lowering.borrow_mut();
        cache.buckets.clear();
        cache.total_entries = 0;
        cache.epoch = u64::MAX;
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
        if let Some(list) = cache.buckets.get(&key) {
            if let Some((_, entry)) = list
                .iter()
                .find(|(c, _)| Rc::ptr_eq(c, comp) || computed_visually_eq(c, comp))
            {
                perf.lowering_cache_hits = perf.lowering_cache_hits.saturating_add(1);
                self.counters.set(perf);
                return Some(Rc::clone(entry));
            }
        }
        perf.lowering_cache_misses = perf.lowering_cache_misses.saturating_add(1);
        self.counters.set(perf);
        if cache.total_entries >= MAX_LOWERING_CACHE_ENTRIES {
            cache.buckets.clear();
            cache.total_entries = 0;
        }
        let entry = Rc::new(LoweredOutputs::from_computed(comp));
        cache
            .buckets
            .entry(key)
            .or_default()
            .push((Rc::clone(comp), Rc::clone(&entry)));
        cache.total_entries += 1;
        Some(entry)
    }

    /// Executes full or incremental restyle traversal and returns per-node `StyleDamage`.
    pub(crate) fn run_restyle(
        &mut self,
        dom: &mut DomArena,
        atoms: &mut AtomPool,
        rules: &RuleIndex,
        cfg: DeviceConfig,
    ) -> RestyleReport {
        self.ensure_capacity(dom.slots.len());
        if !self.all_dirty && !self.has_any_dirty_work(dom) {
            return RestyleReport::default();
        }
        let mut perf = self.counters.get();
        perf.restyle_passes = perf.restyle_passes.saturating_add(1);
        self.counters.set(perf);

        let mut report = RestyleReport::default();
        let force_all = self.all_dirty;
        self.all_dirty = false;
        let base_flags = RestyleFlags::from_force(force_all);

        if let Some(root_idx) = dom.root_element {
            let ri = root_idx as usize;
            let root_fs = if !force_all
                && !dom.slots[ri].is_dirty()
                && self.computed.get(ri).is_some_and(Option::is_some)
            {
                self.cached_root_font_size
            } else {
                let fs = self.compute_root_font_size(dom, atoms, rules, root_idx, cfg);
                self.cached_root_font_size = fs;
                fs
            };
            let mut ctx = RestylePassCtx {
                dom,
                atoms,
                rules,
                root_font_size: root_fs,
                cfg,
                report: &mut report,
            };
            self.restyle_subtree(&mut ctx, root_idx, None, base_flags);
            if let Some(st) = self
                .computed
                .get(root_idx as usize)
                .and_then(|o| o.as_ref())
            {
                self.cached_root_font_size = st.text.font_size.max(1.0);
            }
        }

        let dirty_orphans: SmallVec<[u32; 4]> = dom
            .orphan_roots
            .iter()
            .copied()
            .filter(|&idx| {
                Some(idx) != dom.root_element && self.slot_needs_work(dom, idx, force_all)
            })
            .collect();
        for idx in dirty_orphans {
            let mut ctx = RestylePassCtx {
                dom,
                atoms,
                rules,
                root_font_size: DEFAULT_FONT_SIZE_PX,
                cfg,
                report: &mut report,
            };
            self.restyle_subtree(&mut ctx, idx, None, base_flags);
        }
        report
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

    fn compute_root_font_size(
        &self,
        dom: &DomArena,
        atoms: &mut AtomPool,
        rules: &RuleIndex,
        root_idx: u32,
        cfg: DeviceConfig,
    ) -> f32 {
        let env = CascadeEnv {
            dom,
            rules,
            computed: &self.computed,
            empty_custom_props: &self.empty_custom_props,
            root_font_size_px: DEFAULT_FONT_SIZE_PX,
            cfg,
        };
        let (st, _) = compute_element_style(&env, atoms, root_idx, None);
        st.text.font_size.max(1.0)
    }

    fn restyle_subtree(
        &mut self,
        ctx: &mut RestylePassCtx<'_, '_>,
        node_idx: u32,
        parent_style: Option<&Rc<ComputedNodeStyle>>,
        flags: RestyleFlags,
    ) {
        let idx = node_idx as usize;
        let Some(slot_ref) = ctx.dom.slots.get(idx) else {
            return;
        };
        if !slot_ref.is_alive() {
            return;
        }
        let self_dirty = flags.force_all()
            || slot_ref.is_dirty()
            || flags.parent_inh()
            || flags.child_blockify()
            || self.computed[idx].is_none();
        if !slot_ref.is_element() {
            if self_dirty {
                self.restyle_text_slot(ctx, node_idx, parent_style);
            }
            return;
        }
        let desc_dirty = flags.force_all()
            || flags.parent_inh()
            || flags.child_blockify()
            || self.has_dirty_descendant[idx];
        if !self_dirty && !desc_dirty {
            return;
        }

        let (current_style, inh_changed, child_blockify) = if self_dirty {
            self.recompute_element_slot(ctx, node_idx, parent_style, flags)
        } else {
            (self.computed[idx].clone(), flags.parent_inh(), false)
        };

        self.has_dirty_descendant[idx] = false;
        let next_flags = flags
            .with_parent_inh(inh_changed)
            .with_child_blockify(child_blockify);
        let mut child = ctx.dom.slots[idx].first_child;
        while let Some(c_idx) = child {
            let next_sib = ctx.dom.slots[c_idx as usize].next_sibling;
            self.restyle_subtree(ctx, c_idx, current_style.as_ref(), next_flags);
            child = next_sib;
        }
    }

    fn restyle_text_slot(
        &mut self,
        ctx: &mut RestylePassCtx<'_, '_>,
        node_idx: u32,
        parent_style: Option<&Rc<ComputedNodeStyle>>,
    ) {
        let idx = node_idx as usize;
        let old_style = self.computed[idx].clone();
        let new_style = ComputedNodeStyle::from_parent_inherited(
            parent_style.map(|p| &p.inherited),
            DisplayMode::Inline,
        );
        let empty_p: [Option<Rc<ComputedNodeStyle>>; 5] = [const { None }; 5];
        let dmg = classify_damage(old_style.as_deref(), &new_style, &empty_p, &empty_p, false);
        if dmg != StyleDamage::None {
            if let Some(cid) = ctx.dom.node_id_at(node_idx) {
                ctx.report.nodes.insert(cid, dmg);
            }
        }
        self.node_keys[idx] = compute_style_key(
            ctx.rules.epoch,
            &[],
            parent_style.map(|p| &p.inherited),
            "",
            (None, None),
        );
        self.computed[idx] = Some(Rc::new(new_style));
        self.has_dirty_descendant[idx] = false;
        if let Some(s) = ctx.dom.slots.get_mut(idx) {
            s.set_dirty(false);
        }
    }

    fn recompute_element_slot(
        &mut self,
        ctx: &mut RestylePassCtx<'_, '_>,
        node_idx: u32,
        parent_style: Option<&Rc<ComputedNodeStyle>>,
        flags: RestyleFlags,
    ) -> (Option<Rc<ComputedNodeStyle>>, bool, bool) {
        let idx = node_idx as usize;
        let old_style = self.computed[idx].clone();
        let old_pseudos = self.pseudos[idx].clone();
        let env = CascadeEnv {
            dom: ctx.dom,
            rules: ctx.rules,
            computed: &self.computed,
            empty_custom_props: &self.empty_custom_props,
            root_font_size_px: ctx.root_font_size,
            cfg: ctx.cfg,
        };
        let (mut new_style, rule_ids) =
            compute_element_style(&env, ctx.atoms, node_idx, parent_style.map(Rc::as_ref));
        let new_pseudos = resolve_pseudos(&env, ctx.atoms, node_idx, &new_style);
        sync_pseudo_paint_fields(&new_pseudos, &mut new_style);

        let next_inh = flags.parent_inh()
            || old_style
                .as_ref()
                .is_some_and(|old| old.inherited != new_style.inherited);
        let child_blockify = compute_child_blockify(old_style.as_deref(), &new_style, flags);
        let has_elem_kids = node_has_element_children(ctx.dom, idx);
        let dmg = classify_damage(
            old_style.as_deref(),
            &new_style,
            &old_pseudos,
            &new_pseudos,
            has_elem_kids,
        );
        if dmg != StyleDamage::None {
            if let Some(cid) = ctx.dom.node_id_at(node_idx) {
                ctx.report.nodes.insert(cid, dmg);
            }
        }
        let rc_style = Rc::new(new_style);
        self.node_keys[idx] = compute_style_key(
            ctx.rules.epoch,
            &rule_ids,
            parent_style.map(|p| &p.inherited),
            &ctx.dom.slots[idx].inline_css,
            ctx.dom.slots[idx].container_size,
        );
        self.computed[idx] = Some(Rc::clone(&rc_style));
        self.pseudos[idx] = new_pseudos;
        if let Some(s) = ctx.dom.slots.get_mut(idx) {
            s.set_dirty(false);
        }
        (Some(rc_style), next_inh, child_blockify)
    }
}

#[derive(Clone, Copy)]
struct RestyleFlags(u8);

impl RestyleFlags {
    const FORCE_ALL: u8 = 1 << 0;
    const PARENT_INH: u8 = 1 << 1;
    const CHILD_BLOCKIFY: u8 = 1 << 2;

    #[inline]
    const fn from_force(force: bool) -> Self {
        Self(if force { Self::FORCE_ALL } else { 0 })
    }

    #[inline]
    const fn force_all(self) -> bool {
        (self.0 & Self::FORCE_ALL) != 0
    }

    #[inline]
    const fn parent_inh(self) -> bool {
        (self.0 & Self::PARENT_INH) != 0
    }

    #[inline]
    const fn child_blockify(self) -> bool {
        (self.0 & Self::CHILD_BLOCKIFY) != 0
    }

    #[inline]
    const fn with_parent_inh(self, inh: bool) -> Self {
        let bits = if inh {
            self.0 | Self::PARENT_INH
        } else {
            self.0 & !Self::PARENT_INH
        };
        Self(bits)
    }

    #[inline]
    const fn with_child_blockify(self, blockify: bool) -> Self {
        let bits = if blockify {
            self.0 | Self::CHILD_BLOCKIFY
        } else {
            self.0 & !Self::CHILD_BLOCKIFY
        };
        Self(bits)
    }
}

fn compute_child_blockify(
    old_style: Option<&ComputedNodeStyle>,
    new_style: &ComputedNodeStyle,
    flags: RestyleFlags,
) -> bool {
    let old_fg = old_style.is_some_and(|s| s.layout.is_flex_or_grid_container());
    let new_fg = new_style.layout.is_flex_or_grid_container();
    let old_contents = old_style.is_some_and(|s| matches!(s.layout.display, DisplayMode::Contents));
    let new_contents = matches!(new_style.layout.display, DisplayMode::Contents);
    (flags.child_blockify() && new_contents) || old_fg != new_fg || old_contents != new_contents
}

fn node_has_element_children(dom: &DomArena, idx: usize) -> bool {
    let mut child = dom.slots.get(idx).and_then(|s| s.first_child);
    while let Some(c_idx) = child {
        let Some(slot) = dom.slots.get(c_idx as usize) else {
            break;
        };
        if slot.is_alive() && slot.is_element() {
            return true;
        }
        child = slot.next_sibling;
    }
    false
}

struct RestylePassCtx<'a, 'b> {
    dom: &'a mut DomArena,
    atoms: &'a mut AtomPool,
    rules: &'b RuleIndex,
    root_font_size: f32,
    cfg: DeviceConfig,
    report: &'a mut RestyleReport,
}

fn resolve_pseudos(
    env: &CascadeEnv<'_>,
    atoms: &mut AtomPool,
    node_idx: u32,
    base_style: &ComputedNodeStyle,
) -> [Option<Rc<ComputedNodeStyle>>; 5] {
    const KINDS: [PseudoElementKind; 5] = [
        PseudoElementKind::Before,
        PseudoElementKind::After,
        PseudoElementKind::Selection,
        PseudoElementKind::Placeholder,
        PseudoElementKind::Backdrop,
    ];
    let mut out = [None, None, None, None, None];
    for kind in KINDS {
        if !env.rules.has_pseudo_rules(kind) {
            continue;
        }
        if let Some(st) = compute_pseudo_style(env, atoms, node_idx, kind, base_style) {
            out[pseudo_idx(kind)] = Some(Rc::new(st));
        }
    }
    out
}

fn sync_pseudo_paint_fields(
    pseudos: &[Option<Rc<ComputedNodeStyle>>; 5],
    base: &mut ComputedNodeStyle,
) {
    if let Some(ref sel) = pseudos[pseudo_idx(PseudoElementKind::Selection)] {
        if sel.paint.background_color.a > 0 {
            base.paint.selection_background = Some(sel.paint.background_color);
        }
        if sel.inherited.color.is_some() {
            base.paint.selection_color = Some(sel.paint.text_color);
        }
    }
    if let Some(ref ph) = pseudos[pseudo_idx(PseudoElementKind::Placeholder)] {
        if ph.inherited.color.is_some() {
            base.paint.placeholder_color = Some(ph.paint.text_color);
        }
        base.paint.placeholder_opacity = ph.paint.opacity;
    }
}
