//! Radial and conic gradient headers, pointer coordinates, and stop list parsing.

use super::tokens::{
    resample_interpolated_stops, split_at_keyword, split_color_interpolation, strip_outer_fn_ci,
    ColorInterp,
};
use crate::calc_expr::{parse_angle_deg, parse_dim_value, CalcEvalCtx, CssDimValue};
use crate::color_parse::{parse_color_with_ctx, ColorCtx};
use crate::css_split::{split_top_level_commas, split_top_level_ws};
use krui_style::{
    Color, ConicGradient, GradientStop, GradientStopsRef, RadialCoord, RadialGradient,
};

pub(super) fn parse_radial_gradient(
    inner: &str,
    repeating: bool,
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
) -> Option<RadialGradient> {
    let parts = split_top_level_commas(inner);
    if parts.len() < 2 {
        return None;
    }
    let (is_circle, cx, cy, interp, stop_start) = parse_radial_header(parts[0], calc_ctx).ok()?;
    let raw_stops = parse_gradient_stops(&parts[stop_start..], calc_ctx, color_ctx)?;
    let stops = resample_interpolated_stops(raw_stops, interp);
    if stops.len() < 2 {
        return None;
    }
    let last = stops[stops.len() - 1];
    let extra_stops = if stops.len() > 2 || repeating || stops.iter().any(|s| s.is_px) {
        GradientStopsRef::from_stops(&stops)
    } else {
        GradientStopsRef::Empty
    };
    Some(RadialGradient {
        center_x: cx,
        center_y: cy,
        is_circle,
        size_scale_x: 1.0,
        size_scale_y: 1.0,
        inner_color: stops[0].color,
        outer_color: last.color,
        inner_stop: stops[0].position,
        outer_stop: last.position,
        extra_stops,
        repeating,
    })
}

type RadialHeader = (bool, RadialCoord, RadialCoord, Option<ColorInterp>, usize);

fn parse_radial_header(first: &str, calc_ctx: CalcEvalCtx) -> Result<RadialHeader, ()> {
    let (stripped, interp) = split_color_interpolation(first)?;
    let header = stripped.trim();
    if header.is_empty() && interp.is_some() {
        return Ok((false, RadialCoord::CENTER, RadialCoord::CENTER, interp, 1));
    }
    if header.eq_ignore_ascii_case("circle") || header.eq_ignore_ascii_case("ellipse") {
        return Ok((
            header.eq_ignore_ascii_case("circle"),
            RadialCoord::CENTER,
            RadialCoord::CENTER,
            interp,
            1,
        ));
    }
    if let Some((pre, at_pos)) = split_at_keyword(header) {
        let is_circle = !pre.to_ascii_lowercase().contains("ellipse");
        let (cx, cy) = parse_coord_pair(at_pos, calc_ctx);
        return Ok((is_circle, cx, cy, interp, 1));
    }
    if header.eq_ignore_ascii_case("circle farthest-corner")
        || header.eq_ignore_ascii_case("circle closest-side")
    {
        return Ok((true, RadialCoord::CENTER, RadialCoord::CENTER, interp, 1));
    }
    Ok((false, RadialCoord::CENTER, RadialCoord::CENTER, interp, 0))
}

pub(super) fn parse_conic_gradient(
    inner: &str,
    repeating: bool,
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
) -> Option<ConicGradient> {
    let parts = split_top_level_commas(inner);
    if parts.len() < 2 {
        return None;
    }
    let (stripped, interp) = split_color_interpolation(parts[0]).ok()?;
    let header = stripped.trim();
    let (has_header, from_deg, cx, cy) = if header.is_empty() && interp.is_some() {
        (true, 0.0, RadialCoord::CENTER, RadialCoord::CENTER)
    } else {
        parse_conic_header(header, calc_ctx)
    };
    let stop_start = usize::from(has_header);
    let raw_stops = parse_gradient_stops(&parts[stop_start..], calc_ctx, color_ctx)?;
    let stops = resample_interpolated_stops(raw_stops, interp);
    if stops.len() < 2 {
        return None;
    }
    Some(ConicGradient {
        from_angle_deg: from_deg,
        center_x: cx,
        center_y: cy,
        stops: GradientStopsRef::from_stops(&stops),
        repeating,
    })
}

fn strip_kw_ws<'a>(s: &'a str, kw: &[u8]) -> Option<&'a str> {
    let bytes = s.as_bytes();
    let n = kw.len();
    bytes
        .get(..n + 1)
        .filter(|b| b[..n].eq_ignore_ascii_case(kw) && b[n].is_ascii_whitespace())
        .map(|_| s[n + 1..].trim())
}

fn contains_at_kw_ws(s: &str) -> bool {
    let bytes = s.as_bytes();
    (0..bytes.len()).any(|i| {
        i + 3 <= bytes.len()
            && (i == 0 || bytes[i - 1].is_ascii_whitespace())
            && bytes[i..i + 2].eq_ignore_ascii_case(b"at")
            && bytes[i + 2].is_ascii_whitespace()
    })
}

fn parse_conic_header(
    header: &str,
    calc_ctx: CalcEvalCtx,
) -> (bool, f32, RadialCoord, RadialCoord) {
    let trimmed = header.trim();
    if strip_kw_ws(trimmed, b"from").is_none() && !contains_at_kw_ws(trimmed) {
        return (false, 0.0, RadialCoord::CENTER, RadialCoord::CENTER);
    }
    let (pre, at_part) = split_at_keyword(trimmed).unwrap_or((trimmed, ""));
    let from_deg = strip_kw_ws(pre.trim(), b"from")
        .and_then(parse_angle_deg)
        .unwrap_or(0.0);
    let (cx, cy) = if at_part.is_empty() {
        (RadialCoord::CENTER, RadialCoord::CENTER)
    } else {
        parse_coord_pair(at_part, calc_ctx)
    };
    (true, from_deg, cx, cy)
}

