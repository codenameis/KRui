//! CSS Cascade 5/6 engine: selector/container/@layer/@scope resolution, `!important` reversal,
//! `var()` substitution + IACVT fallback, two-pass context resolution, and flex/grid blockification.

mod context;
pub(super) mod reset;
mod reverts;

use context::{contains_var_call, matches_container_stack};
pub(crate) use context::{default_display_for_tag, find_ancestor_container_dims};
pub(crate) use reverts::MatchedDecl;
use reverts::{
    build_rule_cascade_key, contains_attr_ascii, expand_content_attr, is_krui_bridge_custom_prop,
    is_pass1_context_prop, resolve_cascade_reverts, CascadeKey,
};

use crate::atoms::{AtomId, AtomPool};
use crate::calc_expr::CalcEvalCtx;
use crate::color_parse::ColorCtx;
use crate::computed_style::ComputedNodeStyle;
use crate::custom_props::{
    is_krui_pointer_var, resolve_custom_props, substitute_var_refs, substitute_var_refs_preserving,
    CustomPropMap,
};
use crate::dom::DomArena;
use crate::prop_layout::apply_layout_prop;
use crate::prop_paint::anim::{finalize_animation_longhands, finalize_transition_longhands};
use crate::prop_paint::apply_paint_prop;
use crate::prop_paint::borders::sync_border_colors_current_color;
use crate::prop_text::apply_text_prop;
use crate::rule_index::{IndexedRule, RawDeclaration, RuleIndex};
use crate::selector_match::{match_complex_selector_cached, MatchCache};
use crate::sheet_parse::parse_inline_declarations;
use crate::{DeviceConfig, PseudoElementKind};
use krui_style::DisplayMode;
use reset::{apply_all_shorthand, is_inherited_property, reset_single_property};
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
    style.inherited.custom_props = resolve_node_custom_props(effective_decls, env, parent_style);

    let parent_font_sz =
        parent_style.map_or(krui_style::DEFAULT_FONT_SIZE_PX, |p| p.text.font_size);
    let container_dims = target.precomputed.map_or_else(
        || find_ancestor_container_dims(env.dom, node_idx),
        |p| p.container_dims,
    );
    let pass_in = ElementPassInput {
        decls: effective_decls,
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
    if let (Some(rg), Some((sx, sy))) =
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
    let effective = resolve_cascade_reverts(all_decls);
    matched_rule_keys.sort_unstable();
    (matched_rule_keys, effective)
}

struct ElementPassInput<'a> {
    decls: &'a [MatchedDecl<'a>],
    parent_font_sz: f32,
    container_dims: (Option<f32>, Option<f32>),
    default_display: DisplayMode,
    parent_style: Option<&'a ComputedNodeStyle>,
    slot_attrs: &'a [(AtomId, String)],
}

fn resolve_node_custom_props(
    decls: &[MatchedDecl<'_>],
    env: &CascadeEnv<'_>,
    parent_style: Option<&ComputedNodeStyle>,
) -> Rc<CustomPropMap> {
    let mut local_custom: SmallVec<[(&str, &str); 8]> = SmallVec::new();
    for d in decls {
        if d.name.starts_with("--") {
            local_custom.push((d.name, d.value));
        }
    }
    resolve_custom_props(
        parent_style.map(|p| &p.inherited.custom_props),
        &env.rules.properties,
        &local_custom,
        env.empty_custom_props,
    )
}

fn apply_pass1_decls(
    input: &ElementPassInput<'_>,
    env: &CascadeEnv<'_>,
    atoms: &mut AtomPool,
    style: &mut ComputedNodeStyle,
) {
    let base_calc_ctx = CalcEvalCtx {
        em_px: input.parent_font_sz,
        rem_px: env.root_font_size_px,
        vw_px: env.cfg.viewport_width,
        vh_px: env.cfg.viewport_height,
        container_w_px: input.container_dims.0,
        container_h_px: input.container_dims.1,
    };
    let custom_props = Rc::clone(&style.inherited.custom_props);
    for d in input.decls {
        if d.name == "all" {
            let _ = apply_all_shorthand(
                d.value.trim(),
                input.default_display,
                input.parent_style,
                style,
            );
        } else if is_pass1_context_prop(d.name) {
            let eff_cs = style.inherited.color_scheme.unwrap_or(env.cfg.color_scheme);
            let col_ctx = ColorCtx {
                current_color: style.paint.text_color,
                color_scheme: eff_cs,
            };
            let ctx = DeclApplyCtx {
                custom_props: &custom_props,
                parent_font_sz: input.parent_font_sz,
                calc_ctx: base_calc_ctx,
                color_ctx: col_ctx,
                default_display: input.default_display,
                parent_style: input.parent_style,
                slot_attrs: input.slot_attrs,
            };
            apply_standard_decl(d.name, d.value, &ctx, atoms, style);
        }
    }
}

fn apply_pass2_decls(
    input: &ElementPassInput<'_>,
    env: &CascadeEnv<'_>,
    atoms: &mut AtomPool,
    style: &mut ComputedNodeStyle,
) {
    let elem_calc_ctx = CalcEvalCtx {
        em_px: style.text.font_size,
        rem_px: env.root_font_size_px,
        vw_px: env.cfg.viewport_width,
        vh_px: env.cfg.viewport_height,
        container_w_px: input.container_dims.0,
        container_h_px: input.container_dims.1,
    };
    let eff_cs = style.inherited.color_scheme.unwrap_or(env.cfg.color_scheme);
    let elem_color_ctx = ColorCtx {
        current_color: style.paint.text_color,
        color_scheme: eff_cs,
    };
    let custom_snapshot = Rc::clone(&style.inherited.custom_props);
    let pass2_ctx = DeclApplyCtx {
        custom_props: &custom_snapshot,
        parent_font_sz: input.parent_font_sz,
        calc_ctx: elem_calc_ctx,
        color_ctx: elem_color_ctx,
        default_display: input.default_display,
        parent_style: input.parent_style,
        slot_attrs: input.slot_attrs,
    };
    for d in input.decls {
        if d.name == "all" {
            let _ = apply_all_shorthand(
                d.value.trim(),
                input.default_display,
                input.parent_style,
                style,
            );
        } else if (!d.name.starts_with("--") && !is_pass1_context_prop(d.name))
            || is_krui_bridge_custom_prop(d.name)
        {
            apply_standard_decl(d.name, d.value, &pass2_ctx, atoms, style);
        }
    }
}

struct DeclApplyCtx<'a> {
    custom_props: &'a CustomPropMap,
    parent_font_sz: f32,
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
    default_display: DisplayMode,
    parent_style: Option<&'a ComputedNodeStyle>,
    slot_attrs: &'a [(AtomId, String)],
}

