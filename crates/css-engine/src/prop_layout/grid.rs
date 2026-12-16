//! CSS Grid property parsers (`grid-template-columns/rows`, `repeat`, `minmax`, `grid-column/row`, `grid-auto-flow`).

use crate::calc_expr::{parse_dim_value, CalcEvalCtx, CssDimValue};
use krui_style::{
    AutoRepeatMode, GridAutoFlow, GridLinePair, GridMaxTrack, GridMinTrack, GridPlacementAtom,
    GridTrack, GridTrackList, LayoutStyle, MAX_GRID_TRACKS,
};

pub(super) fn apply_grid_prop(
    name: &str,
    value: &str,
    ctx: CalcEvalCtx,
    layout: &mut LayoutStyle,
) -> bool {
    match name {
        "grid-template-columns" => {
            if let Some(list) = parse_track_list(value, ctx) {
                layout.grid_template_columns = list;
                true
            } else {
                false
            }
        }
        "grid-template-rows" => {
            if let Some(list) = parse_track_list(value, ctx) {
                layout.grid_template_rows = list;
                true
            } else {
                false
            }
        }
        "grid-auto-flow" => parse_auto_flow(value)
            .map(|f| {
                layout.grid_auto_flow = f;
                true
            })
            .unwrap_or(false),
        "grid-column" => parse_line_pair(value)
            .map(|p| {
                layout.grid_column = p;
                true
            })
            .unwrap_or(false),
        "grid-column-start" => parse_placement_atom(value)
            .map(|a| {
                layout.grid_column.start = a;
                true
            })
            .unwrap_or(false),
        "grid-column-end" => parse_placement_atom(value)
            .map(|a| {
                layout.grid_column.end = a;
                true
            })
            .unwrap_or(false),
        "grid-row" => parse_line_pair(value)
            .map(|p| {
                layout.grid_row = p;
                true
            })
            .unwrap_or(false),
        "grid-row-start" => parse_placement_atom(value)
            .map(|a| {
                layout.grid_row.start = a;
                true
            })
            .unwrap_or(false),
        "grid-row-end" => parse_placement_atom(value)
            .map(|a| {
                layout.grid_row.end = a;
                true
            })
            .unwrap_or(false),
        _ => false,
    }
}

fn parse_track_list(raw: &str, ctx: CalcEvalCtx) -> Option<GridTrackList> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("none") {
        return Some(GridTrackList::EMPTY);
    }
    let toks = split_top_level_ws(s);
    if toks.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(toks.len());
    for tok in toks {
        if let Some(rep_inner) = strip_ci_fn(tok, "repeat") {
            let expanded = parse_repeat_fn(rep_inner, ctx)?;
            out.extend(expanded);
        } else {
            out.push(parse_single_track(tok, ctx)?);
        }
        if out.len() >= MAX_GRID_TRACKS {
            break;
        }
    }
    (!out.is_empty()).then(|| GridTrackList::from_slice(&out))
}

