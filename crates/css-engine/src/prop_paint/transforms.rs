//! CSS `transform`, Transforms Level 2 standalone properties (`translate`, `rotate`, `scale`,
//! `transform-origin`, `perspective*`, `transform-style`, `backface-visibility`), `filter`,
//! `backdrop-filter`, and `clip-path`.

use crate::calc_expr::{
    parse_angle_deg, parse_dim_value, parse_length_px, parse_number_expr, CalcEvalCtx, CssDimValue,
    DeferredCalc,
};
use crate::computed_style::ComputedNodeStyle;
use crate::prop_layout::grid::split_top_level_ws;
use krui_style::{
    ClipCoord, ClipFillRule, ClipPathCmd, ClipPathCmdsRef, ClipPolygonRef, ClipRadius, ClipShape,
    CssFilterEffect, OriginAxis, TransformLength, TransformListRef, TransformOp, TranslateAxis,
};

pub(crate) fn apply_transform_or_effect_prop(
    name: &str,
    value: &str,
    calc_ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let v = value.trim();
    match name {
        "transform" => apply_transform_list(v, calc_ctx, style),
        "translate" => apply_standalone_translate(v, calc_ctx, style),
        "rotate" => apply_standalone_rotate(v, style),
        "scale" => apply_standalone_scale(v, calc_ctx, style),
        "transform-origin" => apply_transform_origin(v, calc_ctx, style),
        "perspective" => apply_perspective(v, calc_ctx, style),
        "perspective-origin" => apply_perspective_origin(v, calc_ctx, style),
        "transform-style" => match v.to_ascii_lowercase().as_str() {
            "flat" => {
                style.paint.standalone_transform.preserve_3d = false;
                true
            }
            "preserve-3d" => {
                style.paint.standalone_transform.preserve_3d = true;
                true
            }
            _ => false,
        },
        "backface-visibility" => match v.to_ascii_lowercase().as_str() {
            "visible" => {
                style.paint.standalone_transform.backface_visible = true;
                true
            }
            "hidden" => {
                style.paint.standalone_transform.backface_visible = false;
                true
            }
            _ => false,
        },
        "filter" => parse_filter(v, calc_ctx).is_some_and(|f| {
            style.paint.filter = f;
            true
        }),
        "backdrop-filter" | "-webkit-backdrop-filter" => parse_backdrop_blur(v, calc_ctx)
            .is_some_and(|px| {
                style.paint.backdrop_blur_px = px;
                true
            }),
        "clip-path" => parse_clip_path(v, calc_ctx).is_some_and(|cp| {
            style.paint.clip_path = cp;
            true
        }),
        _ => false,
    }
}

fn apply_transform_list(v: &str, calc_ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.paint.transform_list = TransformListRef::Empty;
        return true;
    }
    let fns = split_top_level_ws(v);
    let mut ops = Vec::with_capacity(fns.len());
    for item in fns {
        let Some((fname, inner)) = split_fn(item) else {
            return false;
        };
        let Some(op) = parse_transform_op(&fname.to_ascii_lowercase(), inner, calc_ctx) else {
            return false;
        };
        ops.push(op);
    }
    if ops.is_empty() {
        return false;
    }
    style.paint.transform_list = TransformListRef::from_ops(&ops);
    true
}

fn parse_transform_op(name: &str, inner: &str, ctx: CalcEvalCtx) -> Option<TransformOp> {
    let args: Vec<&str> = inner.split(',').map(str::trim).collect();
    parse_translate_op(name, &args, ctx)
        .or_else(|| parse_scale_op(name, &args, ctx))
        .or_else(|| parse_rotate_skew_op(name, &args, ctx))
        .or_else(|| parse_matrix_perspective_op(name, &args, ctx))
}