fn apply_standard_decl(
    name: &str,
    raw_value: &str,
    ctx: &DeclApplyCtx<'_>,
    atoms: &mut AtomPool,
    style: &mut ComputedNodeStyle,
) {
    let trimmed = raw_value.trim();
    if trimmed.eq_ignore_ascii_case("inherit") {
        reset_single_property(name, true, ctx.default_display, ctx.parent_style, style);
        return;
    }
    if trimmed.eq_ignore_ascii_case("initial") {
        reset_single_property(name, false, ctx.default_display, ctx.parent_style, style);
        return;
    }
    if trimmed.eq_ignore_ascii_case("unset")
        || trimmed.eq_ignore_ascii_case("revert")
        || trimmed.eq_ignore_ascii_case("revert-layer")
    {
        reset_single_property(
            name,
            is_inherited_property(name),
            ctx.default_display,
            ctx.parent_style,
            style,
        );
        return;
    }

    let has_var = contains_var_call(trimmed);
    let substituted_owned: String;
    let effective_val = if has_var {
        let Some(sub) = substitute_value_preserving_pointer(name, trimmed, ctx.custom_props) else {
            reset_single_property(
                name,
                is_inherited_property(name),
                ctx.default_display,
                ctx.parent_style,
                style,
            );
            return;
        };
        substituted_owned = sub;
        let sub_tr = substituted_owned.trim();
        if sub_tr.is_empty() {
            reset_single_property(
                name,
                is_inherited_property(name),
                ctx.default_display,
                ctx.parent_style,
                style,
            );
            return;
        }
        sub_tr
    } else {
        trimmed
    };

    let content_expanded;
    let final_val = if name == "content" && contains_attr_ascii(effective_val) {
        content_expanded = expand_content_attr(effective_val, ctx.slot_attrs, atoms);
        content_expanded.as_str()
    } else {
        effective_val
    };

    let applied = apply_text_prop(
        name,
        final_val,
        ctx.parent_font_sz,
        ctx.calc_ctx,
        ctx.color_ctx,
        style,
    ) || apply_paint_prop(name, final_val, ctx.calc_ctx, ctx.color_ctx, style)
        || apply_layout_prop(name, final_val, ctx.calc_ctx, atoms, style);

    if !applied && has_var {
        reset_single_property(
            name,
            is_inherited_property(name),
            ctx.default_display,
            ctx.parent_style,
            style,
        );
    }
}

fn substitute_value_preserving_pointer(
    prop_name: &str,
    raw: &str,
    props: &CustomPropMap,
) -> Option<String> {
    let preserve_ptr = matches!(
        prop_name,
        "background" | "background-image" | "background-position"
    ) && (raw.contains("--krui-pointer-") || raw.contains("--krui-hover-"));
    if !preserve_ptr {
        return substitute_var_refs(raw, props);
    }
    substitute_var_refs_preserving(raw, props, is_krui_pointer_var)
}
