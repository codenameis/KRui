//! Full and incremental restyle traversal, style sharing commit, and quarantine deferral.

use super::damage::{classify_damage, compute_style_key_hashed, inherited_visually_eq};
use super::pseudos::{
    compute_child_blockify, node_has_element_children, RestyleFlags, RestylePassCtx,
};
use super::sharing::{self, AncestorCascadeHints, StyleSharingCache};
use super::{fast_paths, RestyleStore};
use crate::atoms::AtomPool;
use crate::cascade::{compute_element_style, CascadeEnv};
use crate::computed_style::ComputedNodeStyle;
use crate::dom::DomArena;
use crate::rule_index::RuleIndex;
use crate::selector_match::MatchCache;
use crate::{DeviceConfig, RestyleReport, StyleDamage};
use krui_style::DEFAULT_FONT_SIZE_PX;
use smallvec::SmallVec;
use std::collections::HashMap;
use std::rc::Rc;

impl RestyleStore {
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
        let has_active_non_inh_prop = flags.parent_vars_only()
            && ctx.rules.properties.iter().any(|(name, def)| {
                !def.inherits
                    && (def.initial_value.is_some()
                        || parent_style
                            .is_some_and(|p| p.inherited.custom_props.contains_key(name)))
            });
        let var_dirty = flags.parent_vars_only()
            && (slot_ref.uses_var() || slot_ref.defines_custom_prop() || has_active_non_inh_prop);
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
            && !has_active_non_inh_prop
            && self.computed[idx].is_some();

        let (current_style, inh_changed, vars_only_changed, child_blockify) = if vars_shortcut {
            self.run_vars_only_shortcut(ctx, idx, parent_style)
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

    fn run_vars_only_shortcut(
        &mut self,
        ctx: &mut RestylePassCtx<'_, '_>,
        idx: usize,
        parent_style: Option<&Rc<ComputedNodeStyle>>,
    ) -> (Option<Rc<ComputedNodeStyle>>, bool, bool, bool) {
        let next = fast_paths::apply_vars_only_shortcut(
            self.computed[idx].as_ref(),
            parent_style,
            &mut ctx.vars_only_cache,
            &mut self.interner,
        );
        if next.is_some() {
            self.computed[idx] = next.as_ref().map(Rc::clone);
            self.record_skip();
        }
        (next, false, true, false)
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
        let inline_rc = if ctx.dom.slot_inline_css(node_idx).is_empty() {
            None
        } else {
            Some(self.parse_inline_cached(ctx.dom.slot_inline_css(node_idx)))
        };
        let inline_parsed = inline_rc.as_deref().unwrap_or(&[]);
        let env = CascadeEnv {
            dom: ctx.dom,
            rules: ctx.rules,
            computed: &self.computed,
            empty_custom_props: &self.empty_custom_props,
            root_font_size_px: if Some(node_idx) == ctx.dom.root_element {
                DEFAULT_FONT_SIZE_PX
            } else {
                ctx.root_font_size
            },
            cfg: ctx.cfg,
            match_cache: Some(&ctx.match_cache),
        };
        let bundle = ctx.sharing.compute_or_share_element(
            &env,
            ctx.atoms,
            (node_idx, ancestor_hints),
            (parent_style, inline_parsed),
            &mut self.interner,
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
        self.commit_element_bundle(ctx, node_idx, old_style.as_deref(), &bundle, parent_style);
        (
            Some(bundle.style),
            next_inh,
            vars_only_changed,
            child_blockify,
        )
    }

    fn commit_element_bundle(
        &mut self,
        ctx: &mut RestylePassCtx<'_, '_>,
        node_idx: u32,
        old_style: Option<&ComputedNodeStyle>,
        bundle: &sharing::ResolvedElementBundle,
        parent_style: Option<&Rc<ComputedNodeStyle>>,
    ) {
        let idx = node_idx as usize;
        self.node_keys[idx] = compute_style_key_hashed(
            ctx.rules.epoch,
            bundle.rules_inline_hash,
            parent_style.map(|p| &p.inherited),
            ctx.dom.slot_container_size(node_idx),
        );
        self.computed[idx] = Some(Rc::clone(&bundle.style));
        if bundle.pseudos.iter().any(Option::is_some) {
            self.pseudos.insert(node_idx, bundle.pseudos.clone());
        } else {
            self.pseudos.remove(&node_idx);
        }
        ctx.dom.set_slot_unit_deps(node_idx, bundle.vp_mask);
        if old_style.is_some_and(|old| old != bundle.style.as_ref()) {
            mark_explicit_inherit_children(ctx.dom, idx);
        }
        if let Some(s) = ctx.dom.slots.get_mut(idx) {
            s.set_uses_var((bundle.slot_flags & sharing::BUNDLE_USES_VAR) != 0);
            s.set_defines_custom_prop(
                (bundle.slot_flags & sharing::BUNDLE_DEFINES_CUSTOM_PROP) != 0,
            );
            s.set_uses_explicit_inherit(
                (bundle.slot_flags & sharing::BUNDLE_USES_EXPLICIT_INHERIT) != 0,
            );
            s.set_dirty(false);
        }
    }
}

fn mark_explicit_inherit_children(dom: &mut DomArena, parent_idx: usize) {
    let mut c = dom.slots[parent_idx].first_child();
    while let Some(ci) = c {
        let next_sib = dom.slots[ci as usize].next_sibling();
        if dom.slots[ci as usize].uses_explicit_inherit() {
            dom.slots[ci as usize].set_dirty(true);
        }
        c = next_sib;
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
