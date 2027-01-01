//! CSS Cascade 5/6 engine: selector/container/@layer/@scope resolution, `!important` reversal,
//! `var()` substitution + IACVT fallback, two-pass context resolution, and flex/grid blockification.

mod apply;
mod context;
mod inherit_copy;
pub(super) mod reset;
pub(crate) mod reverts;

use apply::{ElementPassInput, apply_pass1_decls, apply_pass2_decls, resolve_node_custom_props};
use context::matches_container_stack;
pub(crate) use context::{default_display_for_tag, find_ancestor_container_dims};
pub(crate) use reverts::MatchedDecl;
use reverts::{CascadeKey, build_rule_cascade_key};

use crate::atoms::AtomPool;
use crate::computed_style::ComputedNodeStyle;
use crate::custom_props::CustomPropMap;
use crate::dom::DomArena;
use crate::prop_paint::anim::{finalize_animation_longhands, finalize_transition_longhands};
use crate::prop_paint::borders::sync_border_colors_current_color;
use crate::rule_index::{IndexedRule, RawDeclaration, RuleIndex};
use crate::selector_match::{MatchCache, match_complex_selector_cached};
use crate::sheet_parse::parse_inline_declarations;
use crate::{DeviceConfig, PseudoElementKind};
use krui_style::DisplayMode;
use reset::apply_all_shorthand;
use smallvec::SmallVec;
use std::rc::Rc;

pub(crate) type MatchedRuleKey = (u32, u16);

/// Shared immutable cascade environment passed across element/pseudo evaluations.
pub(crate) struct CascadeEnv<'a> {
    pub(crate) dom: &'a DomArena,
    pub(crate) rules: &'a RuleIndex,
    pub(crate) computed: &'a [Option<Rc<ComputedNodeStyle>>],
    pub(crate) empty_custom_props: &'a Rc<CustomPropMap>,
    pub(crate) root_font_size_px: f32,
    pub(crate) cfg: DeviceConfig,
    pub(crate) match_cache: Option<&'a MatchCache>,
}

/// Optional pre-walked ancestor container/flex-or-grid metadata passed by style sharing.
#[derive(Clone, Copy)]
pub(crate) struct PrecomputedAncestors {
    pub(crate) container_dims: (Option<f32>, Option<f32>),
    pub(crate) parent_flex_or_grid: bool,
}

/// Target node and optional pseudo/ancestor hints for [`build_computed_style`].
pub(crate) struct CascadeTarget {
    pub(crate) node_idx: u32,
    pub(crate) pseudo: Option<PseudoElementKind>,
    pub(crate) precomputed: Option<PrecomputedAncestors>,
}

impl CascadeTarget {
    pub(crate) const fn with_ancestors(
        node_idx: u32,
        container_dims: (Option<f32>, Option<f32>),
        parent_flex_or_grid: bool,
    ) -> Self {
        Self {
            node_idx,
            pseudo: None,
            precomputed: Some(PrecomputedAncestors {
                container_dims,
                parent_flex_or_grid,
            }),
        }
    }
}

/// Computes the complete [`ComputedNodeStyle`] for an element `node_idx` and returns
/// a compact fingerprint of the winning rule IDs for lowering-cache reuse.
pub(crate) fn compute_element_style(
    env: &CascadeEnv<'_>,
    atoms: &mut AtomPool,
    node_idx: u32,
    parent_style: Option<&ComputedNodeStyle>,
) -> (ComputedNodeStyle, Vec<u32>) {
    let inline_parsed: Vec<RawDeclaration> = {
        let inline_css = env.dom.slot_inline_css(node_idx);
        if inline_css.is_empty() {
            Vec::new()
        } else {
            parse_inline_declarations(inline_css)
        }
    };
    let (matched_rule_keys, effective_decls) =
        collect_effective_decls(env, atoms, node_idx, None, &inline_parsed);
    let style = build_computed_style(
        env,
        atoms,
        CascadeTarget {
            node_idx,
            pseudo: None,
            precomputed: None,
        },
        parent_style,
        &effective_decls,
    );
    let matched_rule_ids = matched_rule_keys.into_iter().map(|(id, _)| id).collect();
    (style, matched_rule_ids)
}