fn parse_translate_op(name: &str, args: &[&str], ctx: CalcEvalCtx) -> Option<TransformOp> {
    match (name, args) {
        ("translatex", [x]) => Some(TransformOp::Translate3d(
            to_tlen(x, ctx)?,
            TransformLength::ZERO,
            0.0,
        )),
        ("translatey", [y]) => Some(TransformOp::Translate3d(
            TransformLength::ZERO,
            to_tlen(y, ctx)?,
            0.0,
        )),
        ("translatez", [z]) => Some(TransformOp::Translate3d(
            TransformLength::ZERO,
            TransformLength::ZERO,
            parse_length_px(z, ctx)?,
        )),
        ("translate", [x]) => Some(TransformOp::Translate3d(
            to_tlen(x, ctx)?,
            TransformLength::ZERO,
            0.0,
        )),
        ("translate", [x, y]) => Some(TransformOp::Translate3d(
            to_tlen(x, ctx)?,
            to_tlen(y, ctx)?,
            0.0,
        )),
        ("translate3d", [x, y, z]) => Some(TransformOp::Translate3d(
            to_tlen(x, ctx)?,
            to_tlen(y, ctx)?,
            parse_length_px(z, ctx)?,
        )),
        _ => None,
    }
}

fn parse_scale_op(name: &str, args: &[&str], ctx: CalcEvalCtx) -> Option<TransformOp> {
    match (name, args) {
        ("scalex", [x]) => Some(TransformOp::Scale3d(parse_scale_val(x, ctx)?, 1.0, 1.0)),
        ("scaley", [y]) => Some(TransformOp::Scale3d(1.0, parse_scale_val(y, ctx)?, 1.0)),
        ("scalez", [z]) => Some(TransformOp::Scale3d(1.0, 1.0, parse_scale_val(z, ctx)?)),
        ("scale", [s]) => {
            let n = parse_scale_val(s, ctx)?;
            Some(TransformOp::Scale3d(n, n, 1.0))
        }
        ("scale", [sx, sy]) => Some(TransformOp::Scale3d(
            parse_scale_val(sx, ctx)?,
            parse_scale_val(sy, ctx)?,
            1.0,
        )),
        ("scale3d", [sx, sy, sz]) => Some(TransformOp::Scale3d(
            parse_scale_val(sx, ctx)?,
            parse_scale_val(sy, ctx)?,
            parse_scale_val(sz, ctx)?,
        )),
        _ => None,
    }
}

fn parse_rotate_skew_op(name: &str, args: &[&str], ctx: CalcEvalCtx) -> Option<TransformOp> {
    match (name, args) {
        ("rotate" | "rotatez", [a]) => Some(TransformOp::RotateZ(parse_angle_deg(a)?)),
        ("rotatex", [a]) => Some(TransformOp::RotateX(parse_angle_deg(a)?)),
        ("rotatey", [a]) => Some(TransformOp::RotateY(parse_angle_deg(a)?)),
        ("rotate3d", [x, y, z, a]) => Some(TransformOp::Rotate3d(
            parse_number_expr(x, ctx)?,
            parse_number_expr(y, ctx)?,
            parse_number_expr(z, ctx)?,
            parse_angle_deg(a)?,
        )),
        ("skewx", [ax]) | ("skew", [ax]) => Some(TransformOp::Skew(parse_angle_deg(ax)?, 0.0)),
        ("skewy", [ay]) => Some(TransformOp::Skew(0.0, parse_angle_deg(ay)?)),
        ("skew", [ax, ay]) => Some(TransformOp::Skew(
            parse_angle_deg(ax)?,
            parse_angle_deg(ay)?,
        )),
        _ => None,
    }
}

fn parse_matrix_array<const N: usize>(args: &[&str], ctx: CalcEvalCtx) -> Option<[f32; N]> {
    if args.len() != N {
        return None;
    }
    let mut out = [0.0_f32; N];
    for (dst, a) in out.iter_mut().zip(args) {
        *dst = parse_number_expr(a, ctx)?;
    }
    Some(out)
}

