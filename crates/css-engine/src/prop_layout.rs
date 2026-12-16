//! CSS box model, Flexbox, sizing, physical/logical edges, container queries, and visibility parser.

pub(super) mod grid;

use crate::atoms::AtomPool;
use crate::calc_expr::{
    parse_dim_value, parse_length_px, parse_number_expr, CalcEvalCtx, CssDimValue,
};
use crate::computed_style::ComputedNodeStyle;
use grid::{apply_grid_prop, split_top_level_ws};
use krui_style::{
    AlignItems, BoxSizing, ContainIntrinsicAxis, ContainIntrinsicSize, ContentVisibility,
    DisplayMode, FlexDirection, JustifyContent, ObjectFit, OverflowMode, PositionMode,
    ScrollbarWidth, TextDirection,
};

pub(crate) fn apply_layout_prop(
    name: &str,
    value: &str,
    ctx: CalcEvalCtx,
    atoms: &mut AtomPool,
    style: &mut ComputedNodeStyle,
) -> bool {
    if apply_grid_prop(name, value, ctx, &mut style.layout) {
        return true;
    }
    if apply_box_mode_prop(name, value, ctx, atoms, style) {
        return true;
    }
    if apply_sizing_and_inset_prop(name, value, ctx, style) {
        return true;
    }
    apply_margin_padding_flex_prop(name, value, ctx, style)
}

fn apply_box_mode_prop(
    name: &str,
    value: &str,
    ctx: CalcEvalCtx,
    atoms: &mut AtomPool,
    style: &mut ComputedNodeStyle,
) -> bool {
    let v = value.trim();
    match name {
        "display" => parse_display_mode(v).is_some_and(|d| {
            style.layout.display = d;
            style.layout.display_explicit_flex =
                matches!(d, DisplayMode::Flex | DisplayMode::InlineFlex);
            true
        }),
        "position" => parse_position_mode(v).is_some_and(|p| {
            style.layout.position = p;
            true
        }),
        "box-sizing" => apply_box_sizing_prop(v, style),
        "overflow" => parse_overflow_two(v, style),
        "overflow-x" => parse_overflow(v).is_some_and(|m| {
            style.layout.overflow_x = Some(m);
            true
        }),
        "overflow-y" => parse_overflow(v).is_some_and(|m| {
            style.layout.overflow_y = Some(m);
            true
        }),
        "z-index" => apply_z_index_prop(v, style),
        "aspect-ratio" => parse_aspect_ratio(v, ctx).is_some_and(|ar| {
            style.layout.aspect_ratio = ar;
            true
        }),
        "scrollbar-width" => ScrollbarWidth::parse_css(v).is_some_and(|sw| {
            style.layout.scrollbar_width = sw;
            true
        }),
        "object-fit" => parse_object_fit(v).is_some_and(|of| {
            style.paint.object_fit = of;
            true
        }),
        _ => apply_container_and_contain_prop(name, v, ctx, atoms, style),
    }
}

fn apply_box_sizing_prop(v: &str, style: &mut ComputedNodeStyle) -> bool {
    match v.to_ascii_lowercase().as_str() {
        "border-box" => {
            style.layout.box_sizing = BoxSizing::BorderBox;
            true
        }
        "content-box" => {
            style.layout.box_sizing = BoxSizing::ContentBox;
            true
        }
        _ => false,
    }
}

fn apply_z_index_prop(v: &str, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("auto") {
        style.layout.z_index = 0;
        style.layout.has_z_index = false;
        true
    } else if let Ok(z) = v.parse::<i32>() {
        style.layout.z_index = z;
        style.layout.has_z_index = true;
        true
    } else {
        false
    }
}

