//! Border (`width`, `style`, `color`, shorthands), `border-radius`, `outline`, and `box-shadow` parsers.

use crate::calc_expr::{parse_dim_value, parse_length_px, CalcEvalCtx, CssDimValue};
use crate::color_parse::{parse_color_with_ctx, ColorCtx};
use crate::computed_style::ComputedNodeStyle;
use crate::prop_layout::grid::split_top_level_ws;
use krui_style::{BoxShadow, Color, ShadowStack, TextDirection, MAX_BOX_SHADOW_LAYERS};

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

fn parse_border_radius_shorthand(
    v: &str,
    calc_ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let horiz = v.split('/').next().unwrap_or(v).trim();
    let toks = split_top_level_ws(horiz);
    let mut vals = Vec::with_capacity(toks.len());
    for t in toks {
        let Some(r) = parse_radius_px(t, calc_ctx) else {
            return false;
        };
        vals.push(r);
    }
    let Some([tl, tr, br, bl]) = expand_quad(&vals) else {
        return false;
    };
    style.paint.corner_radii.top_left = tl;
    style.paint.corner_radii.top_right = tr;
    style.paint.corner_radii.bottom_right = br;
    style.paint.corner_radii.bottom_left = bl;
    style.paint.border_radius = tl.max(tr).max(br).max(bl);
    true
}

fn set_corner_radius(
    v: &str,
    corner: usize,
    calc_ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let first = split_top_level_ws(v).into_iter().next().unwrap_or(v);
    let Some(r) = parse_radius_px(first, calc_ctx) else {
        return false;
    };
    let cr = &mut style.paint.corner_radii;
    match corner {
        0 => cr.top_left = r,
        1 => cr.top_right = r,
        2 => cr.bottom_right = r,
        3 => cr.bottom_left = r,
        _ => {}
    }
    style.paint.border_radius = cr.max_radius();
    true
}

fn parse_radius_px(tok: &str, calc_ctx: CalcEvalCtx) -> Option<f32> {
    if let Ok(CssDimValue::Percent(pct)) = parse_dim_value(tok, calc_ctx).ok_or(()) {
        return Some(if pct >= 50.0 { 9999.0 } else { pct * 2.0 });
    }
    parse_length_px(tok, calc_ctx).map(|v| v.max(0.0))
}

fn parse_outline_shorthand(
    v: &str,
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let toks = split_top_level_ws(v);
    if toks.is_empty() || toks.len() > 3 {
        return false;
    }
    let mut w = None;
    let mut vis = None;
    let mut col = None;
    for t in toks {
        if vis.is_none() {
            if let Some(is_vis) = is_valid_line_style(t) {
                vis = Some(is_vis);
                continue;
            }
        }
        if w.is_none() {
            if let Some(px) = parse_border_line_width(t, calc_ctx) {
                w = Some(px);
                continue;
            }
        }
        if col.is_none() {
            if let Some(c) = parse_color_with_ctx(t, color_ctx) {
                col = Some(c);
                continue;
            }
        }
        return false;
    }
    let active = vis.unwrap_or(true);
    style.paint.outline_width = if active { w.unwrap_or(3.0) } else { 0.0 };
    if let Some(c) = col {
        style.paint.outline_color = c;
    }
    true
}

fn apply_box_shadow(
    v: &str,
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.paint.box_shadow = None;
        style.paint.secondary_shadow = None;
        style.paint.shadow_stack = ShadowStack::EMPTY;
        return true;
    }
    let layers_raw = split_top_level_commas(v);
    let mut all_layers = Vec::with_capacity(layers_raw.len());
    for item in layers_raw {
        let Some(sh) = parse_single_box_shadow(item.trim(), calc_ctx, color_ctx) else {
            return false;
        };
        all_layers.push(sh);
    }
    let visible: Vec<BoxShadow> = all_layers
        .iter()
        .copied()
        .filter(|s| s.color.a > 0)
        .collect();
    let stack_slice = if all_layers.len() <= MAX_BOX_SHADOW_LAYERS {
        &all_layers
    } else {
        &visible
    };
    style.paint.shadow_stack = ShadowStack::from_layers(stack_slice);
    style.paint.box_shadow = visible.first().copied();
    style.paint.secondary_shadow = if visible.len() > 1 {
        let rest: Vec<Option<BoxShadow>> = visible[1..].iter().copied().map(Some).collect();
        BoxShadow::composite_layers(&rest)
    } else {
        None
    };
    true
}

fn parse_single_box_shadow(
    raw: &str,
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
) -> Option<BoxShadow> {
    let toks = split_top_level_ws(raw);
    let mut inset = false;
    let mut color = None;
    let mut lengths = Vec::with_capacity(4);
    for t in toks {
        if t.eq_ignore_ascii_case("inset") && !inset {
            inset = true;
        } else if let Some(px) = parse_length_px(t, calc_ctx) {
            lengths.push(px);
        } else if color.is_none() {
            color = Some(parse_color_with_ctx(t, color_ctx)?);
        } else {
            return None;
        }
    }
    if !(2..=4).contains(&lengths.len()) {
        return None;
    }
    Some(BoxShadow {
        offset_x: lengths[0],
        offset_y: lengths[1],
        blur_radius: lengths.get(2).copied().unwrap_or(0.0).max(0.0),
        spread_radius: lengths.get(3).copied().unwrap_or(0.0),
        color: color.unwrap_or(color_ctx.current_color),
        inset,
    })
}

fn parse_border_line_width(t: &str, calc_ctx: CalcEvalCtx) -> Option<f32> {
    match t.to_ascii_lowercase().as_str() {
        "thin" => Some(1.0),
        "medium" => Some(3.0),
        "thick" => Some(5.0),
        _ => parse_length_px(t, calc_ctx).filter(|v| *v >= 0.0),
    }
}

fn is_valid_line_style(t: &str) -> Option<bool> {
    match t.to_ascii_lowercase().as_str() {
        "none" | "hidden" => Some(false),
        "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" => {
            Some(true)
        }
        _ => None,
    }
}

fn expand_quad<T: Copy>(vals: &[T]) -> Option<[T; 4]> {
    match *vals {
        [a] => Some([a, a, a, a]),
        [a, b] => Some([a, b, a, b]),
        [a, b, c] => Some([a, b, c, b]),
        [a, b, c, d] => Some([a, b, c, d]),
        _ => None,
    }
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut depth = 0_u32;
    let mut start = 0_usize;
    let mut out = Vec::new();
    for (i, &b) in s.as_bytes().iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out
}