fn parse_matrix_perspective_op(name: &str, args: &[&str], ctx: CalcEvalCtx) -> Option<TransformOp> {
    match (name, args) {
        ("perspective", [d]) if !d.eq_ignore_ascii_case("none") => {
            Some(TransformOp::Perspective(parse_length_px(d, ctx)?))
        }
        ("matrix", _) => parse_matrix_array::<6>(args, ctx).map(TransformOp::Matrix2d),
        ("matrix3d", _) => parse_matrix_array::<16>(args, ctx).map(TransformOp::Matrix3d),
        _ => None,
    }
}

fn apply_standalone_translate(v: &str, ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.paint.standalone_transform.translate_x = TranslateAxis::ZERO;
        style.paint.standalone_transform.translate_y = TranslateAxis::ZERO;
        return true;
    }
    let toks = split_top_level_ws(v);
    match toks.as_slice() {
        [x] => to_translate_axis(x, ctx).is_some_and(|tx| {
            style.paint.standalone_transform.translate_x = tx;
            style.paint.standalone_transform.translate_y = TranslateAxis::ZERO;
            true
        }),
        [x, y] | [x, y, _] => match (to_translate_axis(x, ctx), to_translate_axis(y, ctx)) {
            (Some(tx), Some(ty)) => {
                style.paint.standalone_transform.translate_x = tx;
                style.paint.standalone_transform.translate_y = ty;
                true
            }
            _ => false,
        },
        _ => false,
    }
}

fn apply_standalone_rotate(v: &str, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.paint.standalone_transform.rotate_deg = 0.0;
        return true;
    }
    parse_angle_deg(v).is_some_and(|deg| {
        style.paint.standalone_transform.rotate_deg = deg;
        true
    })
}

fn apply_standalone_scale(v: &str, ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.paint.standalone_transform.scale_x = 1.0;
        style.paint.standalone_transform.scale_y = 1.0;
        return true;
    }
    let toks = split_top_level_ws(v);
    match toks.as_slice() {
        [s] => parse_scale_val(s, ctx).is_some_and(|n| {
            style.paint.standalone_transform.scale_x = n;
            style.paint.standalone_transform.scale_y = n;
            true
        }),
        [sx, sy] | [sx, sy, _] => match (parse_scale_val(sx, ctx), parse_scale_val(sy, ctx)) {
            (Some(x), Some(y)) => {
                style.paint.standalone_transform.scale_x = x;
                style.paint.standalone_transform.scale_y = y;
                true
            }
            _ => false,
        },
        _ => false,
    }
}

fn apply_transform_origin(v: &str, ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    let Some((ox, oy)) = parse_origin_pair(v, ctx) else {
        return false;
    };
    style.paint.standalone_transform.origin_x = ox;
    style.paint.standalone_transform.origin_y = oy;
    true
}

fn apply_perspective(v: &str, ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.paint.standalone_transform.perspective_px = None;
        true
    } else {
        parse_length_px(v, ctx)
            .filter(|p| *p > 0.0)
            .is_some_and(|px| {
                style.paint.standalone_transform.perspective_px = Some(px);
                true
            })
    }
}

fn apply_perspective_origin(v: &str, ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    let Some((ox, oy)) = parse_origin_pair(v, ctx) else {
        return false;
    };
    style.paint.standalone_transform.perspective_origin_x = ox;
    style.paint.standalone_transform.perspective_origin_y = oy;
    true
}

fn parse_origin_pair(v: &str, ctx: CalcEvalCtx) -> Option<(OriginAxis, OriginAxis)> {
    let toks = split_top_level_ws(v);
    match toks.as_slice() {
        [single] => Some((parse_origin_axis(single, ctx)?, OriginAxis::CENTER)),
        [x, y] | [x, y, _] => Some((parse_origin_axis(x, ctx)?, parse_origin_axis(y, ctx)?)),
        _ => None,
    }
}

fn decompose_linear_calc_px_pct(expr: &DeferredCalc) -> (f32, f32) {
    let raw_px = expr.eval(0.0);
    let px = if raw_px.is_finite() { raw_px } else { 0.0 };
    let raw_100 = expr.eval(100.0);
    let pct = if raw_100.is_finite() {
        raw_100 - px
    } else {
        0.0
    };
    (px, pct)
}

