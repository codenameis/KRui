//! Two-tier `@keyframes` compilation into [`KeyframesDef`].

use crate::atoms::AtomPool;
use crate::calc_expr::CalcEvalCtx;
use crate::color_parse::ColorCtx;
use crate::computed_style::ComputedNodeStyle;
use crate::custom_props::{
    CustomPropMap, is_krui_pointer_var, substitute_var_refs, substitute_var_refs_preserving,
};
use crate::prop_layout::apply_layout_prop;
use crate::prop_paint::apply_paint_prop;
use crate::prop_text::{FontInheritCtx, apply_text_prop};
use crate::rule_index::RawKeyframesRule;
use krui_style::{
    ColorScheme, Edges, InsetEdges, KeyframeStop, KeyframesDef, LayoutPatchOp, LayoutStyle,
    PaintPatchOp, PaintStyle, TransitionCurve,
};

/// Document-level environment used when compiling `@keyframes` stop declarations.
pub(crate) struct KeyframeCompileCtx<'a> {
    pub(crate) custom_props: &'a CustomPropMap,
    pub(crate) color_scheme: ColorScheme,
    pub(crate) root_font_size: f32,
    pub(crate) viewport_width: f32,
    pub(crate) viewport_height: f32,
}

/// Converts a raw parsed `@keyframes` rule into a compiled `KeyframesDef`.
pub(crate) fn compile_keyframes_def(
    raw: &RawKeyframesRule,
    atoms: &mut AtomPool,
    ctx: &KeyframeCompileCtx<'_>,
) -> KeyframesDef {
    let base = ComputedNodeStyle::default();
    let mut stops = Vec::with_capacity(raw.stops.len());
    let mut touches_layout = false;
    let calc_ctx = CalcEvalCtx {
        em_px: ctx.root_font_size,
        rem_px: ctx.root_font_size,
        vw_px: ctx.viewport_width,
        vh_px: ctx.viewport_height,
        container_w_px: None,
        container_h_px: None,
    };

    for st in &raw.stops {
        let mut cur = base.clone();
        let mut applied: Vec<&str> = Vec::new();
        let mut easing = st
            .easing_raw
            .as_deref()
            .and_then(TransitionCurve::parse_css);
        for decl in &st.decls {
            let resolved_opt = if matches!(
                decl.name.as_str(),
                "background" | "background-image" | "background-position"
            ) {
                substitute_var_refs_preserving(&decl.value, ctx.custom_props, is_krui_pointer_var)
            } else {
                substitute_var_refs(&decl.value, ctx.custom_props)
            };
            let Some(resolved) = resolved_opt else {
                continue;
            };
            let trimmed = resolved.trim();
            if decl.name == "animation-timing-function" {
                if let Some(c) = TransitionCurve::parse_css(trimmed) {
                    easing = Some(c);
                }
                continue;
            }
            let color_ctx = ColorCtx {
                current_color: cur.paint.text_color,
                color_scheme: ctx.color_scheme,
            };
            let applied_ok = apply_text_prop(
                &decl.name,
                trimmed,
                FontInheritCtx::new(ctx.root_font_size, 400),
                calc_ctx,
                color_ctx,
                &mut cur,
            ) || apply_paint_prop(
                &decl.name, trimmed, calc_ctx, color_ctx, &mut cur,
            ) || apply_layout_prop(&decl.name, trimmed, calc_ctx, atoms, &mut cur);
            if applied_ok {
                applied.push(decl.name.as_str());
            }
        }
        if let (Some(rg), Some((sx, sy))) =
            (&mut cur.paint.radial_gradient, cur.paint.bg_size_scale)
        {
            rg.size_scale_x = sx;
            rg.size_scale_y = sy;
        }
        cur.sync_layout_dims(ctx.viewport_width);
        let paint_ops = diff_paint_ops(&base.paint, &cur.paint, &applied);
        let layout_ops = diff_layout_ops(&base.layout, &cur.layout, &applied);
        if !layout_ops.is_empty() {
            touches_layout = true;
        }
        stops.push(KeyframeStop {
            offset: st.offset,
            paint_ops,
            layout_ops,
            easing,
        });
    }
    KeyframesDef {
        name: raw.name.clone(),
        stops,
        touches_layout,
    }
}

fn has_any(applied: &[&str], names: &[&str]) -> bool {
    names.iter().any(|n| applied.contains(n))
}

