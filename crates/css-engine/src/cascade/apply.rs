//! Two-pass declaration application, `var()` substitution, and `content: attr(...)` expansion.

use super::CascadeEnv;
use super::reset::{is_inherited_property, reset_single_property};
use super::reverts::{
    MatchedDecl, contains_attr_ascii, expand_content_attr, is_krui_bridge_custom_prop,
    is_pass1_context_prop,
};
use crate::atoms::{AtomId, AtomPool};
use crate::calc_expr::CalcEvalCtx;
use crate::color_parse::ColorCtx;
use crate::computed_style::ComputedNodeStyle;
use crate::css_split::contains_var_ascii;
use crate::custom_props::{
    CustomPropMap, is_krui_pointer_var, resolve_custom_props, substitute_var_refs,
    substitute_var_refs_preserving,
};
use crate::prop_layout::apply_layout_prop;
use crate::prop_paint::apply_paint_prop;
use crate::prop_text::{FontInheritCtx, apply_text_prop};
use krui_style::DisplayMode;
use smallvec::SmallVec;
use std::rc::Rc;

pub(super) struct ElementPassInput<'a> {
    pub(super) decls: &'a [MatchedDecl<'a>],
    pub(super) parent_font_sz: f32,
    pub(super) container_dims: (Option<f32>, Option<f32>),
    pub(super) default_display: DisplayMode,
    pub(super) parent_style: Option<&'a ComputedNodeStyle>,
    pub(super) slot_attrs: &'a [(AtomId, String)],
}

pub(super) fn resolve_node_custom_props(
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

pub(super) fn apply_pass1_decls(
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
        if matches!(d.name, "direction" | "color-scheme") {
            let eff_cs = style.inherited.color_scheme.unwrap_or(env.cfg.color_scheme);
            let ctx = DeclApplyCtx {
                custom_props: &custom_props,
                parent_font_sz: input.parent_font_sz,
                calc_ctx: base_calc_ctx,
                color_ctx: ColorCtx {
                    current_color: style.paint.text_color,
                    color_scheme: eff_cs,
                },
                default_display: input.default_display,
                parent_style: input.parent_style,
                slot_attrs: input.slot_attrs,
            };
            apply_standard_decl(d.name, d.value, &ctx, atoms, style);
        }
    }
    let parent_color = style.paint.text_color;
    let eff_cs = style.inherited.color_scheme.unwrap_or(env.cfg.color_scheme);
    let pass1b_ctx = DeclApplyCtx {
        custom_props: &custom_props,
        parent_font_sz: input.parent_font_sz,
        calc_ctx: base_calc_ctx,
        color_ctx: ColorCtx {
            current_color: parent_color,
            color_scheme: eff_cs,
        },
        default_display: input.default_display,
        parent_style: input.parent_style,
        slot_attrs: input.slot_attrs,
    };
    let has_font_sh = input.decls.iter().any(|d| d.name == "font");
    let saved_non_fs = has_font_sh.then_some((style.text, style.inherited.text));
    for d in input.decls {
        if matches!(d.name, "font-size" | "font" | "color") {
            apply_standard_decl(d.name, d.value, &pass1b_ctx, atoms, style);
        }
    }
    if let Some((saved_text, saved_inh)) = saved_non_fs {
        let resolved_fs = (
            style.text.font_size,
            style.inherited.font_size_px,
            style.inherited.text.font_size,
            style.inherited.text.color,
        );
        style.text = saved_text;
        style.inherited.text = saved_inh;
        style.text.font_size = resolved_fs.0;
        style.inherited.font_size_px = resolved_fs.1;
        style.inherited.text.font_size = resolved_fs.2;
        style.inherited.text.color = resolved_fs.3;
    }
}

pub(super) fn apply_pass2_decls(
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
    let resolved_fs = (
        style.text.font_size,
        style.inherited.font_size_px,
        style.inherited.text.font_size,
    );
    for d in input.decls {
        if (!d.name.starts_with("--") && !is_pass1_context_prop(d.name))
            || is_krui_bridge_custom_prop(d.name)
        {
            apply_standard_decl(d.name, d.value, &pass2_ctx, atoms, style);
            if d.name == "font" {
                style.text.font_size = resolved_fs.0;
                style.inherited.font_size_px = resolved_fs.1;
                style.inherited.text.font_size = resolved_fs.2;
            }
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

fn try_apply_css_wide_keyword(
    name: &str,
    trimmed: &str,
    ctx: &DeclApplyCtx<'_>,
    style: &mut ComputedNodeStyle,
) -> bool {
    if trimmed.eq_ignore_ascii_case("inherit") {
        reset_single_property(name, true, ctx.default_display, ctx.parent_style, style);
        true
    } else if trimmed.eq_ignore_ascii_case("initial") {
        reset_single_property(name, false, ctx.default_display, ctx.parent_style, style);
        true
    } else if trimmed.eq_ignore_ascii_case("unset")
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
        true
    } else {
        false
    }
}

fn apply_standard_decl(
    name: &str,
    raw_value: &str,
    ctx: &DeclApplyCtx<'_>,
    atoms: &mut AtomPool,
    style: &mut ComputedNodeStyle,
) {
    let trimmed = raw_value.trim();
    if try_apply_css_wide_keyword(name, trimmed, ctx, style) {
        return;
    }

    let has_var = contains_var_ascii(trimmed);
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
        if try_apply_css_wide_keyword(name, sub_tr, ctx, style) {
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

    let parent_font_weight = ctx.parent_style.map_or(400, |p| p.text.font_weight);
    let applied = apply_text_prop(
        name,
        final_val,
        FontInheritCtx::new(ctx.parent_font_sz, parent_font_weight),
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