fn parse_origin_axis(tok: &str, ctx: CalcEvalCtx) -> Option<OriginAxis> {
    if let Some(axis) = match tok.to_ascii_lowercase().as_str() {
        "left" | "top" => Some(OriginAxis::Percent(0.0)),
        "center" => Some(OriginAxis::Percent(50.0)),
        "right" | "bottom" => Some(OriginAxis::Percent(100.0)),
        _ => None,
    } {
        return Some(axis);
    }
    match parse_dim_value(tok, ctx)? {
        CssDimValue::Px(p) => Some(OriginAxis::Px(p)),
        CssDimValue::Percent(p) => Some(OriginAxis::Percent(p)),
        CssDimValue::Calc(expr) => {
            let (px, pct) = decompose_linear_calc_px_pct(&expr);
            Some(OriginAxis::Calc { px, pct })
        }
        CssDimValue::Auto | CssDimValue::None => None,
    }
}

fn to_tlen(tok: &str, ctx: CalcEvalCtx) -> Option<TransformLength> {
    match parse_dim_value(tok, ctx)? {
        CssDimValue::Px(p) => Some(TransformLength::px(p)),
        CssDimValue::Percent(p) => Some(TransformLength::percent(p)),
        CssDimValue::Calc(e) => {
            let (px, pct) = decompose_linear_calc_px_pct(&e);
            Some(TransformLength { px, pct })
        }
        CssDimValue::Auto | CssDimValue::None => None,
    }
}

fn to_translate_axis(tok: &str, ctx: CalcEvalCtx) -> Option<TranslateAxis> {
    match parse_dim_value(tok, ctx)? {
        CssDimValue::Px(p) => Some(TranslateAxis::Px(p)),
        CssDimValue::Percent(p) => Some(TranslateAxis::Percent(p)),
        CssDimValue::Calc(e) => {
            let (px, pct) = decompose_linear_calc_px_pct(&e);
            Some(TranslateAxis::Calc { px, pct })
        }
        CssDimValue::Auto | CssDimValue::None => None,
    }
}

fn parse_scale_val(tok: &str, ctx: CalcEvalCtx) -> Option<f32> {
    let t = tok.trim();
    if let Some(p) = t.strip_suffix('%') {
        return p
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v * 0.01);
    }
    parse_number_expr(t, ctx)
}

fn parse_filter(v: &str, ctx: CalcEvalCtx) -> Option<CssFilterEffect> {
    if v.eq_ignore_ascii_case("none") {
        return Some(CssFilterEffect::IDENTITY);
    }
    let mut fx = CssFilterEffect::IDENTITY;
    for tok in split_top_level_ws(v) {
        let (fname, inner) = split_fn(tok)?;
        let val = inner.trim();
        match fname.to_ascii_lowercase().as_str() {
            "blur" => fx.blur_px = fx.blur_px.max(parse_length_px(val, ctx)?.max(0.0)),
            "brightness" => fx.brightness *= parse_scale_val(val, ctx)?.max(0.0),
            "contrast" => fx.contrast *= parse_scale_val(val, ctx)?.max(0.0),
            "saturate" => fx.saturate *= parse_scale_val(val, ctx)?.max(0.0),
            "grayscale" => fx.grayscale = parse_scale_val(val, ctx)?.clamp(0.0, 1.0),
            "invert" => fx.invert = parse_scale_val(val, ctx)?.clamp(0.0, 1.0),
            "sepia" => fx.sepia = parse_scale_val(val, ctx)?.clamp(0.0, 1.0),
            "opacity" => fx.opacity *= parse_scale_val(val, ctx)?.clamp(0.0, 1.0),
            _ => return None,
        }
    }
    Some(fx)
}