fn parse_repeat_fn(inner: &str, ctx: CalcEvalCtx) -> Option<Vec<GridTrack>> {
    let (count_raw, track_raw) = split_first_comma(inner)?;
    let count_s = count_raw.trim().to_ascii_lowercase();
    if count_s == "auto-fit" || count_s == "auto-fill" {
        let mode = if count_s == "auto-fit" {
            AutoRepeatMode::AutoFit
        } else {
            AutoRepeatMode::AutoFill
        };
        let track = parse_single_track(track_raw.trim(), ctx)?;
        let (min, max) = match track {
            GridTrack::MinMax { min, max } => (min, max),
            GridTrack::MinMaxPxFr { min_px, max_fr } => {
                (GridMinTrack::Px(min_px), GridMaxTrack::Fr(max_fr))
            }
            GridTrack::Px(p) => (GridMinTrack::Px(p), GridMaxTrack::Px(p)),
            GridTrack::Percent(p) => (GridMinTrack::Percent(p), GridMaxTrack::Percent(p)),
            GridTrack::Fr(f) => (GridMinTrack::Auto, GridMaxTrack::Fr(f)),
            GridTrack::Auto => (GridMinTrack::Auto, GridMaxTrack::Auto),
            GridTrack::MinContent => (GridMinTrack::MinContent, GridMaxTrack::MinContent),
            GridTrack::MaxContent => (GridMinTrack::MaxContent, GridMaxTrack::MaxContent),
            GridTrack::AutoRepeat { .. } => return None,
        };
        return Some(vec![GridTrack::AutoRepeat { mode, min, max }]);
    }
    let count = count_s.parse::<usize>().ok().filter(|&n| n > 0)?;
    let clamped = count.min(MAX_GRID_TRACKS);
    let inner_toks = split_top_level_ws(track_raw.trim());
    let mut pattern = Vec::with_capacity(inner_toks.len());
    for t in inner_toks {
        pattern.push(parse_single_track(t, ctx)?);
    }
    if pattern.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity((clamped * pattern.len()).min(MAX_GRID_TRACKS));
    for _ in 0..clamped {
        for &tr in &pattern {
            if out.len() >= MAX_GRID_TRACKS {
                break;
            }
            out.push(tr);
        }
    }
    Some(out)
}

fn parse_single_track(tok: &str, ctx: CalcEvalCtx) -> Option<GridTrack> {
    let t = tok.trim();
    if let Some(inner) = strip_ci_fn(t, "minmax") {
        let (min_s, max_s) = split_first_comma(inner)?;
        let min = parse_min_track(min_s.trim(), ctx)?;
        let max = parse_max_track(max_s.trim(), ctx)?;
        if let (GridMinTrack::Px(min_px), GridMaxTrack::Fr(max_fr)) = (min, max) {
            return Some(GridTrack::MinMaxPxFr { min_px, max_fr });
        }
        return Some(GridTrack::MinMax { min, max });
    }
    match t.to_ascii_lowercase().as_str() {
        "auto" => Some(GridTrack::Auto),
        "min-content" => Some(GridTrack::MinContent),
        "max-content" => Some(GridTrack::MaxContent),
        low => {
            if let Some(fr_s) = low.strip_suffix("fr") {
                let fr = fr_s
                    .trim()
                    .parse::<f32>()
                    .ok()
                    .filter(|v| v.is_finite() && *v >= 0.0)?;
                return Some(GridTrack::Fr(fr));
            }
            match parse_dim_value(t, ctx)? {
                CssDimValue::Px(px) => Some(GridTrack::Px(px.max(0.0))),
                CssDimValue::Percent(pct) => Some(GridTrack::Percent(pct.max(0.0))),
                CssDimValue::Calc(expr) => expr.try_fixed_px().map(|px| GridTrack::Px(px.max(0.0))),
                CssDimValue::Auto | CssDimValue::None => Some(GridTrack::Auto),
            }
        }
    }
}

fn parse_min_track(s: &str, ctx: CalcEvalCtx) -> Option<GridMinTrack> {
    match s.to_ascii_lowercase().as_str() {
        "auto" => Some(GridMinTrack::Auto),
        "min-content" => Some(GridMinTrack::MinContent),
        "max-content" => Some(GridMinTrack::MaxContent),
        _ => match parse_dim_value(s, ctx)? {
            CssDimValue::Px(px) => Some(GridMinTrack::Px(px.max(0.0))),
            CssDimValue::Percent(pct) => Some(GridMinTrack::Percent(pct.max(0.0))),
            CssDimValue::Calc(expr) => expr.try_fixed_px().map(|px| GridMinTrack::Px(px.max(0.0))),
            _ => None,
        },
    }
}