/// Completes pseudo-element cascade from pre-collected declarations.
pub(crate) fn finish_pseudo_style_from_decls(
    env: &CascadeEnv<'_>,
    atoms: &mut AtomPool,
    node_idx: u32,
    pseudo: PseudoElementKind,
    host_style: &ComputedNodeStyle,
    effective_decls: &[MatchedDecl<'_>],
) -> Option<ComputedNodeStyle> {
    if matches!(pseudo, PseudoElementKind::Before | PseudoElementKind::After)
        && !effective_decls
            .iter()
            .any(|d| d.name == "content" || d.name == "all")
    {
        return None;
    }
    let style = build_computed_style(
        env,
        atoms,
        CascadeTarget {
            node_idx,
            pseudo: Some(pseudo),
            precomputed: None,
        },
        Some(host_style),
        effective_decls,
    );
    if matches!(pseudo, PseudoElementKind::Before | PseudoElementKind::After)
        && style.content.is_none()
    {
        return None;
    }
    Some(style)
}

pub(crate) fn build_computed_style(
    env: &CascadeEnv<'_>,
    atoms: &mut AtomPool,
    target: CascadeTarget,
    parent_style: Option<&ComputedNodeStyle>,
    effective_decls: &[MatchedDecl<'_>],
) -> ComputedNodeStyle {
    let node_idx = target.node_idx;
    let slot = &env.dom.slots[node_idx as usize];
    let default_display = if target.pseudo.is_some() {
        DisplayMode::Inline
    } else {
        default_display_for_tag(atoms.as_str(slot.tag))
    };
    let mut style = ComputedNodeStyle::from_parent_inherited(
        parent_style.map(|p| &p.inherited),
        default_display,
    );
    let custom_reverted = reverts::resolve_custom_prop_reverts(effective_decls);
    let cp_decls = custom_reverted.as_deref().unwrap_or(effective_decls);
    style.inherited.custom_props = resolve_node_custom_props(cp_decls, env, parent_style);
    let parent_rtl = parent_style
        .is_some_and(|p| p.inherited.text.direction == Some(krui_style::TextDirection::Rtl));
    let var_reverted =
        reverts::resolve_all_reverts(cp_decls, &style.inherited.custom_props, parent_rtl);
    let effective_decls = var_reverted.as_deref().unwrap_or(cp_decls);

    let parent_font_sz =
        parent_style.map_or(krui_style::DEFAULT_FONT_SIZE_PX, |p| p.text.font_size);
    let container_dims = target.precomputed.map_or_else(
        || find_ancestor_container_dims(env.dom, node_idx),
        |p| p.container_dims,
    );
    let active_decls =
        resolve_active_decls_after_all(effective_decls, default_display, parent_style, &mut style);
    let pass_in = ElementPassInput {
        decls: active_decls,
        parent_font_sz,
        container_dims,
        default_display,
        parent_style,
        slot_attrs: env.dom.slot_attrs(node_idx),
    };

    apply_pass1_decls(&pass_in, env, atoms, &mut style);
    apply_pass2_decls(&pass_in, env, atoms, &mut style);

    style.sync_layout_dims(env.cfg.viewport_width);
    if style.has_deferred_calc {
        crate::calc_expr::record_vp_unit_mask(crate::calc_expr::VP_UNIT_W);
    }
    sync_border_colors_current_color(&mut style);
    style.paint.sync_computed_border_width();
    style.layout.border_style_mask = style.paint.border_style_mask;
    if style.paint.bg_size_px_mask == 0
        && let (Some(rg), Some((sx, sy))) =
            (&mut style.paint.radial_gradient, style.paint.bg_size_scale)
    {
        rg.size_scale_x = sx;
        rg.size_scale_y = sy;
    }
    finalize_transition_longhands(&mut style);
    finalize_animation_longhands(&mut style);
    style.transition_lh = None;
    style.animation_lh = None;

    // CSS Display 3 / Flexbox §4 / Grid §6.1 / CSS 2.1 §9.7 blockification.
    let parent_flex_or_grid = target.precomputed.map_or_else(
        || ancestor_is_flex_or_grid(env, node_idx, parent_style),
        |p| p.parent_flex_or_grid,
    );
    if target.pseudo.is_none() && (style.layout.position.is_out_of_flow() || parent_flex_or_grid) {
        style.layout.blockify_in_place();
    }

    style
}

fn resolve_active_decls_after_all<'a>(
    effective_decls: &'a [MatchedDecl<'a>],
    default_display: DisplayMode,
    parent_style: Option<&ComputedNodeStyle>,
    style: &mut ComputedNodeStyle,
) -> &'a [MatchedDecl<'a>] {
    let custom_snapshot = Rc::clone(&style.inherited.custom_props);
    let resolve_all_kw = |raw: &str| -> Option<String> {
        let tr = raw.trim();
        if reset::is_all_keyword(tr) {
            return Some(tr.to_owned());
        }
        if crate::css_split::contains_var_ascii(tr) {
            return match crate::custom_props::substitute_var_refs(tr, &custom_snapshot) {
                Some(sub) if reset::is_all_keyword(sub.trim()) => Some(sub.trim().to_owned()),
                _ => Some("unset".to_owned()),
            };
        }
        None
    };
    if let Some((last_all_idx, kw)) = effective_decls.iter().enumerate().rev().find_map(|(i, d)| {
        (d.name == "all")
            .then(|| resolve_all_kw(d.value))
            .flatten()
            .map(|k| (i, k))
    }) {
        for d in &effective_decls[..last_all_idx] {
            if d.name == "direction" {
                apply_preserved_direction(d.value, parent_style, &custom_snapshot, style);
            }
        }
        let _ = apply_all_shorthand(&kw, default_display, parent_style, style);
        &effective_decls[last_all_idx + 1..]
    } else {
        effective_decls
    }
}