fn apply_container_and_contain_prop(
    name: &str,
    v: &str,
    ctx: CalcEvalCtx,
    atoms: &mut AtomPool,
    style: &mut ComputedNodeStyle,
) -> bool {
    match name {
        "container-type" => parse_container_type(v, style),
        "container-name" => parse_container_name(v, atoms, style),
        "container" => {
            if let Some((names_s, type_s)) = v.split_once('/') {
                let ok1 = parse_container_name(names_s.trim(), atoms, style);
                let ok2 = parse_container_type(type_s.trim(), style);
                ok1 && ok2
            } else {
                parse_container_name(v, atoms, style)
            }
        }
        "content-visibility" | "--krui-content-visibility" => parse_content_visibility(v)
            .is_some_and(|cv| {
                style.content_visibility = cv;
                true
            }),
        "contain-intrinsic-size" | "--krui-contain-intrinsic-size" => {
            parse_contain_intrinsic_size(v, ctx, &mut style.contain_intrinsic_size)
        }
        "contain-intrinsic-width" | "--krui-contain-intrinsic-width" => parse_contain_axis(v, ctx)
            .is_some_and(|a| {
                style.contain_intrinsic_size.width = a;
                true
            }),
        "contain-intrinsic-height" | "--krui-contain-intrinsic-height" => {
            parse_contain_axis(v, ctx).is_some_and(|a| {
                style.contain_intrinsic_size.height = a;
                true
            })
        }
        _ => false,
    }
}

fn apply_sizing_and_inset_prop(
    name: &str,
    value: &str,
    ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let dim_opt = parse_dim_value(value, ctx);
    match name {
        "width" | "inline-size" => dim_opt.is_some_and(|d| {
            style.deferred.width = d;
            true
        }),
        "height" | "block-size" => dim_opt.is_some_and(|d| {
            style.deferred.height = d;
            true
        }),
        "min-width" | "min-inline-size" => dim_opt.is_some_and(|d| {
            style.deferred.min_width = d;
            true
        }),
        "min-height" | "min-block-size" => dim_opt.is_some_and(|d| {
            style.deferred.min_height = d;
            true
        }),
        "max-width" | "max-inline-size" => dim_opt.is_some_and(|d| {
            style.deferred.max_width = d;
            true
        }),
        "max-height" | "max-block-size" => dim_opt.is_some_and(|d| {
            style.deferred.max_height = d;
            true
        }),
        "top" | "inset-block-start" => dim_opt.is_some_and(|d| {
            style.deferred.inset[0] = d;
            true
        }),
        "right" => dim_opt.is_some_and(|d| {
            style.deferred.inset[1] = d;
            true
        }),
        "bottom" | "inset-block-end" => dim_opt.is_some_and(|d| {
            style.deferred.inset[2] = d;
            true
        }),
        "left" => dim_opt.is_some_and(|d| {
            style.deferred.inset[3] = d;
            true
        }),
        "inset-inline-start" => dim_opt.is_some_and(|d| {
            let idx = if matches!(style.text.direction, TextDirection::Rtl) {
                1
            } else {
                3
            };
            style.deferred.inset[idx] = d;
            true
        }),
        "inset-inline-end" => dim_opt.is_some_and(|d| {
            let idx = if matches!(style.text.direction, TextDirection::Rtl) {
                3
            } else {
                1
            };
            style.deferred.inset[idx] = d;
            true
        }),
        "inset" => apply_quad_dims(value, ctx, &mut style.deferred.inset),
        "inset-inline" => apply_two_axis_dims(value, ctx, &mut style.deferred.inset, true),
        "inset-block" => apply_two_axis_dims(value, ctx, &mut style.deferred.inset, false),
        _ => false,
    }
}

fn apply_margin_padding_flex_prop(
    name: &str,
    value: &str,
    ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    if name.starts_with("margin") {
        return apply_margin_prop(name, value, ctx, style);
    }
    if name.starts_with("padding") {
        return apply_padding_prop(name, value, ctx, style);
    }
    apply_flex_gap_prop(name, value, ctx, style)
}

fn edge_side_index(suffix: &str, rtl: bool) -> Option<usize> {
    match suffix {
        "top" | "block-start" => Some(0),
        "right" => Some(1),
        "bottom" | "block-end" => Some(2),
        "left" => Some(3),
        "inline-start" => Some(if rtl { 1 } else { 3 }),
        "inline-end" => Some(if rtl { 3 } else { 1 }),
        _ => None,
    }
}

fn apply_margin_prop(
    name: &str,
    value: &str,
    ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let rtl = matches!(style.text.direction, TextDirection::Rtl);
    match name {
        "margin" => apply_quad_dims(value, ctx, &mut style.deferred.margin),
        "margin-inline" => apply_two_axis_dims(value, ctx, &mut style.deferred.margin, true),
        "margin-block" => apply_two_axis_dims(value, ctx, &mut style.deferred.margin, false),
        _ => name
            .strip_prefix("margin-")
            .and_then(|s| edge_side_index(s, rtl))
            .zip(parse_dim_value(value, ctx))
            .is_some_and(|(idx, d)| {
                style.deferred.margin[idx] = d;
                true
            }),
    }
}