fn parse_max_track(s: &str, ctx: CalcEvalCtx) -> Option<GridMaxTrack> {
    let low = s.to_ascii_lowercase();
    if let Some(fr_s) = low.strip_suffix("fr") {
        let fr = fr_s
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.0)?;
        return Some(GridMaxTrack::Fr(fr));
    }
    match low.as_str() {
        "auto" => Some(GridMaxTrack::Auto),
        "min-content" => Some(GridMaxTrack::MinContent),
        "max-content" => Some(GridMaxTrack::MaxContent),
        _ => match parse_dim_value(s, ctx)? {
            CssDimValue::Px(px) => Some(GridMaxTrack::Px(px.max(0.0))),
            CssDimValue::Percent(pct) => Some(GridMaxTrack::Percent(pct.max(0.0))),
            CssDimValue::Calc(expr) => expr.try_fixed_px().map(|px| GridMaxTrack::Px(px.max(0.0))),
            _ => None,
        },
    }
}

fn parse_auto_flow(raw: &str) -> Option<GridAutoFlow> {
    let mut parts: Vec<String> = raw
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    parts.sort();
    match parts.as_slice() {
        [a] if a == "row" => Some(GridAutoFlow::Row),
        [a] if a == "column" => Some(GridAutoFlow::Column),
        [a] if a == "dense" => Some(GridAutoFlow::RowDense),
        [a, b] if a == "dense" && b == "row" => Some(GridAutoFlow::RowDense),
        [a, b] if a == "column" && b == "dense" => Some(GridAutoFlow::ColumnDense),
        _ => None,
    }
}

fn parse_line_pair(raw: &str) -> Option<GridLinePair> {
    if let Some((start_s, end_s)) = raw.split_once('/') {
        let start = parse_placement_atom(start_s)?;
        let end = parse_placement_atom(end_s)?;
        Some(GridLinePair { start, end })
    } else {
        let start = parse_placement_atom(raw)?;
        Some(GridLinePair {
            start,
            end: GridPlacementAtom::Auto,
        })
    }
}

fn parse_placement_atom(raw: &str) -> Option<GridPlacementAtom> {
    let s = raw.trim().to_ascii_lowercase();
    if s == "auto" {
        return Some(GridPlacementAtom::Auto);
    }
    if let Some(rest) = s.strip_prefix("span") {
        let n = rest.trim().parse::<u16>().ok().filter(|&v| v > 0)?;
        return Some(GridPlacementAtom::Span(n));
    }
    let line = s.parse::<i16>().ok().filter(|&v| v != 0)?;
    Some(GridPlacementAtom::Line(line))
}

fn strip_ci_fn<'a>(s: &'a str, fn_name: &str) -> Option<&'a str> {
    let t = s.trim();
    let prefix_len = fn_name.len() + 1;
    if t.len() <= prefix_len || !t.ends_with(')') {
        return None;
    }
    if t[..fn_name.len()].eq_ignore_ascii_case(fn_name) && t.as_bytes()[fn_name.len()] == b'(' {
        Some(&t[prefix_len..t.len() - 1])
    } else {
        None
    }
}

fn split_first_comma(s: &str) -> Option<(&str, &str)> {
    let mut depth = 0_u32;
    for (i, &b) in s.as_bytes().iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => return Some((&s[..i], &s[i + 1..])),
            _ => {}
        }
    }
    None
}

pub(crate) fn split_top_level_ws(s: &str) -> Vec<&str> {
    let mut depth = 0_u32;
    let mut start: Option<usize> = None;
    let mut out = Vec::new();
    for (i, &b) in s.as_bytes().iter().enumerate() {
        match b {
            b'(' => {
                if start.is_none() {
                    start = Some(i);
                }
                depth += 1;
            }
            b')' => depth = depth.saturating_sub(1),
            _ if b.is_ascii_whitespace() && depth == 0 => {
                if let Some(st) = start.take() {
                    out.push(&s[st..i]);
                }
            }
            _ => {
                if start.is_none() {
                    start = Some(i);
                }
            }
        }
    }
    if let Some(st) = start {
        out.push(&s[st..]);
    }
    out
}