fn apply_preserved_direction(
    raw: &str,
    parent_style: Option<&ComputedNodeStyle>,
    custom_props: &Rc<CustomPropMap>,
    style: &mut ComputedNodeStyle,
) {
    let tr = raw.trim();
    let owned;
    let val = if crate::css_split::contains_var_ascii(tr) {
        let Some(sub) = crate::custom_props::substitute_var_refs(tr, custom_props) else {
            reset::reset_single_property(
                "direction",
                true,
                DisplayMode::Inline,
                parent_style,
                style,
            );
            return;
        };
        owned = sub;
        owned.trim()
    } else {
        tr
    };
    if val.eq_ignore_ascii_case("inherit")
        || val.eq_ignore_ascii_case("unset")
        || val.eq_ignore_ascii_case("revert")
        || val.eq_ignore_ascii_case("revert-layer")
    {
        reset::reset_single_property("direction", true, DisplayMode::Inline, parent_style, style);
    } else if val.eq_ignore_ascii_case("initial") {
        reset::reset_single_property("direction", false, DisplayMode::Inline, parent_style, style);
    } else {
        let _ = crate::prop_text::apply_text_prop(
            "direction",
            val,
            crate::prop_text::FontInheritCtx::new(krui_style::DEFAULT_FONT_SIZE_PX, 400),
            crate::calc_expr::CalcEvalCtx::default(),
            crate::color_parse::ColorCtx::default(),
            style,
        );
    }
}

pub(crate) fn ancestor_is_flex_or_grid(
    env: &CascadeEnv<'_>,
    node_idx: u32,
    parent_style: Option<&ComputedNodeStyle>,
) -> bool {
    context::ancestor_is_flex_or_grid(env.dom, env.computed, node_idx, parent_style)
}

pub(crate) fn collect_effective_decls<'env, 'decls>(
    env: &CascadeEnv<'env>,
    atoms: &mut AtomPool,
    node_idx: u32,
    target_pseudo: Option<PseudoElementKind>,
    inline_parsed: &'decls [RawDeclaration],
) -> (
    SmallVec<[MatchedRuleKey; 16]>,
    SmallVec<[MatchedDecl<'decls>; 16]>,
)
where
    'env: 'decls,
{
    let mut cand_buf: SmallVec<[&IndexedRule; 32]> = SmallVec::new();
    match target_pseudo {
        None => env
            .rules
            .collect_candidates(env.dom, node_idx, env.cfg, &mut cand_buf),
        Some(pe) => {
            env.rules
                .collect_pseudo_candidates(env.dom, node_idx, pe, env.cfg, &mut cand_buf)
        }
    }

    let mut matched_rule_keys: SmallVec<[MatchedRuleKey; 16]> = SmallVec::new();
    let mut all_decls: SmallVec<[MatchedDecl<'decls>; 16]> = SmallVec::new();

    for rule in cand_buf {
        if !rule.block.containers.is_empty()
            && !matches_container_stack(env.dom, node_idx, &rule.block.containers, env.computed)
        {
            continue;
        }
        let Some(scope_prox) = match_complex_selector_cached(
            env.dom,
            atoms,
            node_idx,
            &rule.selector,
            (target_pseudo, &rule.block.scopes),
            env.match_cache,
        ) else {
            continue;
        };
        let prox_key = if rule.block.scopes.is_empty() {
            0
        } else {
            scope_prox
        };
        matched_rule_keys.push((rule.rule_id, prox_key));
        let inv_prox = u16::MAX.saturating_sub(scope_prox);
        for (d_idx, decl) in rule.block.decls.iter().enumerate() {
            let key = build_rule_cascade_key(rule, decl, inv_prox, d_idx as u32);
            all_decls.push(MatchedDecl {
                key,
                name: &decl.name,
                value: &decl.value,
            });
        }
    }

    for (d_idx, decl) in inline_parsed.iter().enumerate() {
        let key = CascadeKey {
            band: if decl.important { 4 } else { 2 },
            layer_rank: if decl.important { i32::MIN } else { i32::MAX },
            specificity: 0,
            inv_scope_prox: u16::MAX,
            source_order: u32::MAX,
            decl_order: d_idx as u32,
        };
        all_decls.push(MatchedDecl {
            key,
            name: &decl.name,
            value: &decl.value,
        });
    }

    all_decls.sort_by_key(|d| d.key);
    matched_rule_keys.sort_unstable();
    (matched_rule_keys, all_decls)
}