fn apply_padding_prop(
    name: &str,
    value: &str,
    ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let rtl = matches!(style.text.direction, TextDirection::Rtl);
    let ok = match name {
        "padding" => apply_quad_dims(value, ctx, &mut style.deferred.padding),
        "padding-inline" => apply_two_axis_dims(value, ctx, &mut style.deferred.padding, true),
        "padding-block" => apply_two_axis_dims(value, ctx, &mut style.deferred.padding, false),
        _ => name
            .strip_prefix("padding-")
            .and_then(|s| edge_side_index(s, rtl))
            .zip(parse_dim_value(value, ctx))
            .is_some_and(|(idx, d)| {
                style.deferred.padding[idx] = d;
                true
            }),
    };
    if ok {
        style.layout.padding_explicit = true;
    }
    ok
}

fn apply_flex_gap_prop(
    name: &str,
    value: &str,
    ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let v = value.trim();
    match name {
        "flex-direction" => match v.to_ascii_lowercase().as_str() {
            "row" | "row-reverse" => {
                style.layout.flex_direction = FlexDirection::Row;
                style.layout.flex_direction_explicit = true;
                true
            }
            "column" | "column-reverse" => {
                style.layout.flex_direction = FlexDirection::Column;
                style.layout.flex_direction_explicit = true;
                true
            }
            _ => false,
        },
        "flex-wrap" => match v.to_ascii_lowercase().as_str() {
            "wrap" | "wrap-reverse" => {
                style.layout.flex_wrap = true;
                true
            }
            "nowrap" => {
                style.layout.flex_wrap = false;
                true
            }
            _ => false,
        },
        "flex-flow" => {
            let toks = split_top_level_ws(v);
            !toks.is_empty()
                && toks.into_iter().all(|t| {
                    apply_flex_gap_prop("flex-direction", t, ctx, style)
                        || apply_flex_gap_prop("flex-wrap", t, ctx, style)
                })
        }
        "flex-grow" => parse_number_expr(v, ctx)
            .filter(|n| *n >= 0.0)
            .is_some_and(|n| {
                style.layout.flex_grow = n;
                true
            }),
        "flex-shrink" => parse_number_expr(v, ctx)
            .filter(|n| *n >= 0.0)
            .is_some_and(|n| {
                style.layout.flex_shrink = n;
                true
            }),
        "flex-basis" => parse_dim_value(v, ctx).is_some_and(|d| {
            style.deferred.flex_basis = d;
            true
        }),
        "flex" => parse_flex_shorthand(v, ctx, style),
        _ => apply_align_and_gap_prop(name, v, ctx, style),
    }
}

fn apply_pair_align(
    first_prop: &str,
    second_prop: &str,
    v: &str,
    ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let toks = split_top_level_ws(v);
    let (a, b) = match toks.as_slice() {
        [a] => (*a, *a),
        [a, b] => (*a, *b),
        _ => return false,
    };
    apply_align_and_gap_prop(first_prop, a, ctx, style)
        && apply_align_and_gap_prop(second_prop, b, ctx, style)
}

fn apply_align_and_gap_prop(
    name: &str,
    v: &str,
    ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    match name {
        "justify-content" => parse_justify(v).is_some_and(|j| {
            style.layout.justify_content = j;
            true
        }),
        "align-items" => parse_align(v).is_some_and(|a| {
            style.layout.align_items = a;
            true
        }),
        "align-self" => parse_align_opt(v).is_some_and(|a| {
            style.layout.align_self = a;
            true
        }),
        "justify-items" => parse_align_opt(v).is_some_and(|a| {
            style.layout.justify_items = a;
            true
        }),
        "justify-self" => parse_align_opt(v).is_some_and(|a| {
            style.layout.justify_self = a;
            true
        }),
        "place-items" => apply_pair_align("align-items", "justify-items", v, ctx, style),
        "place-self" => apply_pair_align("align-self", "justify-self", v, ctx, style),
        "gap" => apply_gap_shorthand(v, ctx, style),
        "row-gap" => parse_gap_px(v, ctx).is_some_and(|px| {
            style.layout.row_gap = Some(px);
            true
        }),
        "column-gap" => parse_gap_px(v, ctx).is_some_and(|px| {
            style.layout.column_gap = Some(px);
            true
        }),
        _ => false,
    }
}

