//! `border-radius`, `outline`, `box-shadow`, and border token parsers.

use crate::calc_expr::{parse_dim_value, parse_length_px, CalcEvalCtx, CssDimValue};
use crate::color_parse::{parse_color_with_ctx, ColorCtx};
use crate::computed_style::ComputedNodeStyle;
use crate::prop_layout::grid::split_top_level_ws;
use krui_style::{BoxShadow, ShadowStack, MAX_BOX_SHADOW_LAYERS};

pub(super) fn parse_border_radius_shorthand(
    v: &str,
    calc_ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let horiz = v.split('/').next().unwrap_or(v).trim();
    let toks = split_top_level_ws(horiz);
    let mut vals = Vec::with_capacity(toks.len());
    for t in toks {
        let Some(r) = parse_radius_val(t, calc_ctx) else {
            return false;
        };
        vals.push(r);
    }
    let Some([tl, tr, br, bl]) = expand_quad(&vals) else {
        return false;
    };
    let mut mask = 0_u8;
    for (i, &(_, is_pct)) in [tl, tr, br, bl].iter().enumerate() {
        if is_pct {
            mask |= 1_u8 << i;
        }
    }
    style.paint.corner_radii.top_left = tl.0;
    style.paint.corner_radii.top_right = tr.0;
    style.paint.corner_radii.bottom_right = br.0;
    style.paint.corner_radii.bottom_left = bl.0;
    style.paint.corner_radii_pct_mask = mask;
    style.paint.border_radius = if mask == 0 {
        tl.0.max(tr.0).max(br.0).max(bl.0)
    } else {
        0.0
    };
    true
}

pub(super) fn set_corner_radius(
    v: &str,
    corner: usize,
    calc_ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let first = split_top_level_ws(v).into_iter().next().unwrap_or(v);
    let Some((r, is_pct)) = parse_radius_val(first, calc_ctx) else {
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
    let bit = 1_u8 << (corner & 3);
    if is_pct {
        style.paint.corner_radii_pct_mask |= bit;
    } else {
        style.paint.corner_radii_pct_mask &= !bit;
    }
    style.paint.border_radius = if style.paint.corner_radii_pct_mask == 0 {
        cr.max_radius()
    } else {
        0.0
    };
    true
}

fn parse_radius_val(tok: &str, calc_ctx: CalcEvalCtx) -> Option<(f32, bool)> {
    match parse_dim_value(tok, calc_ctx)? {
        CssDimValue::Percent(pct) if pct.is_finite() && pct >= 0.0 => Some((pct, true)),
        CssDimValue::Px(px) if px.is_finite() && px >= 0.0 => Some((px, false)),
        _ => None,
    }
}

pub(super) fn parse_outline_shorthand(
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

pub(super) fn apply_box_shadow(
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

pub(super) fn parse_border_line_width(t: &str, calc_ctx: CalcEvalCtx) -> Option<f32> {
    match t.to_ascii_lowercase().as_str() {
        "thin" => Some(1.0),
        "medium" => Some(3.0),
        "thick" => Some(5.0),
        _ => parse_length_px(t, calc_ctx).filter(|v| *v >= 0.0),
    }
}

pub(super) fn is_valid_line_style(t: &str) -> Option<bool> {
    match t.to_ascii_lowercase().as_str() {
        "none" | "hidden" => Some(false),
        "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" => {
            Some(true)
        }
        _ => None,
    }
}

pub(super) fn expand_quad<T: Copy>(vals: &[T]) -> Option<[T; 4]> {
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