fn parse_coord_pair(raw: &str, calc_ctx: CalcEvalCtx) -> (RadialCoord, RadialCoord) {
    let toks = split_top_level_ws(raw.trim());
    match toks.as_slice() {
        [x] => (
            parse_radial_coord(x, calc_ctx).unwrap_or(RadialCoord::CENTER),
            RadialCoord::CENTER,
        ),
        [x, y] => (
            parse_radial_coord(x, calc_ctx).unwrap_or(RadialCoord::CENTER),
            parse_radial_coord(y, calc_ctx).unwrap_or(RadialCoord::CENTER),
        ),
        _ => (RadialCoord::CENTER, RadialCoord::CENTER),
    }
}

pub(crate) fn parse_radial_coord(tok: &str, calc_ctx: CalcEvalCtx) -> Option<RadialCoord> {
    let t = tok.trim();
    if let Some((var_name, fb_pct)) = extract_pointer_var(t) {
        return Some(if var_name.starts_with("--krui-hover-") {
            RadialCoord::PointerHover {
                fallback_pct: fb_pct,
            }
        } else {
            RadialCoord::PointerLatched {
                fallback_pct: fb_pct,
            }
        });
    }
    match t.to_ascii_lowercase().as_str() {
        "left" | "top" => return Some(RadialCoord::Percent(0.0)),
        "center" => return Some(RadialCoord::Percent(50.0)),
        "right" | "bottom" => return Some(RadialCoord::Percent(100.0)),
        _ => {}
    }
    match parse_dim_value(t, calc_ctx)? {
        CssDimValue::Percent(p) => Some(RadialCoord::Percent(p)),
        CssDimValue::Px(p) => Some(RadialCoord::Px(p)),
        CssDimValue::Calc(e) => e.try_fixed_px().map(RadialCoord::Px),
        CssDimValue::Auto | CssDimValue::None => None,
    }
}

fn extract_pointer_var(tok: &str) -> Option<(&str, f32)> {
    let inner = strip_outer_fn_ci(tok, "var")?;
    let (name_s, fb_s) = inner.split_once(',').unwrap_or((inner, "50%"));
    let name = name_s.trim();
    if !(name.starts_with("--krui-pointer-") || name.starts_with("--krui-hover-")) {
        return None;
    }
    let fb_pct = fb_s
        .trim()
        .strip_suffix('%')
        .and_then(|n| n.trim().parse::<f32>().ok())
        .unwrap_or(50.0);
    Some((name, fb_pct))
}

pub(super) fn parse_gradient_stops(
    raw_stops: &[&str],
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
) -> Option<Vec<GradientStop>> {
    let mut parsed: Vec<(Color, Option<(f32, bool)>)> = Vec::with_capacity(raw_stops.len());
    for raw in raw_stops {
        let toks = split_top_level_ws(raw.trim());
        if toks.is_empty() {
            return None;
        }
        let color = parse_color_with_ctx(toks[0], color_ctx)?;
        if toks.len() == 1 {
            parsed.push((color, None));
        } else {
            for pos_tok in &toks[1..] {
                let pos = parse_stop_pos(pos_tok, calc_ctx)?;
                parsed.push((color, Some(pos)));
            }
        }
    }
    if parsed.len() < 2 {
        return None;
    }
    if parsed[0].1.is_none() {
        parsed[0].1 = Some((0.0, false));
    }
    let last_idx = parsed.len() - 1;
    if parsed[last_idx].1.is_none() {
        parsed[last_idx].1 = Some((1.0, false));
    }
    // Fill missing interior positions linearly between anchored stops.
    let mut i = 0;
    while i < parsed.len() {
        if parsed[i].1.is_some() {
            i += 1;
            continue;
        }
        let start_val = parsed[i - 1].1.unwrap_or((0.0, false));
        let mut end = i + 1;
        while end < parsed.len() && parsed[end].1.is_none() {
            end += 1;
        }
        let end_val = parsed[end].1.unwrap_or((1.0, false));
        let span = (end - (i - 1)) as f32;
        for (offset, item) in parsed[i..end].iter_mut().enumerate() {
            if start_val.1 == end_val.1 {
                item.1 = Some((
                    start_val.0 + (end_val.0 - start_val.0) * ((offset + 1) as f32 / span),
                    start_val.1,
                ));
            } else {
                let frac = (offset + 1) as f32 / span;
                item.1 = Some((frac, false));
            }
        }
        i = end;
    }
    Some(
        parsed
            .into_iter()
            .map(|(color, p)| {
                let (val, is_px) = p.unwrap_or((0.0, false));
                GradientStop {
                    color,
                    position: if is_px {
                        val.max(0.0)
                    } else {
                        val.clamp(0.0, 1.0)
                    },
                    is_px,
                }
            })
            .collect(),
    )
}

fn parse_stop_pos(tok: &str, calc_ctx: CalcEvalCtx) -> Option<(f32, bool)> {
    if let Some(deg) = parse_angle_deg(tok) {
        return Some(((deg / 360.0).clamp(0.0, 1.0), false));
    }
    match parse_dim_value(tok, calc_ctx)? {
        CssDimValue::Percent(p) => Some(((p * 0.01).clamp(0.0, 1.0), false)),
        CssDimValue::Px(p) if p.is_finite() => Some((p.max(0.0), true)),
        _ => None,
    }
}