fn apply_gap_shorthand(v: &str, ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    let toks = split_top_level_ws(v);
    match toks.as_slice() {
        [a] => parse_gap_px(a, ctx).is_some_and(|px| {
            style.layout.gap = px;
            style.layout.row_gap = None;
            style.layout.column_gap = None;
            true
        }),
        [r, c] => {
            let (Some(rp), Some(cp)) = (parse_gap_px(r, ctx), parse_gap_px(c, ctx)) else {
                return false;
            };
            style.layout.row_gap = Some(rp);
            style.layout.column_gap = Some(cp);
            true
        }
        _ => false,
    }
}

fn parse_flex_shorthand(v: &str, ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    match v.to_ascii_lowercase().as_str() {
        "none" => {
            style.layout.flex_grow = 0.0;
            style.layout.flex_shrink = 0.0;
            style.deferred.flex_basis = CssDimValue::Auto;
            return true;
        }
        "auto" => {
            style.layout.flex_grow = 1.0;
            style.layout.flex_shrink = 1.0;
            style.deferred.flex_basis = CssDimValue::Auto;
            return true;
        }
        "initial" => {
            style.layout.flex_grow = 0.0;
            style.layout.flex_shrink = 1.0;
            style.deferred.flex_basis = CssDimValue::Auto;
            return true;
        }
        _ => {}
    }
    let toks = split_top_level_ws(v);
    match toks.as_slice() {
        [t] => {
            if let Some(grow) = parse_number_expr(t, ctx).filter(|n| *n >= 0.0) {
                style.layout.flex_grow = grow;
                style.layout.flex_shrink = 1.0;
                style.deferred.flex_basis = CssDimValue::Percent(0.0);
                return true;
            }
            if let Some(basis) = parse_dim_value(t, ctx) {
                style.layout.flex_grow = 1.0;
                style.layout.flex_shrink = 1.0;
                style.deferred.flex_basis = basis;
                return true;
            }
            false
        }
        [a, b] => {
            let Some(grow) = parse_number_expr(a, ctx).filter(|n| *n >= 0.0) else {
                return false;
            };
            if let Some(shrink) = parse_number_expr(b, ctx).filter(|n| *n >= 0.0) {
                style.layout.flex_grow = grow;
                style.layout.flex_shrink = shrink;
                style.deferred.flex_basis = CssDimValue::Percent(0.0);
                true
            } else if let Some(basis) = parse_dim_value(b, ctx) {
                style.layout.flex_grow = grow;
                style.layout.flex_shrink = 1.0;
                style.deferred.flex_basis = basis;
                true
            } else {
                false
            }
        }
        [a, b, c] => {
            let (Some(g), Some(s), Some(basis)) = (
                parse_number_expr(a, ctx).filter(|n| *n >= 0.0),
                parse_number_expr(b, ctx).filter(|n| *n >= 0.0),
                parse_dim_value(c, ctx),
            ) else {
                return false;
            };
            style.layout.flex_grow = g;
            style.layout.flex_shrink = s;
            style.deferred.flex_basis = basis;
            true
        }
        _ => false,
    }
}

fn apply_quad_dims(raw: &str, ctx: CalcEvalCtx, dst: &mut [CssDimValue; 4]) -> bool {
    let toks = split_top_level_ws(raw.trim());
    let mut vals = Vec::with_capacity(toks.len());
    for t in toks {
        let Some(d) = parse_dim_value(t, ctx) else {
            return false;
        };
        vals.push(d);
    }
    match vals.as_slice() {
        [a] => {
            *dst = [a.clone(), a.clone(), a.clone(), a.clone()];
            true
        }
        [tb, lr] => {
            *dst = [tb.clone(), lr.clone(), tb.clone(), lr.clone()];
            true
        }
        [t, lr, b] => {
            *dst = [t.clone(), lr.clone(), b.clone(), lr.clone()];
            true
        }
        [t, r, b, l] => {
            *dst = [t.clone(), r.clone(), b.clone(), l.clone()];
            true
        }
        _ => false,
    }
}

