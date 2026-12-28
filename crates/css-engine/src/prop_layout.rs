//! CSS box model, Flexbox, sizing, physical/logical edges, container queries, and visibility parser.

mod flex_gap;
pub(super) mod grid;
mod keywords;

use crate::atoms::AtomPool;
use crate::calc_expr::{CalcEvalCtx, CssDimValue, parse_dim_value};
use crate::computed_style::ComputedNodeStyle;
use flex_gap::{
    LogicalAxis, apply_flex_gap_prop, apply_quad_dims_with, apply_two_axis_dims_with,
    parse_padding_dim,
};
use grid::apply_grid_prop;
use keywords::{
    parse_aspect_ratio, parse_contain_axis, parse_contain_intrinsic_size, parse_container_name,
    parse_container_type, parse_content_visibility, parse_display_mode, parse_object_fit,
    parse_overflow, parse_overflow_two, parse_position_mode,
};
use krui_style::{BoxSizing, DisplayMode, ScrollbarWidth, TextDirection};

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
            style
                .layout
                .explicit_flags
                .set_display_explicit_flex(matches!(
                    d,
                    DisplayMode::Flex | DisplayMode::InlineFlex
                ));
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
                let mut staged = style.clone();
                let ok1 = parse_container_name(names_s.trim(), atoms, &mut staged);
                let ok2 = parse_container_type(type_s.trim(), &mut staged);
                if ok1 && ok2 {
                    *style = staged;
                    true
                } else {
                    false
                }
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
    match name {
        "inset" => {
            return apply_quad_dims_with(
                value,
                ctx,
                &mut style.deferred_mut().inset,
                parse_dim_value,
            );
        }
        "inset-inline" => {
            let rtl = matches!(style.text.direction, TextDirection::Rtl);
            return apply_two_axis_dims_with(
                value,
                ctx,
                &mut style.deferred_mut().inset,
                LogicalAxis::Inline { rtl },
                parse_dim_value,
            );
        }
        "inset-block" => {
            return apply_two_axis_dims_with(
                value,
                ctx,
                &mut style.deferred_mut().inset,
                LogicalAxis::Block,
                parse_dim_value,
            );
        }
        _ => {}
    }
    let Some(dim) = parse_dim_value(value, ctx) else {
        return false;
    };
    if apply_sizing_prop(name, &dim, style) {
        return true;
    }
    apply_single_inset_prop(name, dim, style)
}

fn apply_sizing_prop(name: &str, dim: &CssDimValue, style: &mut ComputedNodeStyle) -> bool {
    let non_neg = match dim {
        CssDimValue::Px(v) | CssDimValue::Percent(v) => v.is_finite() && *v >= 0.0,
        _ => true,
    };
    if !non_neg {
        return false;
    }
    let d = style.deferred_mut();
    let slot = match name {
        "width" | "inline-size" => &mut d.width,
        "height" | "block-size" => &mut d.height,
        "min-width" | "min-inline-size" => &mut d.min_width,
        "min-height" | "min-block-size" => &mut d.min_height,
        "max-width" | "max-inline-size" => &mut d.max_width,
        "max-height" | "max-block-size" => &mut d.max_height,
        _ => return false,
    };
    *slot = dim.clone();
    true
}

fn apply_single_inset_prop(name: &str, dim: CssDimValue, style: &mut ComputedNodeStyle) -> bool {
    let rtl = matches!(style.text.direction, TextDirection::Rtl);
    let idx = match name {
        "top" | "inset-block-start" => 0,
        "right" => 1,
        "bottom" | "inset-block-end" => 2,
        "left" => 3,
        "inset-inline-start" => {
            if rtl {
                1
            } else {
                3
            }
        }
        "inset-inline-end" => {
            if rtl {
                3
            } else {
                1
            }
        }
        _ => return false,
    };
    style.deferred_mut().inset[idx] = dim;
    true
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
        "margin" => apply_quad_dims_with(
            value,
            ctx,
            &mut style.deferred_mut().margin,
            parse_dim_value,
        ),
        "margin-inline" => apply_two_axis_dims_with(
            value,
            ctx,
            &mut style.deferred_mut().margin,
            LogicalAxis::Inline { rtl },
            parse_dim_value,
        ),
        "margin-block" => apply_two_axis_dims_with(
            value,
            ctx,
            &mut style.deferred_mut().margin,
            LogicalAxis::Block,
            parse_dim_value,
        ),
        _ => name
            .strip_prefix("margin-")
            .and_then(|s| edge_side_index(s, rtl))
            .zip(parse_dim_value(value, ctx))
            .is_some_and(|(idx, d)| {
                style.deferred_mut().margin[idx] = d;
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
        "padding" => apply_quad_dims_with(
            value,
            ctx,
            &mut style.deferred_mut().padding,
            parse_padding_dim,
        ),
        "padding-inline" => apply_two_axis_dims_with(
            value,
            ctx,
            &mut style.deferred_mut().padding,
            LogicalAxis::Inline { rtl },
            parse_padding_dim,
        ),
        "padding-block" => apply_two_axis_dims_with(
            value,
            ctx,
            &mut style.deferred_mut().padding,
            LogicalAxis::Block,
            parse_padding_dim,
        ),
        _ => name
            .strip_prefix("padding-")
            .and_then(|s| edge_side_index(s, rtl))
            .zip(parse_padding_dim(value, ctx))
            .is_some_and(|(idx, d)| {
                style.deferred_mut().padding[idx] = d;
                true
            }),
    };
    if ok {
        style.layout.explicit_flags.set_padding_explicit(true);
    }
    ok
}
