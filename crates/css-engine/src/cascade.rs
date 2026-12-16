//! CSS Cascade 5/6 engine: selector/container/@layer/@scope resolution, `!important` reversal,
//! `var()` substitution + IACVT fallback, two-pass context resolution, and flex/grid blockification.

pub(super) mod reset;

use crate::atoms::{AtomId, AtomPool};
use crate::calc_expr::CalcEvalCtx;
use crate::color_parse::ColorCtx;
use crate::computed_style::ComputedNodeStyle;
use crate::custom_props::{
    is_krui_pointer_var, resolve_custom_props, substitute_var_refs, substitute_var_refs_preserving,
    CustomPropMap,
};
use crate::dom::DomArena;
use crate::media_query::ContainerQuery;
use crate::prop_layout::apply_layout_prop;
use crate::prop_paint::anim::{finalize_animation_longhands, finalize_transition_longhands};
use crate::prop_paint::apply_paint_prop;
use crate::prop_paint::borders::sync_border_colors_current_color;
use crate::prop_text::apply_text_prop;
use crate::rule_index::{IndexedRule, RawDeclaration, RuleIndex};
use crate::selector_match::{match_complex_selector_cached, MatchCache};
use crate::sheet_parse::parse_inline_declarations;
use crate::{DeviceConfig, PseudoElementKind, StyleSheetOrigin};
use krui_style::DisplayMode;
use reset::{apply_all_shorthand, is_inherited_property, reset_single_property};
use smallvec::SmallVec;
use std::collections::HashMap;
use std::rc::Rc;

/// Sort key enforcing exact CSS Cascade 5 precedence (`Ord` ascending -> later item wins).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct CascadeKey {
    /// `0=UA normal, 1=Author normal, 2=Inline normal, 3=Author !important, 4=Inline !important, 5=UA !important`.
    band: u8,
    /// Author layer rank (normal: layer idx or `i32::MAX` unlayered; `!important`: `i32::MIN` unlayered or `-layer idx`).
    layer_rank: i32,
    /// Packed `(id << 16) | (cls << 8) | tag` specificity (`0` for inline styles).
    specificity: u32,
    /// `u16::MAX - scope_proximity` so smaller proximity to `@scope` root wins.
    inv_scope_prox: u16,
    /// Monotonic stylesheet/rule encounter order.
    source_order: u32,
    /// Declaration index inside the rule block.
    decl_order: u32,
}

#[derive(Clone)]
pub(crate) struct MatchedDecl<'a> {
    key: CascadeKey,
    name: &'a str,
    pub(crate) value: &'a str,
}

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