fn parse_backdrop_blur(v: &str, ctx: CalcEvalCtx) -> Option<f32> {
    if v.eq_ignore_ascii_case("none") {
        return Some(0.0);
    }
    let mut max_blur = 0.0_f32;
    for tok in split_top_level_ws(v) {
        let (fname, inner) = split_fn(tok)?;
        if fname.eq_ignore_ascii_case("blur") {
            max_blur = max_blur.max(parse_length_px(inner.trim(), ctx)?.max(0.0));
        }
    }
    Some(max_blur)
}

fn parse_clip_path(v: &str, ctx: CalcEvalCtx) -> Option<Option<ClipShape>> {
    if v.eq_ignore_ascii_case("none") {
        return Some(None);
    }
    let (fname, inner) = split_fn(v)?;
    let shape = match fname.to_ascii_lowercase().as_str() {
        "circle" => parse_clip_circle(inner, ctx)?,
        "ellipse" => parse_clip_ellipse(inner, ctx)?,
        "inset" => parse_clip_inset(inner, ctx)?,
        "polygon" => parse_clip_polygon(inner, ctx)?,
        "path" => parse_clip_svg_path(inner)?,
        _ => return None,
    };
    Some(Some(shape))
}

fn parse_clip_circle(inner: &str, ctx: CalcEvalCtx) -> Option<ClipShape> {
    let (pre, at_part) = split_at_opt(inner);
    let radius = if pre.is_empty() {
        ClipRadius::ClosestSide
    } else {
        parse_clip_radius(pre, ctx)?
    };
    let (cx, cy) = parse_clip_center(at_part, ctx);
    Some(ClipShape::Circle { cx, cy, radius })
}

fn parse_clip_ellipse(inner: &str, ctx: CalcEvalCtx) -> Option<ClipShape> {
    let (pre, at_part) = split_at_opt(inner);
    let toks = split_top_level_ws(pre);
    let (rx, ry) = match toks.as_slice() {
        [] => (ClipRadius::ClosestSide, ClipRadius::ClosestSide),
        [a, b] => (parse_clip_radius(a, ctx)?, parse_clip_radius(b, ctx)?),
        _ => return None,
    };
    let (cx, cy) = parse_clip_center(at_part, ctx);
    Some(ClipShape::Ellipse { cx, cy, rx, ry })
}

fn parse_clip_inset(inner: &str, ctx: CalcEvalCtx) -> Option<ClipShape> {
    let (edges_s, radii) = if let Some((l, r)) = split_round_opt(inner) {
        let rad = parse_length_px(r.trim(), ctx).unwrap_or(0.0).max(0.0);
        (l, [rad; 4])
    } else {
        (inner, [0.0; 4])
    };
    let toks = split_top_level_ws(edges_s.trim());
    let mut vals = Vec::with_capacity(toks.len());
    for t in toks {
        vals.push(parse_clip_coord(t, ctx)?);
    }
    let [top, right, bottom, left] = match vals.as_slice() {
        [a] => [*a, *a, *a, *a],
        [tb, lr] => [*tb, *lr, *tb, *lr],
        [t, lr, b] => [*t, *lr, *b, *lr],
        [t, r, b, l] => [*t, *r, *b, *l],
        _ => return None,
    };
    Some(ClipShape::Inset {
        top,
        right,
        bottom,
        left,
        radii,
    })
}

fn parse_clip_polygon(inner: &str, ctx: CalcEvalCtx) -> Option<ClipShape> {
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    let (fill_rule, start_idx) = if parts
        .first()
        .is_some_and(|p| p.eq_ignore_ascii_case("evenodd"))
    {
        (ClipFillRule::EvenOdd, 1)
    } else if parts
        .first()
        .is_some_and(|p| p.eq_ignore_ascii_case("nonzero"))
    {
        (ClipFillRule::NonZero, 1)
    } else {
        (ClipFillRule::NonZero, 0)
    };
    let mut pairs = Vec::new();
    for pair_s in &parts[start_idx..] {
        let toks = split_top_level_ws(pair_s);
        if toks.len() != 2 {
            return None;
        }
        pairs.push((
            parse_clip_coord(toks[0], ctx)?,
            parse_clip_coord(toks[1], ctx)?,
        ));
    }
    (!pairs.is_empty()).then(|| ClipShape::Polygon {
        fill_rule,
        points: ClipPolygonRef::from_pairs(&pairs),
    })
}

