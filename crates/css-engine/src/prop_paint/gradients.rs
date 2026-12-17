//! Background (`background`, `background-color`, `background-image`, `background-size`,
//! `background-position`) and gradient (`linear-gradient`, `radial-gradient`, `conic-gradient`) parsers.

use crate::calc_expr::{parse_angle_deg, parse_dim_value, CalcEvalCtx, CssDimValue};
use crate::color_parse::{parse_color_with_ctx, ColorCtx, HueMethod, MixSpace};
use crate::computed_style::ComputedNodeStyle;
use crate::prop_layout::grid::split_top_level_ws;
use krui_style::{
    Color, ConicGradient, GradientStop, GradientStopsRef, LinearGradient, RadialCoord,
    RadialGradient,
};

mod tokens;
use tokens::{
    resample_interpolated_stops, split_at_keyword, split_color_interpolation, split_outer_function,
    split_top_level_commas, strip_outer_fn_ci,
};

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
        "background-repeat" | "background-clip" => true,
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
    if apply_bg_image(v, calc_ctx, color_ctx, style) {
        return true;
    }
    let toks = split_top_level_ws(v);
    let mut any = false;
    for t in toks {
        if let Some(c) = parse_color_with_ctx(t, color_ctx) {
            style.paint.background_color = c;
            any = true;
        } else if apply_bg_image(t, calc_ctx, color_ctx, style) {
            any = true;
        }
    }
    any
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
                if let Some(cg) = parse_conic_gradient(inner, repeating, color_ctx) {
                    style.paint.conic_gradient = Some(cg);
                    style.paint.background_gradient = None;
                    style.paint.radial_gradient = None;
                    return true;
                }
            }
            "url" => return true,
            _ => {}
        }
    }
    false
}

