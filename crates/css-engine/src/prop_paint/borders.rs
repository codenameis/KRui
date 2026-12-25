//! Border (`width`, `style`, `color`, shorthands), `border-radius`, `outline`, and `box-shadow` parsers.

mod radius_shadow;

use self::radius_shadow::{
    apply_box_shadow, expand_quad, is_valid_line_style, parse_border_line_width,
    parse_border_radius_shorthand, parse_outline_shorthand, set_corner_radius,
};
use crate::calc_expr::{parse_length_px, CalcEvalCtx};
use crate::color_parse::{parse_color_with_ctx, ColorCtx};
use crate::computed_style::ComputedNodeStyle;
use crate::prop_layout::grid::split_top_level_ws;
use krui_style::{Color, TextDirection};

pub(crate) fn apply_border_or_shadow_prop(
    name: &str,
    value: &str,
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let v = value.trim();
    match name {
        "border" => parse_border_all(v, 0x0F, calc_ctx, color_ctx, style),
        "border-top" => parse_border_all(v, 0x01, calc_ctx, color_ctx, style),
        "border-right" => parse_border_all(v, 0x02, calc_ctx, color_ctx, style),
        "border-bottom" => parse_border_all(v, 0x04, calc_ctx, color_ctx, style),
        "border-left" => parse_border_all(v, 0x08, calc_ctx, color_ctx, style),
        "border-inline" => parse_border_all(v, 0x0A, calc_ctx, color_ctx, style),
        "border-block" => parse_border_all(v, 0x05, calc_ctx, color_ctx, style),
        "border-inline-start" => {
            let mask = if is_rtl(style) { 0x02 } else { 0x08 };
            parse_border_all(v, mask, calc_ctx, color_ctx, style)
        }
        "border-inline-end" => {
            let mask = if is_rtl(style) { 0x08 } else { 0x02 };
            parse_border_all(v, mask, calc_ctx, color_ctx, style)
        }
        "border-width" => parse_quad_border_width(v, calc_ctx, style),
        "border-top-width" => set_side_width(v, 0, calc_ctx, style),
        "border-right-width" => set_side_width(v, 1, calc_ctx, style),
        "border-bottom-width" => set_side_width(v, 2, calc_ctx, style),
        "border-left-width" => set_side_width(v, 3, calc_ctx, style),
        "border-style" => parse_quad_border_style(v, style),
        "border-top-style" => set_side_style(v, 0, style),
        "border-right-style" => set_side_style(v, 1, style),
        "border-bottom-style" => set_side_style(v, 2, style),
        "border-left-style" => set_side_style(v, 3, style),
        "border-color" => parse_quad_border_color(v, color_ctx, style),
        "border-top-color" => set_side_color(v, 0, color_ctx, style),
        "border-right-color" => set_side_color(v, 1, color_ctx, style),
        "border-bottom-color" => set_side_color(v, 2, color_ctx, style),
        "border-left-color" => set_side_color(v, 3, color_ctx, style),
        "border-radius" => parse_border_radius_shorthand(v, calc_ctx, style),
        "border-top-left-radius" | "border-start-start-radius" => {
            set_corner_radius(v, 0, calc_ctx, style)
        }
        "border-top-right-radius" | "border-start-end-radius" => {
            set_corner_radius(v, 1, calc_ctx, style)
        }
        "border-bottom-right-radius" | "border-end-end-radius" => {
            set_corner_radius(v, 2, calc_ctx, style)
        }
        "border-bottom-left-radius" | "border-end-start-radius" => {
            set_corner_radius(v, 3, calc_ctx, style)
        }
        "outline" => parse_outline_shorthand(v, calc_ctx, color_ctx, style),
        "outline-width" => parse_border_line_width(v, calc_ctx).is_some_and(|px| {
            style.paint.outline_width = px.max(0.0);
            true
        }),
        "outline-offset" => parse_length_px(v, calc_ctx).is_some_and(|px| {
            style.paint.outline_offset = px;
            true
        }),
        "outline-color" => parse_color_with_ctx(v, color_ctx).is_some_and(|c| {
            style.paint.outline_color = c;
            true
        }),
        "outline-style" => {
            if v.eq_ignore_ascii_case("none") {
                style.paint.outline_width = 0.0;
                true
            } else {
                is_valid_line_style(v).is_some()
            }
        }
        "box-shadow" => apply_box_shadow(v, calc_ctx, color_ctx, style),
        _ => false,
    }
}

