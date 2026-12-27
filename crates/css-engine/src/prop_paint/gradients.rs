//! Background (`background`, `background-color`, `background-image`, `background-size`,
//! `background-position`) and gradient (`linear-gradient`, `radial-gradient`, `conic-gradient`) parsers.

use crate::calc_expr::{parse_angle_deg, parse_dim_value, CalcEvalCtx, CssDimValue};
use crate::color_parse::{parse_color_with_ctx, ColorCtx};
use crate::computed_style::ComputedNodeStyle;
use crate::css_split::{split_outer_function, split_top_level_commas, split_top_level_ws};
use krui_style::{Color, GradientStopsRef, LinearGradient, RadialCoord};

mod radial_conic;
mod tokens;
pub(crate) use radial_conic::parse_radial_coord;
use radial_conic::{parse_conic_gradient, parse_gradient_stops, parse_radial_gradient};
use tokens::{resample_interpolated_stops, split_color_interpolation, ColorInterp};

pub(crate) fn apply_background_prop(
    name: &str,
    value: &str,
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let v = value.trim();
    match name {
        "background-color" => parse_color_with_ctx(v, color_ctx).is_some_and(|c| {
            style.paint.background_color = c;
            true
        }),
        "background-image" => apply_bg_image(v, calc_ctx, color_ctx, style),
        "background-size" => apply_bg_size(v, calc_ctx, style),
        "background-position" => apply_bg_position(v, calc_ctx, style),
        "background" => apply_bg_shorthand(v, calc_ctx, color_ctx, style),
        _ => false,
    }
}

fn apply_bg_shorthand(
    v: &str,
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.paint.background_color = Color::TRANSPARENT;
        style.paint.background_gradient = None;
        style.paint.radial_gradient = None;
        style.paint.conic_gradient = None;
        return true;
    }
    if let Some(c) = parse_color_with_ctx(v, color_ctx) {
        style.paint.background_color = c;
        style.paint.background_gradient = None;
        style.paint.radial_gradient = None;
        style.paint.conic_gradient = None;
        return true;
    }
    let layers = split_top_level_commas(v);
    if layers.is_empty() {
        return false;
    }
    let mut staged = style.clone();
    staged.paint.background_color = Color::TRANSPARENT;
    staged.paint.background_gradient = None;
    staged.paint.radial_gradient = None;
    staged.paint.conic_gradient = None;
    let mut has_image = false;
    let mut any = false;
    for (idx, raw_layer) in layers.iter().enumerate() {
        let layer = raw_layer.trim();
        if layer.is_empty() {
            return false;
        }
        let is_last = idx + 1 == layers.len();
        if !apply_bg_shorthand_layer(
            layer,
            is_last,
            (calc_ctx, color_ctx),
            &mut staged,
            (&mut has_image, &mut any),
        ) {
            return false;
        }
    }
    if any {
        style.paint.background_color = staged.paint.background_color;
        style.paint.background_gradient = staged.paint.background_gradient;
        style.paint.radial_gradient = staged.paint.radial_gradient;
        style.paint.conic_gradient = staged.paint.conic_gradient;
    }
    any
}

