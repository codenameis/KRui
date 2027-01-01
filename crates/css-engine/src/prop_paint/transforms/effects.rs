//! Origin/axis length conversion, `filter`, `backdrop-filter`, and `clip-path` parsing.

use super::clip_geom::{
    parse_clip_center, parse_clip_coord, parse_clip_radius, parse_clip_svg_path, split_at_opt,
    split_fn, split_round_opt,
};
use crate::calc_expr::{
    CalcEvalCtx, CssDimValue, parse_dim_value, parse_length_px, parse_number_expr,
};
use crate::css_split::split_top_level_ws;
use krui_style::{
    ClipFillRule, ClipPolygonRef, ClipRadius, ClipShape, CssFilterEffect, OriginAxis,
    TransformLength, TranslateAxis,
};

enum OriginTok {
    Horiz(OriginAxis),
    Vert(OriginAxis),
    Center,
    Dim(OriginAxis),
}

fn classify_origin_tok(tok: &str, ctx: CalcEvalCtx) -> Option<OriginTok> {
    match tok.to_ascii_lowercase().as_str() {
        "left" => Some(OriginTok::Horiz(OriginAxis::Percent(0.0))),
        "right" => Some(OriginTok::Horiz(OriginAxis::Percent(100.0))),
        "top" => Some(OriginTok::Vert(OriginAxis::Percent(0.0))),
        "bottom" => Some(OriginTok::Vert(OriginAxis::Percent(100.0))),
        "center" => Some(OriginTok::Center),
        _ => match parse_dim_value(tok, ctx)? {
            CssDimValue::Px(p) => Some(OriginTok::Dim(OriginAxis::Px(p))),
            CssDimValue::Percent(p) => Some(OriginTok::Dim(OriginAxis::Percent(p))),
            CssDimValue::Calc(expr) => Some(OriginTok::Dim(match expr.try_decompose_linear() {
                Some((px, pct)) => OriginAxis::Calc { px, pct },
                None => OriginAxis::CalcExpr(expr.to_style_calc_len()),
            })),
            CssDimValue::Auto | CssDimValue::None => None,
        },
    }
}

pub(super) fn parse_origin_pair(v: &str, ctx: CalcEvalCtx) -> Option<(OriginAxis, OriginAxis)> {
    let toks = split_top_level_ws(v);
    let (a_s, b_s) = match toks.as_slice() {
        [single] => {
            return Some(match classify_origin_tok(single, ctx)? {
                OriginTok::Horiz(x) | OriginTok::Dim(x) => (x, OriginAxis::CENTER),
                OriginTok::Vert(y) => (OriginAxis::CENTER, y),
                OriginTok::Center => (OriginAxis::CENTER, OriginAxis::CENTER),
            });
        }
        [a, b] => (*a, *b),
        [a, b, z] => {
            let _ = parse_length_px(z, ctx)?;
            (*a, *b)
        }
        _ => return None,
    };
    let a = classify_origin_tok(a_s, ctx)?;
    let b = classify_origin_tok(b_s, ctx)?;
    match (a, b) {
        (OriginTok::Horiz(x), OriginTok::Vert(y)) | (OriginTok::Vert(y), OriginTok::Horiz(x)) => {
            Some((x, y))
        }
        (OriginTok::Horiz(x), OriginTok::Center) | (OriginTok::Center, OriginTok::Horiz(x)) => {
            Some((x, OriginAxis::CENTER))
        }
        (OriginTok::Center, OriginTok::Vert(y)) | (OriginTok::Vert(y), OriginTok::Center) => {
            Some((OriginAxis::CENTER, y))
        }
        (OriginTok::Center, OriginTok::Center) => Some((OriginAxis::CENTER, OriginAxis::CENTER)),
        (OriginTok::Horiz(x) | OriginTok::Dim(x), OriginTok::Dim(y)) => Some((x, y)),
        (OriginTok::Center, OriginTok::Dim(y)) => Some((OriginAxis::CENTER, y)),
        (OriginTok::Dim(x), OriginTok::Vert(y)) => Some((x, y)),
        (OriginTok::Dim(x), OriginTok::Center) => Some((x, OriginAxis::CENTER)),
        _ => None,
    }
}

pub(super) fn to_tlen(tok: &str, ctx: CalcEvalCtx) -> Option<TransformLength> {
    match parse_dim_value(tok, ctx)? {
        CssDimValue::Px(p) => Some(TransformLength::px(p)),
        CssDimValue::Percent(p) => Some(TransformLength::percent(p)),
        CssDimValue::Calc(e) => match e.try_decompose_linear() {
            Some((px, pct)) => Some(TransformLength {
                px,
                pct,
                calc: krui_style::CalcLenRef::EMPTY,
            }),
            None => Some(TransformLength::calc_expr(e.to_style_calc_len())),
        },
        CssDimValue::Auto | CssDimValue::None => None,
    }
}