fn apply_two_axis_dims(
    raw: &str,
    ctx: CalcEvalCtx,
    dst: &mut [CssDimValue; 4],
    inline: bool,
) -> bool {
    let toks = split_top_level_ws(raw.trim());
    let (a, b) = match toks.as_slice() {
        [one] => {
            let Some(d) = parse_dim_value(one, ctx) else {
                return false;
            };
            (d.clone(), d)
        }
        [s, e] => match (parse_dim_value(s, ctx), parse_dim_value(e, ctx)) {
            (Some(da), Some(db)) => (da, db),
            _ => return false,
        },
        _ => return false,
    };
    if inline {
        dst[3] = a;
        dst[1] = b;
    } else {
        dst[0] = a;
        dst[2] = b;
    }
    true
}

fn parse_gap_px(raw: &str, ctx: CalcEvalCtx) -> Option<f32> {
    if raw.eq_ignore_ascii_case("normal") {
        return Some(0.0);
    }
    parse_length_px(raw, ctx).filter(|p| *p >= 0.0)
}

fn parse_display_mode(v: &str) -> Option<DisplayMode> {
    match v.to_ascii_lowercase().as_str() {
        "flex" => Some(DisplayMode::Flex),
        "inline-flex" => Some(DisplayMode::InlineFlex),
        "grid" => Some(DisplayMode::Grid),
        "inline-grid" => Some(DisplayMode::InlineGrid),
        "block" | "flow-root" | "list-item" | "table" => Some(DisplayMode::Block),
        "inline" => Some(DisplayMode::Inline),
        "inline-block" => Some(DisplayMode::InlineBlock),
        "contents" => Some(DisplayMode::Contents),
        "none" => Some(DisplayMode::None),
        _ => None,
    }
}

fn parse_position_mode(v: &str) -> Option<PositionMode> {
    match v.to_ascii_lowercase().as_str() {
        "static" => Some(PositionMode::Static),
        "relative" => Some(PositionMode::Relative),
        "absolute" => Some(PositionMode::Absolute),
        "fixed" => Some(PositionMode::Fixed),
        "sticky" => Some(PositionMode::Sticky),
        _ => None,
    }
}

fn parse_overflow(v: &str) -> Option<OverflowMode> {
    match v.to_ascii_lowercase().as_str() {
        "visible" => Some(OverflowMode::Visible),
        "hidden" | "clip" => Some(OverflowMode::Hidden),
        "scroll" | "auto" => Some(OverflowMode::Scroll),
        _ => None,
    }
}

fn parse_overflow_two(v: &str, style: &mut ComputedNodeStyle) -> bool {
    let toks = split_top_level_ws(v);
    match toks.as_slice() {
        [a] => parse_overflow(a).is_some_and(|m| {
            style.layout.overflow = m;
            style.layout.overflow_x = None;
            style.layout.overflow_y = None;
            true
        }),
        [x, y] => match (parse_overflow(x), parse_overflow(y)) {
            (Some(mx), Some(my)) => {
                style.layout.overflow_x = Some(mx);
                style.layout.overflow_y = Some(my);
                true
            }
            _ => false,
        },
        _ => false,
    }
}

fn parse_justify(v: &str) -> Option<JustifyContent> {
    match v.to_ascii_lowercase().as_str() {
        "flex-start" | "start" | "left" => Some(JustifyContent::FlexStart),
        "center" => Some(JustifyContent::Center),
        "flex-end" | "end" | "right" => Some(JustifyContent::FlexEnd),
        "space-between" => Some(JustifyContent::SpaceBetween),
        "space-around" => Some(JustifyContent::SpaceAround),
        "space-evenly" => Some(JustifyContent::SpaceEvenly),
        _ => None,
    }
}

fn parse_align(v: &str) -> Option<AlignItems> {
    match v.to_ascii_lowercase().as_str() {
        "stretch" | "normal" => Some(AlignItems::Stretch),
        "flex-start" | "start" | "self-start" => Some(AlignItems::FlexStart),
        "center" => Some(AlignItems::Center),
        "flex-end" | "end" | "self-end" => Some(AlignItems::FlexEnd),
        "baseline" => Some(AlignItems::Baseline),
        _ => None,
    }
}

