//! `clip-path` coordinate, radius, SVG path, and token-splitting helpers.

use crate::calc_expr::{parse_dim_value, CalcEvalCtx, CssDimValue};
use crate::prop_layout::grid::split_top_level_ws;
use krui_style::{ClipCoord, ClipFillRule, ClipPathCmd, ClipPathCmdsRef, ClipRadius, ClipShape};

pub(super) fn parse_clip_svg_path(inner: &str) -> Option<ClipShape> {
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

pub(super) fn parse_clip_radius(tok: &str, ctx: CalcEvalCtx) -> Option<ClipRadius> {
    match tok.to_ascii_lowercase().as_str() {
        "closest-side" => Some(ClipRadius::ClosestSide),
        "farthest-side" => Some(ClipRadius::FarthestSide),
        _ => parse_clip_coord(tok, ctx).map(ClipRadius::Length),
    }
}

pub(super) fn parse_clip_center(at_part: &str, ctx: CalcEvalCtx) -> (ClipCoord, ClipCoord) {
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

pub(super) fn parse_clip_coord(tok: &str, ctx: CalcEvalCtx) -> Option<ClipCoord> {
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

pub(super) fn split_at_opt(s: &str) -> (&str, &str) {
    if let Some((a, b)) = s.split_once(" at ") {
        (a.trim(), b.trim())
    } else if let Some(rest) = s.trim_start().strip_prefix("at ") {
        ("", rest.trim())
    } else {
        (s.trim(), "")
    }
}

pub(super) fn split_round_opt(s: &str) -> Option<(&str, &str)> {
    s.split_once(" round ")
}

pub(super) fn split_fn(s: &str) -> Option<(&str, &str)> {
    let open = s.find('(')?;
    s.ends_with(')')
        .then(|| (s[..open].trim(), &s[open + 1..s.len() - 1]))
}
