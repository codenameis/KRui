//! `border-radius`, `outline`, `box-shadow`, and border token parsers.

use crate::calc_expr::{parse_dim_value, parse_length_px, CalcEvalCtx, CssDimValue};
use crate::color_parse::{parse_color_with_ctx, ColorCtx};
use crate::computed_style::ComputedNodeStyle;
use crate::css_split::{split_top_level_commas, split_top_level_ws};
use krui_style::{BoxShadow, ShadowStack, MAX_BOX_SHADOW_LAYERS};

pub(super) fn parse_border_radius_shorthand(
    v: &str,
    calc_ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let slash_vec = crate::css_split::split_top_level_slash(v);
    let mut slash_parts = slash_vec.into_iter();
    let Some(horiz_raw) = slash_parts.next() else {
        return false;
    };
    let horiz = horiz_raw.trim();
    if let Some(vert) = slash_parts.next() {
        if slash_parts.next().is_some() {
            return false;
        }
        let vtoks = split_top_level_ws(vert.trim());
        if vtoks.is_empty() || vtoks.len() > 4 {
            return false;
        }
        for t in vtoks {
            if parse_radius_val(t, calc_ctx).is_none() {
                return false;
            }
        }
    }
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
    let toks = split_top_level_ws(v);
    if toks.is_empty() || toks.len() > 2 {
        return false;
    }
    let Some((r, is_pct)) = parse_radius_val(toks[0], calc_ctx) else {
        return false;
    };
    if let Some(second) = toks.get(1) {
        if parse_radius_val(second, calc_ctx).is_none() {
            return false;
        }
    }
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
            if let Some(is_vis) = super::parse_outline_style_keyword(t) {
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
    style.outline_meta = crate::computed_style::OutlineMeta {
        raw_width: w,
        style: match vis {
            Some(true) => crate::computed_style::OutlineLineMode::Visible,
            Some(false) | None => crate::computed_style::OutlineLineMode::None,
        },
    };
    style.paint.outline_width = style.outline_meta.effective_width();
    style.paint.outline_color = col.unwrap_or(color_ctx.current_color);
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