fn apply_bg_size(v: &str, calc_ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    let toks = split_top_level_ws(v);
    let parse_axis = |t: &str| -> Option<f32> {
        if t.eq_ignore_ascii_case("auto") {
            return Some(1.0);
        }
        match parse_dim_value(t, calc_ctx)? {
            CssDimValue::Percent(pct) => Some((pct * 0.01).max(0.0)),
            CssDimValue::Px(px) => Some((px / 100.0).max(0.0)),
            _ => Some(1.0),
        }
    };
    match toks.as_slice() {
        [a] => parse_axis(a).is_some_and(|s| {
            style.paint.bg_size_scale = Some((s, s));
            true
        }),
        [a, b] => match (parse_axis(a), parse_axis(b)) {
            (Some(sx), Some(sy)) => {
                style.paint.bg_size_scale = Some((sx, sy));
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
    let (angle_deg, interp, stop_start) = match parse_linear_header(parts[0]) {
        Some((deg, space)) => (deg, space, 1),
        None => (180.0, None, 0),
    };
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
    let extra_stops = if stops.len() > 3 || repeating {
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

fn parse_linear_header(first: &str) -> Option<(f32, Option<(MixSpace, HueMethod)>)> {
    let (stripped, interp) = split_color_interpolation(first);
    let t = stripped.trim();
    if t.is_empty() {
        return Some((180.0, interp));
    }
    if let Some(deg) = parse_angle_deg(t) {
        return Some((deg, interp));
    }
    let rest = t
        .strip_prefix("to ")
        .or_else(|| t.strip_prefix("TO "))?
        .trim();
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
        _ => return None,
    };
    Some((deg, interp))
}

fn parse_radial_gradient(
    inner: &str,
    repeating: bool,
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
) -> Option<RadialGradient> {
    let parts = split_top_level_commas(inner);
    if parts.len() < 2 {
        return None;
    }
    let (is_circle, cx, cy, interp, stop_start) = parse_radial_header(parts[0], calc_ctx);
    let raw_stops = parse_gradient_stops(&parts[stop_start..], calc_ctx, color_ctx)?;
    let stops = resample_interpolated_stops(raw_stops, interp);
    if stops.len() < 2 {
        return None;
    }
    let last = stops[stops.len() - 1];
    let extra_stops = if stops.len() > 2 || repeating {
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

fn parse_radial_header(
    first: &str,
    calc_ctx: CalcEvalCtx,
) -> (
    bool,
    RadialCoord,
    RadialCoord,
    Option<(MixSpace, HueMethod)>,
    usize,
) {
    let (stripped, interp) = split_color_interpolation(first);
    let header = stripped.trim();
    if header.is_empty() && interp.is_some() {
        return (false, RadialCoord::CENTER, RadialCoord::CENTER, interp, 1);
    }
    if header.eq_ignore_ascii_case("circle") || header.eq_ignore_ascii_case("ellipse") {
        return (
            header.eq_ignore_ascii_case("circle"),
            RadialCoord::CENTER,
            RadialCoord::CENTER,
            interp,
            1,
        );
    }
    if let Some((pre, at_pos)) = split_at_keyword(header) {
        let is_circle = !pre.to_ascii_lowercase().contains("ellipse");
        let (cx, cy) = parse_coord_pair(at_pos, calc_ctx);
        return (is_circle, cx, cy, interp, 1);
    }
    if header.eq_ignore_ascii_case("circle farthest-corner")
        || header.eq_ignore_ascii_case("circle closest-side")
    {
        return (true, RadialCoord::CENTER, RadialCoord::CENTER, interp, 1);
    }
    (false, RadialCoord::CENTER, RadialCoord::CENTER, interp, 0)
}

fn parse_conic_gradient(
    inner: &str,
    repeating: bool,
    color_ctx: ColorCtx,
) -> Option<ConicGradient> {
    let parts = split_top_level_commas(inner);
    if parts.len() < 2 {
        return None;
    }
    let (stripped, interp) = split_color_interpolation(parts[0]);
    let header = stripped.trim();
    let (has_header, from_deg, cx, cy) = if header.is_empty() && interp.is_some() {
        (true, 0.0, RadialCoord::CENTER, RadialCoord::CENTER)
    } else {
        parse_conic_header(header)
    };
    let stop_start = usize::from(has_header);
    let raw_stops = parse_gradient_stops(&parts[stop_start..], CalcEvalCtx::default(), color_ctx)?;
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

fn parse_conic_header(header: &str) -> (bool, f32, RadialCoord, RadialCoord) {
    let low = header.to_ascii_lowercase();
    if !low.starts_with("from ") && !low.starts_with("at ") && !low.contains(" at ") {
        return (false, 0.0, RadialCoord::CENTER, RadialCoord::CENTER);
    }
    let (pre, at_part) = split_at_keyword(header).unwrap_or((header, ""));
    let from_deg = pre
        .trim()
        .strip_prefix("from ")
        .or_else(|| pre.trim().strip_prefix("FROM "))
        .and_then(|s| parse_angle_deg(s.trim()))
        .unwrap_or(0.0);
    let (cx, cy) = if at_part.is_empty() {
        (RadialCoord::CENTER, RadialCoord::CENTER)
    } else {
        parse_coord_pair(at_part, CalcEvalCtx::default())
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

fn parse_gradient_stops(
    raw_stops: &[&str],
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
) -> Option<Vec<GradientStop>> {
    let mut parsed: Vec<(Color, Option<f32>)> = Vec::with_capacity(raw_stops.len());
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
        parsed[0].1 = Some(0.0);
    }
    let last_idx = parsed.len() - 1;
    if parsed[last_idx].1.is_none() {
        parsed[last_idx].1 = Some(1.0);
    }
    // Fill missing interior positions linearly between anchored stops.
    let mut i = 0;
    while i < parsed.len() {
        if parsed[i].1.is_some() {
            i += 1;
            continue;
        }
        let start_pos = parsed[i - 1].1.unwrap_or(0.0);
        let mut end = i + 1;
        while end < parsed.len() && parsed[end].1.is_none() {
            end += 1;
        }
        let end_pos = parsed[end].1.unwrap_or(1.0);
        let span = (end - (i - 1)) as f32;
        for (offset, item) in parsed[i..end].iter_mut().enumerate() {
            item.1 = Some(start_pos + (end_pos - start_pos) * ((offset + 1) as f32 / span));
        }
        i = end;
    }
    Some(
        parsed
            .into_iter()
            .map(|(color, p)| GradientStop {
                color,
                position: p.unwrap_or(0.0).clamp(0.0, 1.0),
            })
            .collect(),
    )
}

fn parse_stop_pos(tok: &str, calc_ctx: CalcEvalCtx) -> Option<f32> {
    if let Some(deg) = parse_angle_deg(tok) {
        return Some((deg / 360.0).clamp(0.0, 1.0));
    }
    match parse_dim_value(tok, calc_ctx)? {
        CssDimValue::Percent(p) => Some((p * 0.01).clamp(0.0, 1.0)),
        CssDimValue::Px(p) => Some((p / 256.0).clamp(0.0, 1.0)),
        _ => None,
    }
}