fn diff_paint_ops(base: &PaintStyle, next: &PaintStyle, applied: &[&str]) -> Vec<PaintPatchOp> {
    let mut ops = Vec::new();
    if base.opacity != next.opacity || has_any(applied, &["opacity"]) {
        ops.push(PaintPatchOp::Opacity(next.opacity));
    }
    if base.background_color != next.background_color
        || has_any(applied, &["background-color", "background"])
    {
        ops.push(PaintPatchOp::BackgroundColor(next.background_color));
    }
    if base.background_gradient != next.background_gradient
        || has_any(applied, &["background-image"])
    {
        ops.push(PaintPatchOp::BackgroundGradient(next.background_gradient));
    }
    if base.radial_gradient != next.radial_gradient
        || (has_any(applied, &["background-image"]) && next.background_gradient.is_none())
    {
        ops.push(PaintPatchOp::RadialGradient(next.radial_gradient));
    }
    if base.bg_size_scale != next.bg_size_scale || has_any(applied, &["background-size"]) {
        ops.push(PaintPatchOp::BgSizeScale(next.bg_size_scale));
    }
    if base.bg_position != next.bg_position || has_any(applied, &["background-position"]) {
        ops.push(PaintPatchOp::BgPosition(next.bg_position));
    }
    if base.text_color != next.text_color || has_any(applied, &["color"]) {
        ops.push(PaintPatchOp::TextColor(next.text_color));
    }
    diff_paint_border_and_effects(base, next, applied, &mut ops);
    diff_paint_transform_ops(base, next, applied, &mut ops);
    ops
}

fn diff_paint_border_and_effects(
    base: &PaintStyle,
    next: &PaintStyle,
    applied: &[&str],
    ops: &mut Vec<PaintPatchOp>,
) {
    if base.border_color != next.border_color
        || base.border_side_colors != next.border_side_colors
        || has_any(
            applied,
            &[
                "border-color",
                "border",
                "border-top-color",
                "border-right-color",
                "border-bottom-color",
                "border-left-color",
            ],
        )
    {
        match next.border_side_colors {
            Some(cols) => ops.push(PaintPatchOp::BorderSideColors(Some(cols))),
            None => ops.push(PaintPatchOp::BorderColor(next.border_color)),
        }
    }
    if base.corner_radii != next.corner_radii || has_any(applied, &["border-radius"]) {
        ops.push(PaintPatchOp::CornerRadii(next.corner_radii));
    }
    if base.outline_color != next.outline_color || has_any(applied, &["outline-color", "outline"]) {
        ops.push(PaintPatchOp::OutlineColor(next.outline_color));
    }
    if base.outline_width != next.outline_width || has_any(applied, &["outline-width", "outline"]) {
        ops.push(PaintPatchOp::OutlineWidth(next.outline_width));
    }
    if base.outline_offset != next.outline_offset || has_any(applied, &["outline-offset"]) {
        ops.push(PaintPatchOp::OutlineOffset(next.outline_offset));
    }
    if base.shadow_stack != next.shadow_stack || has_any(applied, &["box-shadow"]) {
        ops.push(PaintPatchOp::ShadowStack(next.shadow_stack));
    }
    if base.backdrop_blur_px != next.backdrop_blur_px
        || has_any(applied, &["backdrop-filter", "-webkit-backdrop-filter"])
    {
        ops.push(PaintPatchOp::BackdropBlurPx(next.backdrop_blur_px));
    }
}

fn diff_paint_transform_ops(
    base: &PaintStyle,
    next: &PaintStyle,
    applied: &[&str],
    ops: &mut Vec<PaintPatchOp>,
) {
    if base.transform_list != next.transform_list || has_any(applied, &["transform"]) {
        ops.push(PaintPatchOp::TransformList(next.transform_list));
    }
    if base.standalone_transform.origin_x != next.standalone_transform.origin_x
        || base.standalone_transform.origin_y != next.standalone_transform.origin_y
        || has_any(applied, &["transform-origin"])
    {
        ops.push(PaintPatchOp::TransformOrigin(
            next.standalone_transform.origin_x,
            next.standalone_transform.origin_y,
        ));
    }
    let st_diff = base.standalone_transform != next.standalone_transform;
    if (st_diff
        && (base.standalone_transform.translate_x != next.standalone_transform.translate_x
            || base.standalone_transform.translate_y != next.standalone_transform.translate_y))
        || has_any(applied, &["translate"])
    {
        ops.push(PaintPatchOp::Translate(
            next.standalone_transform.translate_x,
            next.standalone_transform.translate_y,
        ));
    }
    if base.standalone_transform.rotate_deg != next.standalone_transform.rotate_deg
        || has_any(applied, &["rotate"])
    {
        ops.push(PaintPatchOp::RotateDeg(
            next.standalone_transform.rotate_deg,
        ));
    }
    if (st_diff
        && (base.standalone_transform.scale_x != next.standalone_transform.scale_x
            || base.standalone_transform.scale_y != next.standalone_transform.scale_y))
        || has_any(applied, &["scale"])
    {
        ops.push(PaintPatchOp::Scale(
            next.standalone_transform.scale_x,
            next.standalone_transform.scale_y,
        ));
    }
}

fn push_layout_if<T: Copy + PartialEq>(
    ops: &mut Vec<LayoutPatchOp>,
    a: T,
    b: T,
    force: bool,
    make: fn(T) -> LayoutPatchOp,
) {
    if a != b || force {
        ops.push(make(b));
    }
}