fn parse_align_opt(v: &str) -> Option<Option<AlignItems>> {
    if v.eq_ignore_ascii_case("auto") {
        Some(None)
    } else {
        parse_align(v).map(Some)
    }
}

fn parse_aspect_ratio(v: &str, ctx: CalcEvalCtx) -> Option<Option<f32>> {
    if v.eq_ignore_ascii_case("auto") {
        return Some(None);
    }
    if let Some((w_s, h_s)) = v.split_once('/') {
        let w = parse_number_expr(w_s, ctx).filter(|n| *n > 0.0)?;
        let h = parse_number_expr(h_s, ctx).filter(|n| *n > 0.0)?;
        return Some(Some(w / h));
    }
    parse_number_expr(v, ctx).filter(|n| *n > 0.0).map(Some)
}

fn parse_object_fit(v: &str) -> Option<ObjectFit> {
    match v.to_ascii_lowercase().as_str() {
        "fill" => Some(ObjectFit::Fill),
        "contain" => Some(ObjectFit::Contain),
        "cover" => Some(ObjectFit::Cover),
        "scale-down" => Some(ObjectFit::ScaleDown),
        "none" => Some(ObjectFit::None),
        _ => None,
    }
}

fn parse_container_type(v: &str, style: &mut ComputedNodeStyle) -> bool {
    match v.to_ascii_lowercase().as_str() {
        "normal" => {
            style.container.inline_size = false;
            style.container.block_size = false;
            true
        }
        "inline-size" => {
            style.container.inline_size = true;
            style.container.block_size = false;
            true
        }
        "size" => {
            style.container.inline_size = true;
            style.container.block_size = true;
            true
        }
        _ => false,
    }
}

fn parse_container_name(v: &str, atoms: &mut AtomPool, style: &mut ComputedNodeStyle) -> bool {
    style.container.names.clear();
    if v.eq_ignore_ascii_case("none") {
        return true;
    }
    for part in v.split_whitespace() {
        style.container.names.push(atoms.intern(part));
    }
    !style.container.names.is_empty()
}

fn parse_content_visibility(v: &str) -> Option<ContentVisibility> {
    match v.to_ascii_lowercase().as_str() {
        "visible" => Some(ContentVisibility::Visible),
        "auto" => Some(ContentVisibility::Auto),
        "hidden" => Some(ContentVisibility::Hidden),
        _ => None,
    }
}

fn parse_contain_intrinsic_size(v: &str, ctx: CalcEvalCtx, out: &mut ContainIntrinsicSize) -> bool {
    let toks = split_top_level_ws(v);
    let mut axes = Vec::with_capacity(2);
    let mut i = 0;
    while i < toks.len() {
        if toks[i].eq_ignore_ascii_case("auto") {
            let Some(next) = toks.get(i + 1) else {
                return false;
            };
            let Some(px) = parse_length_px(next, ctx).filter(|p| *p >= 0.0) else {
                return false;
            };
            axes.push(ContainIntrinsicAxis::AutoLength(px));
            i += 2;
        } else if toks[i].eq_ignore_ascii_case("none") {
            axes.push(ContainIntrinsicAxis::None);
            i += 1;
        } else if let Some(px) = parse_length_px(toks[i], ctx).filter(|p| *p >= 0.0) {
            axes.push(ContainIntrinsicAxis::Length(px));
            i += 1;
        } else {
            return false;
        }
    }
    match axes.as_slice() {
        [a] => {
            out.width = *a;
            out.height = *a;
            true
        }
        [w, h] => {
            out.width = *w;
            out.height = *h;
            true
        }
        _ => false,
    }
}

fn parse_contain_axis(v: &str, ctx: CalcEvalCtx) -> Option<ContainIntrinsicAxis> {
    let toks = split_top_level_ws(v);
    match toks.as_slice() {
        [a] if a.eq_ignore_ascii_case("none") => Some(ContainIntrinsicAxis::None),
        [a] => parse_length_px(a, ctx)
            .filter(|p| *p >= 0.0)
            .map(ContainIntrinsicAxis::Length),
        [a, b] if a.eq_ignore_ascii_case("auto") => parse_length_px(b, ctx)
            .filter(|p| *p >= 0.0)
            .map(ContainIntrinsicAxis::AutoLength),
        _ => None,
    }
}