#[inline]
fn is_rtl(style: &ComputedNodeStyle) -> bool {
    matches!(style.text.direction, TextDirection::Rtl)
}

fn parse_border_all(
    v: &str,
    side_mask: u8,
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let toks = split_top_level_ws(v);
    if toks.is_empty() || toks.len() > 3 {
        return false;
    }
    let mut width_px: Option<f32> = None;
    let mut active: Option<bool> = None;
    let mut color: Option<Color> = None;

    for t in toks {
        if active.is_none() {
            if let Some(is_vis) = is_valid_line_style(t) {
                active = Some(is_vis);
                continue;
            }
        }
        if width_px.is_none() {
            if let Some(px) = parse_border_line_width(t, calc_ctx) {
                width_px = Some(px);
                continue;
            }
        }
        if color.is_none() {
            if let Some(c) = parse_color_with_ctx(t, color_ctx) {
                color = Some(c);
                continue;
            }
        }
        return false;
    }

    let is_active = active.unwrap_or(false);
    let final_w = if is_active {
        width_px.unwrap_or(3.0) // CSS medium border width is 3px when style set without width
    } else {
        0.0
    };
    let final_c = color.unwrap_or(color_ctx.current_color);
    if color.is_some() {
        style.border_color_explicit_mask |= side_mask & 0x0F;
    } else {
        style.border_color_explicit_mask &= !(side_mask & 0x0F);
    }

    for side in 0..4 {
        if (side_mask & (1 << side)) != 0 {
            apply_side_style_bit(style, side, is_active);
            apply_side_width_px(style, side, final_w);
            apply_side_color_val(style, side, final_c);
        }
    }
    sync_border_summary(style);
    true
}

fn parse_quad_border_width(v: &str, calc_ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    let toks = split_top_level_ws(v);
    let mut vals = Vec::with_capacity(toks.len());
    for t in toks {
        let Some(w) = parse_border_line_width(t, calc_ctx) else {
            return false;
        };
        vals.push(w);
    }
    let Some([t, r, b, l]) = expand_quad(&vals) else {
        return false;
    };
    apply_side_width_px(style, 0, t);
    apply_side_width_px(style, 1, r);
    apply_side_width_px(style, 2, b);
    apply_side_width_px(style, 3, l);
    sync_border_summary(style);
    true
}

fn set_side_width(
    v: &str,
    side: usize,
    calc_ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let Some(px) = parse_border_line_width(v, calc_ctx) else {
        return false;
    };
    apply_side_width_px(style, side, px);
    sync_border_summary(style);
    true
}

fn parse_quad_border_style(v: &str, style: &mut ComputedNodeStyle) -> bool {
    let toks = split_top_level_ws(v);
    let mut vals = Vec::with_capacity(toks.len());
    for t in toks {
        let Some(vis) = is_valid_line_style(t) else {
            return false;
        };
        vals.push(vis);
    }
    let Some([t, r, b, l]) = expand_quad(&vals) else {
        return false;
    };
    apply_side_style_bit(style, 0, t);
    apply_side_style_bit(style, 1, r);
    apply_side_style_bit(style, 2, b);
    apply_side_style_bit(style, 3, l);
    sync_border_summary(style);
    true
}

fn set_side_style(v: &str, side: usize, style: &mut ComputedNodeStyle) -> bool {
    let Some(active) = is_valid_line_style(v) else {
        return false;
    };
    apply_side_style_bit(style, side, active);
    sync_border_summary(style);
    true
}