pub(super) fn to_translate_axis(tok: &str, ctx: CalcEvalCtx) -> Option<TranslateAxis> {
    match parse_dim_value(tok, ctx)? {
        CssDimValue::Px(p) => Some(TranslateAxis::Px(p)),
        CssDimValue::Percent(p) => Some(TranslateAxis::Percent(p)),
        CssDimValue::Calc(e) => match e.try_decompose_linear() {
            Some((px, pct)) => Some(TranslateAxis::Calc { px, pct }),
            None => Some(TranslateAxis::CalcExpr(e.to_style_calc_len())),
        },
        CssDimValue::Auto | CssDimValue::None => None,
    }
}

pub(super) fn parse_scale_val(tok: &str, ctx: CalcEvalCtx) -> Option<f32> {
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

pub(super) fn parse_filter(v: &str, ctx: CalcEvalCtx) -> Option<CssFilterEffect> {
    if v.eq_ignore_ascii_case("none") {
        return Some(CssFilterEffect::IDENTITY);
    }
    let toks = split_top_level_ws(v);
    if toks.is_empty() {
        return None;
    }
    let mut fx = CssFilterEffect::IDENTITY;
    for tok in toks {
        let (fname, inner) = split_fn(tok)?;
        let val = inner.trim();
        match fname.to_ascii_lowercase().as_str() {
            "blur" => fx.blur_px = fx.blur_px.max(parse_length_px(val, ctx)?.max(0.0)),
            "brightness" => {
                let next = fx.brightness * parse_scale_val(val, ctx)?.max(0.0);
                if !next.is_finite() {
                    return None;
                }
                fx.brightness = next;
            }
            "contrast" => {
                let next = fx.contrast * parse_scale_val(val, ctx)?.max(0.0);
                if !next.is_finite() {
                    return None;
                }
                fx.contrast = next;
            }
            "saturate" => {
                let next = fx.saturate * parse_scale_val(val, ctx)?.max(0.0);
                if !next.is_finite() {
                    return None;
                }
                fx.saturate = next;
            }
            "grayscale" => fx.grayscale = parse_scale_val(val, ctx)?.clamp(0.0, 1.0),
            "invert" => fx.invert = parse_scale_val(val, ctx)?.clamp(0.0, 1.0),
            "sepia" => fx.sepia = parse_scale_val(val, ctx)?.clamp(0.0, 1.0),
            "opacity" => {
                let next = fx.opacity * parse_scale_val(val, ctx)?.clamp(0.0, 1.0);
                if !next.is_finite() {
                    return None;
                }
                fx.opacity = next;
            }
            _ => return None,
        }
    }
    Some(fx)
}

pub(super) fn parse_backdrop_blur(v: &str, ctx: CalcEvalCtx) -> Option<f32> {
    if v.eq_ignore_ascii_case("none") {
        return Some(0.0);
    }
    let toks = split_top_level_ws(v);
    if toks.is_empty() {
        return None;
    }
    let mut max_blur = 0.0_f32;
    for tok in toks {
        let (fname, inner) = split_fn(tok)?;
        let val = inner.trim();
        match fname.to_ascii_lowercase().as_str() {
            "blur" => max_blur = max_blur.max(parse_length_px(val, ctx)?.max(0.0)),
            "brightness" | "contrast" | "saturate" | "grayscale" | "invert" | "sepia"
            | "opacity" => {
                let _ = parse_scale_val(val, ctx)?;
            }
            _ => return None,
        }
    }
    Some(max_blur)
}

pub(super) fn parse_clip_path(v: &str, ctx: CalcEvalCtx) -> Option<Option<ClipShape>> {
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
    let (cx, cy) = parse_clip_center(at_part, ctx)?;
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
    let (cx, cy) = parse_clip_center(at_part, ctx)?;
    Some(ClipShape::Ellipse { cx, cy, rx, ry })
}

fn parse_clip_inset(inner: &str, ctx: CalcEvalCtx) -> Option<ClipShape> {
    let (edges_s, radii) = if let Some((l, r)) = split_round_opt(inner) {
        let r_toks = split_top_level_ws(r.trim());
        let mut r_vals = Vec::with_capacity(r_toks.len());
        for rt in r_toks {
            let px = parse_length_px(rt, ctx)?;
            if px < 0.0 || !px.is_finite() {
                return None;
            }
            r_vals.push(px);
        }
        let rad = match r_vals.as_slice() {
            [a] => [*a, *a, *a, *a],
            [tl_br, tr_bl] => [*tl_br, *tr_bl, *tl_br, *tr_bl],
            [tl, tr_bl, br] => [*tl, *tr_bl, *br, *tr_bl],
            [tl, tr, br, bl] => [*tl, *tr, *br, *bl],
            _ => return None,
        };
        (l, rad)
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
    let parts = crate::css_split::split_top_level_commas(inner);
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
