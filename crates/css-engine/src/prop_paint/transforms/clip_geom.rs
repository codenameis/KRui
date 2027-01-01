//! `clip-path` coordinate, radius, SVG path, and token-splitting helpers.

use crate::calc_expr::{CalcEvalCtx, CssDimValue, parse_dim_value};
use crate::css_split::split_top_level_ws;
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

pub(super) fn parse_clip_center(at_part: &str, ctx: CalcEvalCtx) -> Option<(ClipCoord, ClipCoord)> {
    let trimmed = at_part.trim();
    if trimmed.is_empty() {
        return Some((ClipCoord::frac(0.5), ClipCoord::frac(0.5)));
    }
    let toks = split_top_level_ws(trimmed);
    match toks.as_slice() {
        [x] => Some((parse_clip_coord(x, ctx)?, ClipCoord::frac(0.5))),
        [x, y] => Some((parse_clip_coord(x, ctx)?, parse_clip_coord(y, ctx)?)),
        _ => None,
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
    let bytes = s.as_bytes();
    let mut depth = 0_usize;
    for i in 0..bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ if depth == 0
                && i + 2 <= bytes.len()
                && bytes[i..i + 2].eq_ignore_ascii_case(b"at")
                && (i == 0 || bytes[i - 1].is_ascii_whitespace())
                && bytes.get(i + 2).is_some_and(u8::is_ascii_whitespace) =>
            {
                return (s[..i].trim(), s[i + 2..].trim());
            }
            _ => {}
        }
    }
    (s.trim(), "")
}

pub(super) fn split_round_opt(s: &str) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    let mut depth = 0_usize;
    for i in 0..bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ if depth == 0
                && i + 5 <= bytes.len()
                && bytes[i..i + 5].eq_ignore_ascii_case(b"round")
                && i.checked_sub(1)
                    .is_some_and(|p| bytes[p].is_ascii_whitespace())
                && bytes.get(i + 5).is_some_and(u8::is_ascii_whitespace) =>
            {
                return Some((s[..i].trim(), s[i + 5..].trim()));
            }
            _ => {}
        }
    }
    None
}

pub(super) fn split_fn(s: &str) -> Option<(&str, &str)> {
    let open = s.find('(')?;
    s.ends_with(')')
        .then(|| (s[..open].trim(), &s[open + 1..s.len() - 1]))
}