fn parse_clip_svg_path(inner: &str) -> Option<ClipShape> {
    let raw = inner.trim();
    let d_str = raw
        .strip_prefix('"')
        .and_then(|r| r.strip_suffix('"'))
        .or_else(|| raw.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')))?;
    let mut cmds = Vec::new();
    let mut toks = d_str
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .peekable();
    while let Some(op) = toks.next() {
        match op {
            "M" => {
                let (x, y) = (next_f32(&mut toks)?, next_f32(&mut toks)?);
                cmds.push(ClipPathCmd::MoveTo(x, y));
            }
            "L" => {
                let (x, y) = (next_f32(&mut toks)?, next_f32(&mut toks)?);
                cmds.push(ClipPathCmd::LineTo(x, y));
            }
            "Z" | "z" => cmds.push(ClipPathCmd::Close),
            _ => return None,
        }
    }
    (!cmds.is_empty()).then(|| ClipShape::Path {
        fill_rule: ClipFillRule::NonZero,
        cmds: ClipPathCmdsRef::from_cmds(&cmds),
    })
}

fn next_f32<'a>(it: &mut impl Iterator<Item = &'a str>) -> Option<f32> {
    it.next()?.parse::<f32>().ok().filter(|v| v.is_finite())
}

fn parse_clip_radius(tok: &str, ctx: CalcEvalCtx) -> Option<ClipRadius> {
    match tok.to_ascii_lowercase().as_str() {
        "closest-side" => Some(ClipRadius::ClosestSide),
        "farthest-side" => Some(ClipRadius::FarthestSide),
        _ => parse_clip_coord(tok, ctx).map(ClipRadius::Length),
    }
}

fn parse_clip_center(at_part: &str, ctx: CalcEvalCtx) -> (ClipCoord, ClipCoord) {
    let toks = split_top_level_ws(at_part.trim());
    match toks.as_slice() {
        [x] => (
            parse_clip_coord(x, ctx).unwrap_or(ClipCoord::frac(0.5)),
            ClipCoord::frac(0.5),
        ),
        [x, y] => (
            parse_clip_coord(x, ctx).unwrap_or(ClipCoord::frac(0.5)),
            parse_clip_coord(y, ctx).unwrap_or(ClipCoord::frac(0.5)),
        ),
        _ => (ClipCoord::frac(0.5), ClipCoord::frac(0.5)),
    }
}

fn parse_clip_coord(tok: &str, ctx: CalcEvalCtx) -> Option<ClipCoord> {
    match tok.to_ascii_lowercase().as_str() {
        "left" | "top" => return Some(ClipCoord::frac(0.0)),
        "center" => return Some(ClipCoord::frac(0.5)),
        "right" | "bottom" => return Some(ClipCoord::frac(1.0)),
        _ => {}
    }
    match parse_dim_value(tok, ctx)? {
        CssDimValue::Px(px) => Some(ClipCoord::px(px)),
        CssDimValue::Percent(pct) => Some(ClipCoord::frac(pct * 0.01)),
        CssDimValue::Calc(e) => e.try_fixed_px().map(ClipCoord::px),
        _ => None,
    }
}

fn split_at_opt(s: &str) -> (&str, &str) {
    if let Some((a, b)) = s.split_once(" at ") {
        (a.trim(), b.trim())
    } else if let Some(rest) = s.trim_start().strip_prefix("at ") {
        ("", rest.trim())
    } else {
        (s.trim(), "")
    }
}

fn split_round_opt(s: &str) -> Option<(&str, &str)> {
    s.split_once(" round ")
}

fn split_fn(s: &str) -> Option<(&str, &str)> {
    let open = s.find('(')?;
    s.ends_with(')')
        .then(|| (s[..open].trim(), &s[open + 1..s.len() - 1]))
}