/// Computes the complete [`ComputedNodeStyle`] for an element `node_idx` and returns
/// a compact fingerprint of the winning rule IDs for lowering-cache reuse.
pub(crate) fn compute_element_style(
    env: &CascadeEnv<'_>,
    atoms: &mut AtomPool,
    node_idx: u32,
    parent_style: Option<&ComputedNodeStyle>,
) -> (ComputedNodeStyle, Vec<u32>) {
    let inline_parsed: Vec<RawDeclaration> = {
        let slot = &env.dom.slots[node_idx as usize];
        if !slot.inline_css.is_empty() {
            parse_inline_declarations(&slot.inline_css)
        } else {
            Vec::new()
        }
    };
    let (matched_rule_keys, effective_decls) =
        collect_effective_decls(env, atoms, node_idx, None, &inline_parsed);
    let style = build_computed_style(env, atoms, node_idx, None, parent_style, &effective_decls);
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
        node_idx,
        Some(pseudo),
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
    node_idx: u32,
    target_pseudo: Option<PseudoElementKind>,
    parent_style: Option<&ComputedNodeStyle>,
    effective_decls: &[MatchedDecl<'_>],
) -> ComputedNodeStyle {
    let slot = &env.dom.slots[node_idx as usize];
    let default_display = if target_pseudo.is_some() {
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
    let container_dims = find_ancestor_container_dims(env.dom, node_idx);
    let pass_in = ElementPassInput {
        decls: effective_decls,
        parent_font_sz,
        container_dims,
        default_display,
        parent_style,
        slot,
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

    // CSS Display 3 / Flexbox §4 / Grid §6.1 / CSS 2.1 §9.7 blockification.
    let parent_flex_or_grid = ancestor_is_flex_or_grid(env, node_idx, parent_style);
    if target_pseudo.is_none() && (style.layout.position.is_out_of_flow() || parent_flex_or_grid) {
        style.layout.blockify_in_place();
    }

    style
}

pub(crate) fn ancestor_is_flex_or_grid(
    env: &CascadeEnv<'_>,
    node_idx: u32,
    parent_style: Option<&ComputedNodeStyle>,
) -> bool {
    let Some(first_parent) = parent_style else {
        return false;
    };
    if !matches!(first_parent.layout.display, DisplayMode::Contents) {
        return first_parent.layout.is_flex_or_grid_container();
    }
    let mut cursor = env.dom.slots[node_idx as usize]
        .parent
        .and_then(|p| env.dom.slots[p as usize].parent);
    while let Some(anc_idx) = cursor {
        if let Some(anc_style) = env
            .computed
            .get(anc_idx as usize)
            .and_then(|o| o.as_deref())
        {
            if !matches!(anc_style.layout.display, DisplayMode::Contents) {
                return anc_style.layout.is_flex_or_grid_container();
            }
        }
        cursor = env.dom.slots[anc_idx as usize].parent;
    }
    false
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
    let slot = &env.dom.slots[node_idx as usize];
    let mut cand_buf: SmallVec<[&IndexedRule; 32]> = SmallVec::new();
    match target_pseudo {
        None => env.rules.collect_candidates(slot, env.cfg, &mut cand_buf),
        Some(pe) => env
            .rules
            .collect_pseudo_candidates(slot, pe, env.cfg, &mut cand_buf),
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
    slot: &'a crate::dom::DomSlot,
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
                slot_attrs: &input.slot.attrs,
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
        slot_attrs: &input.slot.attrs,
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

fn is_pass1_context_prop(name: &str) -> bool {
    matches!(name, "direction" | "color-scheme" | "font-size" | "color")
}

fn is_krui_bridge_custom_prop(name: &str) -> bool {
    matches!(
        name,
        "--krui-text-box"
            | "--krui-text-box-trim"
            | "--krui-text-box-edge"
            | "--krui-line-clamp"
            | "--krui-content-visibility"
            | "--krui-contain-intrinsic-size"
            | "--krui-contain-intrinsic-width"
            | "--krui-contain-intrinsic-height"
    )
}

fn resolve_cascade_reverts<'a>(
    all_decls: SmallVec<[MatchedDecl<'a>; 16]>,
) -> SmallVec<[MatchedDecl<'a>; 16]> {
    let any_revert = all_decls.iter().any(|d| {
        !(d.name.starts_with("--") && !is_krui_bridge_custom_prop(d.name)) && {
            let kw = d.value.trim();
            kw.len() <= 12
                && (kw.eq_ignore_ascii_case("revert") || kw.eq_ignore_ascii_case("revert-layer"))
        }
    });
    if !any_revert {
        return all_decls;
    }
    let mut out: Vec<Option<MatchedDecl<'a>>> = Vec::with_capacity(all_decls.len());
    let mut by_prop: HashMap<&'a str, Vec<usize>> = HashMap::new();
    for d in all_decls {
        if d.name.starts_with("--") && !is_krui_bridge_custom_prop(d.name) {
            out.push(Some(d));
            continue;
        }
        let kw = d.value.trim();
        let is_rev_layer = kw.eq_ignore_ascii_case("revert-layer");
        let is_rev = !is_rev_layer && kw.eq_ignore_ascii_case("revert");
        if is_rev_layer || is_rev {
            let matches_scope = |entry: &MatchedDecl<'a>| {
                if is_rev_layer {
                    entry.key.band == d.key.band && entry.key.layer_rank == d.key.layer_rank
                } else {
                    entry.key.band == d.key.band
                }
            };
            if d.name == "all" {
                for indices in by_prop.values_mut() {
                    indices.retain(|&idx| {
                        let keep = out[idx].as_ref().is_none_or(|e| !matches_scope(e));
                        if !keep {
                            out[idx] = None;
                        }
                        keep
                    });
                }
            } else if let Some(indices) = by_prop.get_mut(d.name) {
                indices.retain(|&idx| {
                    let keep = out[idx].as_ref().is_none_or(|e| !matches_scope(e));
                    if !keep {
                        out[idx] = None;
                    }
                    keep
                });
            }
            continue;
        }
        let idx = out.len();
        by_prop.entry(d.name).or_default().push(idx);
        out.push(Some(d));
    }
    out.into_iter().flatten().collect()
}

fn contains_attr_ascii(s: &str) -> bool {
    s.as_bytes().windows(5).any(|w| {
        w[0].eq_ignore_ascii_case(&b'a')
            && w[1].eq_ignore_ascii_case(&b't')
            && w[2].eq_ignore_ascii_case(&b't')
            && w[3].eq_ignore_ascii_case(&b'r')
            && w[4] == b'('
    })
}

fn expand_content_attr(raw: &str, slot_attrs: &[(AtomId, String)], atoms: &mut AtomPool) -> String {
    let mut result = String::new();
    let mut rest = raw.trim();
    while !rest.is_empty() {
        rest = rest.trim_start();
        if rest.starts_with('"') || rest.starts_with('\'') {
            let q = rest.as_bytes()[0] as char;
            let mut end = 1;
            let bytes = rest.as_bytes();
            while end < bytes.len() {
                if bytes[end] == b'\\' {
                    end += 2;
                    continue;
                }
                if bytes[end] as char == q {
                    result.push_str(&rest[1..end]);
                    end += 1;
                    break;
                }
                end += 1;
            }
            rest = &rest[end.min(rest.len())..];
        } else if rest.len() >= 5
            && rest[..4].eq_ignore_ascii_case("attr")
            && rest.as_bytes()[4] == b'('
        {
            if let Some(close) = rest[5..].find(')') {
                let attr_name = rest[5..5 + close].trim();
                let ident = attr_name.split_whitespace().next().unwrap_or(attr_name);
                let atom = atoms.intern_ascii_lower(ident);
                if let Some((_, val)) = slot_attrs.iter().find(|(k, _)| *k == atom) {
                    result.push_str(val);
                }
                rest = &rest[6 + close..];
            } else {
                break;
            }
        } else {
            let next_ws = rest.find(char::is_whitespace).unwrap_or(rest.len());
            rest = &rest[next_ws..];
        }
    }
    let escaped = result.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

#[inline]
fn build_rule_cascade_key(
    rule: &IndexedRule,
    decl: &RawDeclaration,
    inv_scope_prox: u16,
    decl_order: u32,
) -> CascadeKey {
    let origin = rule.block.origin;
    let important = decl.important;
    let layer_order = rule.block.layer_order;
    let specificity = rule.selector.specificity;
    let source_order = rule.block.source_order;
    let band = match (origin, important) {
        (StyleSheetOrigin::UserAgent, false) => 0,
        (StyleSheetOrigin::Author, false) => 1,
        (StyleSheetOrigin::Author, true) => 3,
        (StyleSheetOrigin::UserAgent, true) => 5,
    };
    let layer_rank = if important {
        layer_order.map_or(i32::MIN, |idx| -(idx as i32))
    } else {
        layer_order.map_or(i32::MAX, |idx| idx as i32)
    };
    CascadeKey {
        band,
        layer_rank,
        specificity,
        inv_scope_prox,
        source_order,
        decl_order,
    }
}

fn matches_container_stack(
    dom: &DomArena,
    node_idx: u32,
    containers: &[ContainerQuery],
    computed: &[Option<Rc<ComputedNodeStyle>>],
) -> bool {
    for cq in containers {
        let mut cur = dom.slots[node_idx as usize].parent;
        let mut matched = false;
        while let Some(anc_idx) = cur {
            let slot = &dom.slots[anc_idx as usize];
            if !slot.is_alive() || !slot.is_element() {
                break;
            }
            let anc_style = computed.get(anc_idx as usize).and_then(|o| o.as_ref());
            let name_ok = cq
                .name
                .is_none_or(|req| anc_style.is_some_and(|st| st.container.names.contains(&req)));
            let (w, h) = slot.container_size;
            let is_container = (w.is_some() || h.is_some())
                || anc_style.is_some_and(|st| st.container.inline_size || st.container.block_size);
            if name_ok && is_container && cq.matches(w, h) {
                matched = true;
                break;
            }
            cur = slot.parent;
        }
        if !matched {
            return false;
        }
    }
    true
}

pub(crate) fn find_ancestor_container_dims(
    dom: &DomArena,
    node_idx: u32,
) -> (Option<f32>, Option<f32>) {
    if dom.active_container_count == 0 {
        return (None, None);
    }
    let mut cur = dom.slots[node_idx as usize].parent;
    while let Some(anc_idx) = cur {
        let slot = &dom.slots[anc_idx as usize];
        if !slot.is_alive() {
            break;
        }
        if slot.container_size.0.is_some() || slot.container_size.1.is_some() {
            return slot.container_size;
        }
        cur = slot.parent;
    }
    (None, None)
}

fn contains_var_call(s: &str) -> bool {
    s.as_bytes().windows(4).any(|w| {
        w[0].eq_ignore_ascii_case(&b'v')
            && w[1].eq_ignore_ascii_case(&b'a')
            && w[2].eq_ignore_ascii_case(&b'r')
            && w[3] == b'('
    })
}

/// HTML default display fallback matching browser / KRui semantics when no rule sets `display`.
pub(crate) fn default_display_for_tag(tag_lower: &str) -> DisplayMode {
    match tag_lower {
        "head" | "meta" | "link" | "base" | "script" | "noscript" | "style" | "title"
        | "template" => DisplayMode::None,
        "span" | "b" | "strong" | "em" | "i" | "small" | "mark" | "sub" | "sup" | "kbd"
        | "samp" | "var" | "u" | "s" | "q" | "cite" | "dfn" | "abbr" | "time" | "data"
        | "output" | "code" | "a" | "wbr" | "label" => DisplayMode::Inline,
        "button" => DisplayMode::InlineFlex,
        "input" | "select" | "textarea" | "img" | "canvas" | "video" | "svg" | "progress"
        | "meter" => DisplayMode::InlineBlock,
        "html" | "body" | "div" | "section" | "header" | "footer" | "main" | "nav" | "aside"
        | "article" | "hgroup" | "address" | "search" | "dialog" | "details" | "summary"
        | "menu" | "form" | "fieldset" | "legend" | "p" | "h1" | "h2" | "h3" | "h4" | "h5"
        | "h6" | "ul" | "ol" | "li" | "dl" | "dt" | "dd" | "figure" | "figcaption"
        | "blockquote" | "pre" | "table" | "thead" | "tbody" | "tfoot" | "tr" | "th" | "td"
        | "hr" => DisplayMode::Block,
        _ => DisplayMode::Inline,
    }
}