fn parse_quad_border_color(v: &str, color_ctx: ColorCtx, style: &mut ComputedNodeStyle) -> bool {
    let toks = split_top_level_ws(v);
    let mut vals = Vec::with_capacity(toks.len());
    for t in toks {
        let Some(c) = parse_color_with_ctx(t, color_ctx) else {
            return false;
        };
        vals.push(c);
    }
    let Some([t, r, b, l]) = expand_quad(&vals) else {
        return false;
    };
    apply_side_color_val(style, 0, t);
    apply_side_color_val(style, 1, r);
    apply_side_color_val(style, 2, b);
    apply_side_color_val(style, 3, l);
    style.border_color_explicit_mask |= 0x0F;
    true
}

fn set_side_color(
    v: &str,
    side: usize,
    color_ctx: ColorCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    if v.eq_ignore_ascii_case("currentcolor") {
        style.border_color_explicit_mask &= !(1_u8 << side);
        apply_side_color_val(style, side, color_ctx.current_color);
        return true;
    }
    let Some(c) = parse_color_with_ctx(v, color_ctx) else {
        return false;
    };
    style.border_color_explicit_mask |= 1_u8 << side;
    apply_side_color_val(style, side, c);
    true
}

fn apply_side_style_bit(style: &mut ComputedNodeStyle, side: usize, active: bool) {
    let bit = 1_u8 << side;
    if active {
        style.paint.border_style_mask |= bit;
        style.layout.border_style_mask |= bit;
    } else {
        style.paint.border_style_mask &= !bit;
        style.layout.border_style_mask &= !bit;
    }
}

fn apply_side_width_px(style: &mut ComputedNodeStyle, side: usize, px: f32) {
    let mut edges = style.layout.raw_border_edges();
    match side {
        0 => edges.top = px,
        1 => edges.right = px,
        2 => edges.bottom = px,
        3 => edges.left = px,
        _ => {}
    }
    if (edges.top - edges.right).abs() < 1e-4
        && (edges.top - edges.bottom).abs() < 1e-4
        && (edges.top - edges.left).abs() < 1e-4
    {
        style.layout.border_edges = None;
        style.layout.border_width = edges.top;
    } else {
        style.layout.border_edges = Some(edges);
        style.layout.border_width = edges.top.max(edges.right).max(edges.bottom).max(edges.left);
    }
}

fn apply_side_color_val(style: &mut ComputedNodeStyle, side: usize, c: Color) {
    let mut sides = style
        .paint
        .border_side_colors
        .unwrap_or([style.paint.border_color; 4]);
    sides[side] = c;
    if sides[0] == sides[1] && sides[0] == sides[2] && sides[0] == sides[3] {
        style.paint.border_color = sides[0];
        style.paint.border_side_colors = None;
    } else {
        style.paint.border_color = sides[0];
        style.paint.border_side_colors = Some(sides);
    }
}

fn sync_border_summary(style: &mut ComputedNodeStyle) {
    let raw = style.layout.raw_border_edges();
    let max_raw = raw.top.max(raw.right).max(raw.bottom).max(raw.left);
    style.paint.raw_border_width = max_raw;
    style.paint.sync_computed_border_width();
    style.layout.border_style_mask = style.paint.border_style_mask;
}

/// Resolves active border sides with no explicit color to `currentColor` (`text_color`).
pub(crate) fn sync_border_colors_current_color(style: &mut ComputedNodeStyle) {
    if style.paint.border_style_mask == 0 && style.border_color_explicit_mask == 0 {
        return;
    }
    let missing_mask = (!style.border_color_explicit_mask) & 0x0F;
    if missing_mask == 0 {
        return;
    }
    let cc = style.paint.text_color;
    for side in 0..4 {
        if (missing_mask & (1 << side)) != 0 {
            apply_side_color_val(style, side, cc);
        }
    }
}