fn diff_layout_ops(base: &LayoutStyle, next: &LayoutStyle, applied: &[&str]) -> Vec<LayoutPatchOp> {
    let mut ops = Vec::new();
    push_layout_if(
        &mut ops,
        base.width,
        next.width,
        has_any(applied, &["width"]),
        LayoutPatchOp::Width,
    );
    push_layout_if(
        &mut ops,
        base.height,
        next.height,
        has_any(applied, &["height"]),
        LayoutPatchOp::Height,
    );
    push_layout_if(
        &mut ops,
        base.min_width,
        next.min_width,
        has_any(applied, &["min-width"]),
        LayoutPatchOp::MinWidth,
    );
    push_layout_if(
        &mut ops,
        base.min_height,
        next.min_height,
        has_any(applied, &["min-height"]),
        LayoutPatchOp::MinHeight,
    );
    push_layout_if(
        &mut ops,
        base.max_width,
        next.max_width,
        has_any(applied, &["max-width"]),
        LayoutPatchOp::MaxWidth,
    );
    push_layout_if(
        &mut ops,
        base.max_height,
        next.max_height,
        has_any(applied, &["max-height"]),
        LayoutPatchOp::MaxHeight,
    );
    diff_layout_edges_and_flex(base, next, applied, &mut ops);
    ops
}

fn diff_edges(
    ops: &mut Vec<LayoutPatchOp>,
    a: Edges,
    b: Edges,
    props: [&str; 5],
    makes: [fn(f32) -> LayoutPatchOp; 4],
    applied: &[&str],
) {
    let all = has_any(applied, &[props[0]]);
    let pairs = [
        (a.top, b.top, props[1], makes[0]),
        (a.right, b.right, props[2], makes[1]),
        (a.bottom, b.bottom, props[3], makes[2]),
        (a.left, b.left, props[4], makes[3]),
    ];
    for (av, bv, prop, make) in pairs {
        push_layout_if(ops, av, bv, all || has_any(applied, &[prop]), make);
    }
}

fn diff_inset_edges(ops: &mut Vec<LayoutPatchOp>, a: InsetEdges, b: InsetEdges, applied: &[&str]) {
    let all = has_any(applied, &["inset"]);
    let pairs = [
        (a.top, b.top, "top", LayoutPatchOp::InsetTop as fn(_) -> _),
        (
            a.right,
            b.right,
            "right",
            LayoutPatchOp::InsetRight as fn(_) -> _,
        ),
        (
            a.bottom,
            b.bottom,
            "bottom",
            LayoutPatchOp::InsetBottom as fn(_) -> _,
        ),
        (
            a.left,
            b.left,
            "left",
            LayoutPatchOp::InsetLeft as fn(_) -> _,
        ),
    ];
    for (av, bv, prop, make) in pairs {
        push_layout_if(ops, av, bv, all || has_any(applied, &[prop]), make);
    }
}

fn diff_layout_edges_and_flex(
    base: &LayoutStyle,
    next: &LayoutStyle,
    applied: &[&str],
    ops: &mut Vec<LayoutPatchOp>,
) {
    diff_inset_edges(ops, base.inset, next.inset, applied);
    diff_edges(
        ops,
        base.margin,
        next.margin,
        [
            "margin",
            "margin-top",
            "margin-right",
            "margin-bottom",
            "margin-left",
        ],
        [
            LayoutPatchOp::MarginTop,
            LayoutPatchOp::MarginRight,
            LayoutPatchOp::MarginBottom,
            LayoutPatchOp::MarginLeft,
        ],
        applied,
    );
    diff_edges(
        ops,
        base.padding,
        next.padding,
        [
            "padding",
            "padding-top",
            "padding-right",
            "padding-bottom",
            "padding-left",
        ],
        [
            LayoutPatchOp::PaddingTop,
            LayoutPatchOp::PaddingRight,
            LayoutPatchOp::PaddingBottom,
            LayoutPatchOp::PaddingLeft,
        ],
        applied,
    );
    push_layout_if(
        ops,
        base.gap,
        next.gap,
        has_any(applied, &["gap"]),
        LayoutPatchOp::Gap,
    );
    push_layout_if(
        ops,
        base.row_gap,
        next.row_gap,
        has_any(applied, &["row-gap"]),
        LayoutPatchOp::RowGap,
    );
    push_layout_if(
        ops,
        base.column_gap,
        next.column_gap,
        has_any(applied, &["column-gap"]),
        LayoutPatchOp::ColumnGap,
    );
    push_layout_if(
        ops,
        base.flex_grow,
        next.flex_grow,
        has_any(applied, &["flex-grow"]),
        LayoutPatchOp::FlexGrow,
    );
    push_layout_if(
        ops,
        base.flex_shrink,
        next.flex_shrink,
        has_any(applied, &["flex-shrink"]),
        LayoutPatchOp::FlexShrink,
    );
}
