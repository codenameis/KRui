//! Incremental DOM restyle engine, O(1) selector dependency pre-filtering, epoch-scoped
//! lowering cache, `StyleDamage` classification, and pseudo-element resolution.

mod damage;
pub(crate) mod fast_paths;
pub(crate) mod invalidation;
mod lowering_cache;
mod pseudos;
mod sharing;

use crate::atoms::AtomPool;
use crate::cascade::{compute_element_style, CascadeEnv};
use crate::computed_style::ComputedNodeStyle;
use crate::custom_props::CustomPropMap;
use crate::dom::DomArena;
use crate::rule_index::RuleIndex;
use crate::selector_match::MatchCache;
use crate::{CssPerfCounters, DeviceConfig, RestyleReport, StyleDamage};
use damage::{classify_damage, compute_style_key_hashed, inherited_visually_eq};
pub(crate) use invalidation::{
    mark_has_anchors, mark_mutation_dirty, mark_next_siblings_dirty, mark_prev_siblings_dirty,
    mark_single_node_dirty, mark_subtree_dirty, MutationKind,
};
use krui_style::DEFAULT_FONT_SIZE_PX;
use lowering_cache::LoweringCacheInner;
pub(super) use pseudos::sync_pseudo_paint_fields;
use pseudos::{compute_child_blockify, node_has_element_children, RestyleFlags, RestylePassCtx};
use sharing::{AncestorCascadeHints, StyleSharingCache};
use smallvec::SmallVec;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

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
                match_cache: MatchCache::default(),
                sharing: StyleSharingCache::default(),
                text_slot_cache: HashMap::new(),
                vars_only_cache: HashMap::new(),
            };
            self.restyle_subtree(
                &mut ctx,
                root_idx,
                None,
                AncestorCascadeHints::default(),
                base_flags,
            );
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
                match_cache: MatchCache::default(),
                sharing: StyleSharingCache::default(),
                text_slot_cache: HashMap::new(),
                vars_only_cache: HashMap::new(),
            };
            self.restyle_subtree(
                &mut ctx,
                idx,
                None,
                AncestorCascadeHints::default(),
                base_flags,
            );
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
            match_cache: None,
        };
        let (st, _) = compute_element_style(&env, atoms, root_idx, None);
        st.text.font_size.max(1.0)
    }

    fn restyle_subtree(
        &mut self,
        ctx: &mut RestylePassCtx<'_, '_>,
        node_idx: u32,
        parent_style: Option<&Rc<ComputedNodeStyle>>,
        ancestor_hints: AncestorCascadeHints,
        flags: RestyleFlags,
    ) {
        let idx = node_idx as usize;
        let Some(slot_ref) = ctx.dom.slots.get(idx) else {
            return;
        };
        if !slot_ref.is_alive() {
            return;
        }
        if slot_ref.is_quarantined() {
            self.record_quarantined_slot(ctx, idx, flags);
            return;
        }
        let var_dirty =
            flags.parent_vars_only() && (slot_ref.uses_var() || slot_ref.defines_custom_prop());
        let self_dirty = flags.force_all()
            || slot_ref.is_dirty()
            || flags.parent_inh()
            || flags.child_blockify()
            || var_dirty
            || self.computed[idx].is_none();
        if !slot_ref.is_element() {
            if flags.force_all()
                || slot_ref.is_dirty()
                || flags.parent_inh()
                || flags.child_blockify()
                || self.computed[idx].is_none()
            {
                self.restyle_text_slot(ctx, node_idx, parent_style);
            }
            return;
        }
        let desc_dirty = flags.force_all()
            || flags.parent_inh()
            || flags.parent_vars_only()
            || flags.child_blockify()
            || self.has_dirty_descendant[idx];
        if !self_dirty && !desc_dirty {
            return;
        }

        let vars_shortcut = !flags.force_all()
            && !slot_ref.is_dirty()
            && !flags.parent_inh()
            && !flags.child_blockify()
            && flags.parent_vars_only()
            && !slot_ref.uses_var()
            && !slot_ref.defines_custom_prop()
            && self.computed[idx].is_some();

        let (current_style, inh_changed, vars_only_changed, child_blockify) = if vars_shortcut {
            let next = fast_paths::apply_vars_only_shortcut(
                self.computed[idx].as_ref(),
                parent_style,
                &mut ctx.vars_only_cache,
            );
            if next.is_some() {
                self.computed[idx] = next.as_ref().map(Rc::clone);
                self.record_skip();
            }
            (next, false, true, false)
        } else if self_dirty {
            self.recompute_element_slot(ctx, node_idx, parent_style, ancestor_hints, flags)
        } else {
            (
                self.computed[idx].clone(),
                flags.parent_inh(),
                flags.parent_vars_only(),
                false,
            )
        };

        self.has_dirty_descendant[idx] = false;
        let next_flags = flags
            .with_parent_inh(inh_changed)
            .with_parent_vars_only(vars_only_changed)
            .with_child_blockify(child_blockify);
        let child_hints =
            next_ancestor_hints(ctx.dom, node_idx, current_style.as_deref(), ancestor_hints);
        let mut child = ctx.dom.slots[idx].first_child();
        while let Some(c_idx) = child {
            let next_sib = ctx.dom.slots[c_idx as usize].next_sibling();
            self.restyle_subtree(ctx, c_idx, current_style.as_ref(), child_hints, next_flags);
            child = next_sib;
        }
    }

    fn record_quarantined_slot(
        &mut self,
        ctx: &mut RestylePassCtx<'_, '_>,
        idx: usize,
        flags: RestyleFlags,
    ) {
        let had_work = flags.force_all()
            || ctx.dom.slots[idx].is_dirty()
            || flags.parent_inh()
            || flags.parent_vars_only()
            || flags.child_blockify()
            || self.computed[idx].is_none()
            || self.has_dirty_descendant[idx];
        if had_work {
            ctx.dom.slots[idx].set_deferred_style_dirty(true);
        }
        self.has_dirty_descendant[idx] = false;
    }

    fn recompute_element_slot(
        &mut self,
        ctx: &mut RestylePassCtx<'_, '_>,
        node_idx: u32,
        parent_style: Option<&Rc<ComputedNodeStyle>>,
        ancestor_hints: AncestorCascadeHints,
        flags: RestyleFlags,
    ) -> (Option<Rc<ComputedNodeStyle>>, bool, bool, bool) {
        let idx = node_idx as usize;
        let old_style = self.computed[idx].clone();
        let old_pseudos = self
            .pseudos
            .get(&node_idx)
            .cloned()
            .unwrap_or([const { None }; 5]);
        let inline_css = ctx.dom.slot_inline_css(node_idx);
        let inline_rc =
            (!inline_css.is_empty()).then(|| ctx.sharing.parse_inline_cached(inline_css));
        let inline_parsed = inline_rc.as_deref().unwrap_or(&[]);
        let env = CascadeEnv {
            dom: ctx.dom,
            rules: ctx.rules,
            computed: &self.computed,
            empty_custom_props: &self.empty_custom_props,
            root_font_size_px: ctx.root_font_size,
            cfg: ctx.cfg,
            match_cache: Some(&ctx.match_cache),
        };
        let bundle = ctx.sharing.compute_or_share_element(
            &env,
            ctx.atoms,
            (node_idx, ancestor_hints),
            parent_style,
            inline_parsed,
        );

        let next_inh = flags.parent_inh()
            || old_style
                .as_ref()
                .is_some_and(|old| !inherited_visually_eq(&old.inherited, &bundle.style.inherited));
        let vars_only_changed = !next_inh
            && (flags.parent_vars_only()
                || old_style.as_ref().is_some_and(|old| {
                    !Rc::ptr_eq(
                        &old.inherited.custom_props,
                        &bundle.style.inherited.custom_props,
                    ) && *old.inherited.custom_props != *bundle.style.inherited.custom_props
                }));
        let child_blockify = compute_child_blockify(old_style.as_deref(), &bundle.style, flags);
        let has_elem_kids = node_has_element_children(ctx.dom, idx);
        let dmg = classify_damage(
            old_style.as_deref(),
            &bundle.style,
            &old_pseudos,
            &bundle.pseudos,
            has_elem_kids,
        );
        if dmg != StyleDamage::None {
            if let Some(cid) = ctx.dom.node_id_at(node_idx) {
                ctx.report.nodes.insert(cid, dmg);
            }
        }
        self.node_keys[idx] = compute_style_key_hashed(
            ctx.rules.epoch,
            bundle.rules_inline_hash,
            parent_style.map(|p| &p.inherited),
            ctx.dom.slot_container_size(node_idx),
        );
        self.computed[idx] = Some(Rc::clone(&bundle.style));
        if bundle.pseudos.iter().any(Option::is_some) {
            self.pseudos.insert(node_idx, bundle.pseudos);
        } else {
            self.pseudos.remove(&node_idx);
        }
        ctx.dom.set_slot_unit_deps(node_idx, bundle.vp_mask);
        if let Some(s) = ctx.dom.slots.get_mut(idx) {
            s.set_uses_var(bundle.uses_var);
            s.set_defines_custom_prop(bundle.defines_custom_prop);
            s.set_dirty(false);
        }
        (
            Some(bundle.style),
            next_inh,
            vars_only_changed,
            child_blockify,
        )
    }
}

fn next_ancestor_hints(
    dom: &DomArena,
    node_idx: u32,
    current_style: Option<&ComputedNodeStyle>,
    parent_hints: AncestorCascadeHints,
) -> AncestorCascadeHints {
    let flex_or_grid = match current_style {
        Some(st) if matches!(st.layout.display, krui_style::DisplayMode::Contents) => {
            parent_hints.flex_or_grid
        }
        Some(st) => st.layout.is_flex_or_grid_container(),
        None => false,
    };
    let container_dims = if dom.active_container_count == 0 {
        (None, None)
    } else {
        let own = dom.slot_container_size(node_idx);
        if own.0.is_some() || own.1.is_some() {
            own
        } else {
            parent_hints.container_dims
        }
    };
    AncestorCascadeHints {
        flex_or_grid,
        container_dims,
    }
}
