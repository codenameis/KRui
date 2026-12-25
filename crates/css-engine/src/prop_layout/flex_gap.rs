//! Flexbox, alignment, gap, and quad/two-axis edge shorthand helpers for `prop_layout`.

use super::grid::split_top_level_ws;
use super::keywords::{parse_align, parse_align_opt, parse_justify};
use crate::calc_expr::{
    parse_dim_value, parse_length_px, parse_number_expr, CalcEvalCtx, CssDimValue,
};
use crate::computed_style::ComputedNodeStyle;
use krui_style::FlexDirection;

pub(super) fn apply_flex_gap_prop(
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
                style
                    .layout
                    .explicit_flags
                    .set_flex_direction_explicit(true);
                true
            }
            "column" | "column-reverse" => {
                style.layout.flex_direction = FlexDirection::Column;
                style
                    .layout
                    .explicit_flags
                    .set_flex_direction_explicit(true);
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
            if toks.is_empty() {
                return false;
            }
            let mut staged = style.clone();
            let ok = toks.into_iter().all(|t| {
                apply_flex_gap_prop("flex-direction", t, ctx, &mut staged)
                    || apply_flex_gap_prop("flex-wrap", t, ctx, &mut staged)
            });
            if ok {
                *style = staged;
            }
            ok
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
            style.deferred_mut().flex_basis = d;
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
    let mut staged = style.clone();
    let ok = apply_align_and_gap_prop(first_prop, a, ctx, &mut staged)
        && apply_align_and_gap_prop(second_prop, b, ctx, &mut staged);
    if ok {
        *style = staged;
    }
    ok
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
            style.deferred_mut().flex_basis = CssDimValue::Auto;
            return true;
        }
        "auto" => {
            style.layout.flex_grow = 1.0;
            style.layout.flex_shrink = 1.0;
            style.deferred_mut().flex_basis = CssDimValue::Auto;
            return true;
        }
        "initial" => {
            style.layout.flex_grow = 0.0;
            style.layout.flex_shrink = 1.0;
            style.deferred_mut().flex_basis = CssDimValue::Auto;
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
                style.deferred_mut().flex_basis = CssDimValue::Percent(0.0);
                return true;
            }
            if let Some(basis) = parse_dim_value(t, ctx) {
                style.layout.flex_grow = 1.0;
                style.layout.flex_shrink = 1.0;
                style.deferred_mut().flex_basis = basis;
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
                style.deferred_mut().flex_basis = CssDimValue::Percent(0.0);
                true
            } else if let Some(basis) = parse_dim_value(b, ctx) {
                style.layout.flex_grow = grow;
                style.layout.flex_shrink = 1.0;
                style.deferred_mut().flex_basis = basis;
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
            style.deferred_mut().flex_basis = basis;
            true
        }
        _ => false,
    }
}

pub(super) fn apply_quad_dims(raw: &str, ctx: CalcEvalCtx, dst: &mut [CssDimValue; 4]) -> bool {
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

#[derive(Clone, Copy)]
pub(super) enum LogicalAxis {
    Inline { rtl: bool },
    Block,
}

pub(super) fn apply_two_axis_dims(
    raw: &str,
    ctx: CalcEvalCtx,
    dst: &mut [CssDimValue; 4],
    axis: LogicalAxis,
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
    match axis {
        LogicalAxis::Inline { rtl: true } => {
            dst[1] = a;
            dst[3] = b;
        }
        LogicalAxis::Inline { rtl: false } => {
            dst[3] = a;
            dst[1] = b;
        }
        LogicalAxis::Block => {
            dst[0] = a;
            dst[2] = b;
        }
    }
    true
}

fn parse_gap_px(raw: &str, ctx: CalcEvalCtx) -> Option<f32> {
    if raw.eq_ignore_ascii_case("normal") {
        return Some(0.0);
    }
    parse_length_px(raw, ctx).filter(|p| *p >= 0.0)
}