fn split_top_level_slash(tok: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0_usize, 0_usize);
    for (i, b) in tok.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b'/' if depth == 0 => {
                if !tok[start..i].is_empty() {
                    out.push(&tok[start..i]);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    if !tok[start..].is_empty() {
        out.push(&tok[start..]);
    }
    out
}

fn apply_bg_shorthand_layer(
    layer: &str,
    is_last: bool,
    (calc_ctx, color_ctx): (CalcEvalCtx, ColorCtx),
    staged: &mut ComputedNodeStyle,
    (has_image, any): (&mut bool, &mut bool),
) -> bool {
    for t in split_top_level_ws(layer) {
        if t == "/" {
            continue;
        }
        for seg in split_top_level_slash(t) {
            if is_last {
                if let Some(c) = parse_color_with_ctx(seg, color_ctx) {
                    staged.paint.background_color = c;
                    *any = true;
                    continue;
                }
            }
            let mut img_probe = staged.clone();
            if apply_bg_image(seg, calc_ctx, color_ctx, &mut img_probe) {
                if !*has_image {
                    staged.paint.background_gradient = img_probe.paint.background_gradient;
                    staged.paint.radial_gradient = img_probe.paint.radial_gradient;
                    staged.paint.conic_gradient = img_probe.paint.conic_gradient;
                    *has_image = true;
                }
                *any = true;
            } else if is_valid_bg_keyword(seg)
                || parse_dim_value(seg, calc_ctx)
                    .is_some_and(|d| !matches!(d, CssDimValue::Auto | CssDimValue::None))
            {
                *any = true;
            } else {
                return false;
            }
        }
    }
    true
}

fn is_valid_bg_keyword(t: &str) -> bool {
    matches!(
        t.to_ascii_lowercase().as_str(),
        "no-repeat"
            | "repeat"
            | "repeat-x"
            | "repeat-y"
            | "center"
            | "top"
            | "bottom"
            | "left"
            | "right"
            | "cover"
            | "contain"
            | "scroll"
            | "fixed"
            | "local"
            | "border-box"
            | "padding-box"
            | "content-box"
    )
}

fn apply_bg_image(
    v: &str,
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.paint.background_gradient = None;
        style.paint.radial_gradient = None;
        style.paint.conic_gradient = None;
        return true;
    }
    let layer = split_top_level_commas(v)
        .into_iter()
        .next()
        .unwrap_or(v)
        .trim();
    if let Some((fn_name, inner)) = split_outer_function(layer) {
        let low = fn_name.to_ascii_lowercase();
        let repeating = low.starts_with("repeating-");
        let base = low.strip_prefix("repeating-").unwrap_or(&low);
        match base {
            "linear-gradient" => {
                if let Some(lg) = parse_linear_gradient(inner, repeating, calc_ctx, color_ctx) {
                    style.paint.background_gradient = Some(lg);
                    style.paint.radial_gradient = None;
                    style.paint.conic_gradient = None;
                    return true;
                }
            }
            "radial-gradient" => {
                if let Some(rg) = parse_radial_gradient(inner, repeating, calc_ctx, color_ctx) {
                    style.paint.radial_gradient = Some(rg);
                    style.paint.background_gradient = None;
                    style.paint.conic_gradient = None;
                    return true;
                }
            }
            "conic-gradient" => {
                if let Some(cg) = parse_conic_gradient(inner, repeating, calc_ctx, color_ctx) {
                    style.paint.conic_gradient = Some(cg);
                    style.paint.background_gradient = None;
                    style.paint.radial_gradient = None;
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn apply_bg_size(v: &str, calc_ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    let toks = split_top_level_ws(v);
    let parse_axis = |t: &str| -> Option<(f32, bool)> {
        if t.eq_ignore_ascii_case("auto") {
            return Some((1.0, false));
        }
        match parse_dim_value(t, calc_ctx)? {
            CssDimValue::Percent(pct) => Some(((pct * 0.01).max(0.0), false)),
            CssDimValue::Px(px) => Some((px.max(0.0), true)),
            CssDimValue::Auto => Some((1.0, false)),
            CssDimValue::None | CssDimValue::Calc(_) => None,
        }
    };
    match toks.as_slice() {
        [a] => parse_axis(a).is_some_and(|(s, is_px)| {
            style.paint.bg_size_scale = Some((s, s));
            style.paint.bg_size_px_mask = if is_px { 0x03 } else { 0x00 };
            true
        }),
        [a, b] => match (parse_axis(a), parse_axis(b)) {
            (Some((sx, px_x)), Some((sy, px_y))) => {
                style.paint.bg_size_scale = Some((sx, sy));
                style.paint.bg_size_px_mask = u8::from(px_x) | (u8::from(px_y) << 1);
                true
            }
            _ => false,
        },
        _ => false,
    }
}

fn apply_bg_position(v: &str, calc_ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    let toks = split_top_level_ws(v);
    match toks.as_slice() {
        [x] => parse_radial_coord(x, calc_ctx).is_some_and(|cx| {
            style.paint.bg_position = Some((cx, RadialCoord::CENTER));
            true
        }),
        [x, y] => match (
            parse_radial_coord(x, calc_ctx),
            parse_radial_coord(y, calc_ctx),
        ) {
            (Some(cx), Some(cy)) => {
                style.paint.bg_position = Some((cx, cy));
                true
            }
            _ => false,
        },
        _ => false,
    }
}

fn parse_linear_gradient(
    inner: &str,
    repeating: bool,
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
) -> Option<LinearGradient> {
    let parts = split_top_level_commas(inner);
    if parts.len() < 2 {
        return None;
    }
    let (angle_deg, interp, stop_start) = parse_linear_header(parts[0]).ok()?;
    let raw_stops = parse_gradient_stops(&parts[stop_start..], calc_ctx, color_ctx)?;
    let stops = resample_interpolated_stops(raw_stops, interp);
    if stops.len() < 2 {
        return None;
    }
    let last = stops[stops.len() - 1];
    let (mid_color, mid_pos) = if stops.len() == 3 {
        (Some(stops[1].color), stops[1].position)
    } else if stops.len() > 3 && stops.len() % 2 == 1 {
        let mid = stops[stops.len() / 2];
        (Some(mid.color), mid.position)
    } else {
        (None, 0.5)
    };
    let extra_stops = if stops.len() > 3 || repeating || stops.iter().any(|s| s.is_px) {
        GradientStopsRef::from_stops(&stops)
    } else {
        GradientStopsRef::Empty
    };
    Some(LinearGradient {
        angle_deg,
        start_color: stops[0].color,
        end_color: last.color,
        mid_color,
        stop_positions: [stops[0].position, mid_pos, last.position],
        extra_stops,
        repeating,
    })
}

type LinearHeader = (f32, Option<ColorInterp>, usize);

fn parse_linear_header(first: &str) -> Result<LinearHeader, ()> {
    let (stripped, interp) = split_color_interpolation(first)?;
    let t = stripped.trim();
    if t.is_empty() {
        return Ok((180.0, interp, usize::from(interp.is_some())));
    }
    if let Some(deg) = parse_angle_deg(t) {
        return Ok((deg, interp, 1));
    }
    let Some(rest) = t
        .as_bytes()
        .get(..3)
        .filter(|b| b[..2].eq_ignore_ascii_case(b"to") && b[2].is_ascii_whitespace())
        .map(|_| t[3..].trim())
    else {
        return Ok((180.0, interp, 0));
    };
    let mut dirs: Vec<String> = rest
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    dirs.sort();
    let deg = match dirs.as_slice() {
        [a] if a == "top" => 0.0,
        [a] if a == "right" => 90.0,
        [a] if a == "bottom" => 180.0,
        [a] if a == "left" => 270.0,
        [a, b] if a == "right" && b == "top" => 45.0,
        [a, b] if a == "bottom" && b == "right" => 135.0,
        [a, b] if a == "bottom" && b == "left" => 225.0,
        [a, b] if a == "left" && b == "top" => 315.0,
        _ => return Ok((180.0, interp, 0)),
    };
    Ok((deg, interp, 1))
}
