//! Non-box shorthand longhand extractors for CSS Cascade `revert` / `revert-layer` fallbacks.

use super::shorthand_anim::first_comma_layer;
use crate::css_split::{split_top_level_commas, split_top_level_ws};

pub(super) fn extract_non_box_longhand<'a>(sh: &str, val: &'a str, prop: &str) -> Option<&'a str> {
    let tr = val.trim();
    match sh {
        "border"
        | "border-top"
        | "border-right"
        | "border-bottom"
        | "border-left"
        | "border-inline"
        | "border-block"
        | "border-inline-start"
        | "border-inline-end"
        | "border-block-start"
        | "border-block-end"
        | "outline" => extract_border_or_outline(sh, tr, prop),
        "border-radius" => extract_border_radius(tr, prop),
        "flex" => extract_flex(tr, prop),
        "flex-flow" => extract_flex_flow(tr, prop),
        "grid-column" | "grid-row" => extract_grid_pair(tr, prop),
        "place-items" | "place-self" | "contain-intrinsic-size" | "text-box" => {
            extract_two_value_shorthand(sh, tr, prop)
        }
        "background" => extract_background(tr, prop),
        "font" => extract_font(tr, prop),
        "transition" => super::shorthand_anim::extract_transition(tr, prop),
        "animation" => super::shorthand_anim::extract_animation(tr, prop),
        _ => None,
    }
}

fn is_line_style_kw(tok: &str) -> bool {
    const KWS: &str = "none hidden dotted dashed solid double groove ridge inset outset";
    KWS.split(' ').any(|k| tok.eq_ignore_ascii_case(k))
}

fn is_line_width_tok(tok: &str) -> bool {
    let lo = tok.to_ascii_lowercase();
    matches!(lo.as_str(), "thin" | "medium" | "thick")
        || lo.as_bytes().first().is_some_and(u8::is_ascii_digit)
        || lo.starts_with('.')
        || lo.starts_with("calc(")
        || lo.starts_with("min(")
        || lo.starts_with("max(")
        || lo.starts_with("clamp(")
}

fn assign_single_border_var<'a>(
    var_toks: &[&'a str],
    width: &mut Option<&'a str>,
    style: &mut Option<&'a str>,
    color: &mut Option<&'a str>,
) -> bool {
    let [vt] = var_toks else {
        return var_toks.is_empty();
    };
    if width.is_none() && style.is_some() && color.is_some() {
        *width = Some(*vt);
        true
    } else if style.is_none() && width.is_some() && color.is_some() {
        *style = Some(*vt);
        true
    } else if color.is_none() && width.is_some() && style.is_some() {
        *color = Some(*vt);
        true
    } else {
        false
    }
}

fn extract_border_or_outline<'a>(sh: &str, val: &'a str, prop: &str) -> Option<&'a str> {
    if matches!(sh, "border" | "border-inline" | "border-block")
        && matches!(
            prop,
            "border-top"
                | "border-right"
                | "border-bottom"
                | "border-left"
                | "border-inline"
                | "border-block"
                | "border-inline-start"
                | "border-inline-end"
                | "border-block-start"
                | "border-block-end"
        )
    {
        return Some(val);
    }
    let toks = split_top_level_ws(val);
    let (mut width, mut style, mut color) = (None, None, None);
    let mut var_toks: smallvec::SmallVec<[&str; 2]> = smallvec::SmallVec::new();
    for tok in toks {
        if style.is_none() && is_line_style_kw(tok) {
            style = Some(tok);
        } else if width.is_none() && is_line_width_tok(tok) {
            width = Some(tok);
        } else if crate::css_split::contains_var_ascii(tok) {
            var_toks.push(tok);
        } else if color.is_none() {
            color = Some(tok);
        }
    }
    if !assign_single_border_var(&var_toks, &mut width, &mut style, &mut color) {
        return None;
    }
    if prop.ends_with("-width") {
        Some(width.unwrap_or("medium"))
    } else if prop.ends_with("-style") {
        Some(style.unwrap_or("none"))
    } else if prop.ends_with("-color") {
        Some(color.unwrap_or("currentColor"))
    } else {
        None
    }
}

fn extract_border_radius<'a>(val: &'a str, prop: &str) -> Option<&'a str> {
    let idx = match prop {
        "border-top-left-radius" | "border-start-start-radius" => 0,
        "border-top-right-radius" | "border-start-end-radius" => 1,
        "border-bottom-right-radius" | "border-end-end-radius" => 2,
        "border-bottom-left-radius" | "border-end-start-radius" => 3,
        _ => return None,
    };
    let horiz = split_top_level_slash(val).0;
    let toks = split_top_level_ws(horiz);
    match toks.as_slice() {
        [a] => Some(*a),
        [tl_br, tr_bl] => Some(if idx % 2 == 0 { *tl_br } else { *tr_bl }),
        [tl, tr_bl, br] => Some(match idx {
            0 => *tl,
            2 => *br,
            _ => *tr_bl,
        }),
        [tl, tr, br, bl] => Some([*tl, *tr, *br, *bl][idx]),
        _ => None,
    }
}

fn is_flex_basis_tok(tok: &str) -> bool {
    let lo = tok.to_ascii_lowercase();
    matches!(lo.as_str(), "auto" | "content" | "0")
        || lo.starts_with("calc(")
        || lo.starts_with("min(")
        || lo.starts_with("max(")
        || lo.starts_with("clamp(")
        || (tok.parse::<f32>().is_err()
            && lo
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_digit() || *b == b'.'))
}

fn extract_flex<'a>(val: &'a str, prop: &str) -> Option<&'a str> {
    let lo = val.to_ascii_lowercase();
    let (grow, shrink, basis) = match lo.as_str() {
        "none" => ("0", "0", "auto"),
        "auto" => ("1", "1", "auto"),
        "initial" => ("0", "1", "auto"),
        _ => {
            let toks = split_top_level_ws(val);
            match toks.as_slice() {
                [a] if is_flex_basis_tok(a) && a.parse::<f32>().is_err() => ("1", "1", *a),
                [a] => (*a, "1", "0%"),
                [a, b] if is_flex_basis_tok(a) && a.parse::<f32>().is_err() => (*b, "1", *a),
                [a, b] if is_flex_basis_tok(b) && b.parse::<f32>().is_err() => (*a, "1", *b),
                [a, b] => (*a, *b, "0%"),
                [a, b, c] if is_flex_basis_tok(a) && a.parse::<f32>().is_err() => (*b, *c, *a),
                [a, b, c] => (*a, *b, *c),
                _ => return None,
            }
        }
    };
    match prop {
        "flex-grow" => Some(grow),
        "flex-shrink" => Some(shrink),
        "flex-basis" => Some(basis),
        _ => None,
    }
}

fn extract_flex_flow<'a>(val: &'a str, prop: &str) -> Option<&'a str> {
    let mut dir = "row";
    let mut wrap = "nowrap";
    for tok in split_top_level_ws(val) {
        let lo = tok.to_ascii_lowercase();
        if matches!(
            lo.as_str(),
            "row" | "row-reverse" | "column" | "column-reverse"
        ) {
            dir = tok;
        } else if matches!(lo.as_str(), "nowrap" | "wrap" | "wrap-reverse") {
            wrap = tok;
        }
    }
    match prop {
        "flex-direction" => Some(dir),
        "flex-wrap" => Some(wrap),
        _ => None,
    }
}

fn extract_grid_pair<'a>(val: &'a str, prop: &str) -> Option<&'a str> {
    let (start, end) = split_top_level_slash(val);
    if prop.ends_with("-start") {
        Some(start)
    } else if prop.ends_with("-end") {
        Some(end.unwrap_or("auto"))
    } else {
        None
    }
}

fn extract_two_value_shorthand<'a>(sh: &str, val: &'a str, prop: &str) -> Option<&'a str> {
    let is_first = match (sh, prop) {
        ("place-items", "align-items")
        | ("place-self", "align-self")
        | ("contain-intrinsic-size", "contain-intrinsic-width")
        | ("text-box", "text-box-trim") => true,
        ("place-items", "justify-items")
        | ("place-self", "justify-self")
        | ("contain-intrinsic-size", "contain-intrinsic-height")
        | ("text-box", "text-box-edge") => false,
        _ => return None,
    };
    let toks = split_top_level_ws(val);
    match toks.as_slice() {
        [a] => Some(*a),
        [a, b] => Some(if is_first { *a } else { *b }),
        _ => None,
    }
}

fn is_bg_image_tok(tok: &str) -> bool {
    let lo = tok.to_ascii_lowercase();
    lo.starts_with("url(") || lo.contains("gradient(")
}

fn is_bg_pos_or_size_kw(tok: &str) -> bool {
    let lo = tok.to_ascii_lowercase();
    const KWS: &str = "left right top bottom center cover contain auto";
    KWS.split(' ').any(|k| k == lo)
        || lo.as_bytes().first().is_some_and(u8::is_ascii_digit)
        || ["-", ".", "calc(", "min(", "max(", "clamp("]
            .iter()
            .any(|p| lo.starts_with(p))
}

fn is_bg_repeat_or_box_kw(tok: &str) -> bool {
    const KWS: &str = concat!(
        "repeat repeat-x repeat-y no-repeat space round ",
        "fixed local scroll border-box padding-box content-box none"
    );
    KWS.split(' ').any(|k| tok.eq_ignore_ascii_case(k))
}

fn take_tok_span<'a>(src: &'a str, first: &'a str, second: Option<&'a str>) -> Option<&'a str> {
    let base = src.as_ptr().addr();
    let start = first.as_ptr().addr().checked_sub(base)?;
    let last = second.unwrap_or(first);
    let end = last
        .as_ptr()
        .addr()
        .checked_sub(base)?
        .checked_add(last.len())?;
    (start <= end).then(|| src.get(start..end)).flatten()
}

fn extract_background<'a>(val: &'a str, prop: &str) -> Option<&'a str> {
    let layer = if prop == "background-color" {
        split_top_level_commas(val)
            .into_iter()
            .last()
            .unwrap_or(val)
    } else {
        first_comma_layer(val)
    };
    let (before_slash, after_slash) = split_top_level_slash(layer);
    let toks = split_top_level_ws(before_slash);
    let after_toks = after_slash.map(split_top_level_ws).unwrap_or_default();
    let size_cnt = after_toks
        .iter()
        .take(2)
        .take_while(|t| is_bg_pos_or_size_kw(t))
        .count();
    match prop {
        "background-image" => Some(
            toks.iter()
                .copied()
                .find(|t| is_bg_image_tok(t))
                .unwrap_or("none"),
        ),
        "background-size" => Some(match (after_slash, size_cnt) {
            (Some(s), 2) => take_tok_span(s, after_toks[0], Some(after_toks[1])).unwrap_or("auto"),
            (Some(_), 1) => after_toks[0],
            _ => "auto",
        }),
        "background-position" => Some(match toks.iter().position(|t| is_bg_pos_or_size_kw(t)) {
            Some(i) => {
                let sec = toks.get(i + 1).copied().filter(|t| is_bg_pos_or_size_kw(t));
                take_tok_span(before_slash, toks[i], sec).unwrap_or("0% 0%")
            }
            None => "0% 0%",
        }),
        "background-color" => {
            let mut saw_var = false;
            after_toks
                .get(size_cnt..)
                .unwrap_or(&[])
                .iter()
                .rev()
                .chain(toks.iter().rev())
                .copied()
                .filter(|t| {
                    !is_bg_image_tok(t) && !is_bg_repeat_or_box_kw(t) && !is_bg_pos_or_size_kw(t)
                })
                .find(|t| {
                    if t.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("var(")) {
                        saw_var = true;
                        false
                    } else {
                        true
                    }
                })
                .or((!saw_var).then_some("transparent"))
        }
        _ => None,
    }
}

fn is_font_size_tok(tok: &str) -> bool {
    const KWS: &str = "xx-small x-small small medium large x-large xx-large";
    const FNS: [&str; 5] = ["calc", "clamp", "min", "max", "var"];
    tok.as_bytes().first().is_some_and(u8::is_ascii_digit)
        || tok.starts_with('.')
        || crate::css_split::split_outer_function(tok)
            .is_some_and(|(n, _)| FNS.iter().any(|f| n.eq_ignore_ascii_case(f)))
        || KWS.split(' ').any(|k| tok.eq_ignore_ascii_case(k))
}

fn is_font_weight_kw(tok: &str) -> bool {
    let lo = tok.to_ascii_lowercase();
    matches!(lo.as_str(), "bold" | "bolder" | "lighter")
        || lo
            .parse::<f32>()
            .ok()
            .is_some_and(|w| w.is_finite() && (1.0..=1000.0).contains(&w))
}

fn split_font_line_height<'a>(lh: Option<&'a str>, tail: &'a str) -> (&'a str, &'a str) {
    if let Some(l) = lh.filter(|s| !s.is_empty()) {
        return (l, tail);
    }
    if lh.is_some() || tail.starts_with('/') {
        let after = tail.strip_prefix('/').unwrap_or(tail).trim_start();
        let end = next_top_level_ws(after);
        if let Some(l) = after.get(..end).filter(|s| !s.is_empty()) {
            return (l, after.get(end..).unwrap_or("").trim());
        }
    }
    ("normal", tail)
}

fn next_top_level_ws(s: &str) -> usize {
    let (mut depth, mut quote) = (0_u32, 0_u8);
    let bytes = s.as_bytes();
    let mut i = 0_usize;
    while i < bytes.len() {
        let b = bytes[i];
        if quote != 0 {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == quote {
                quote = 0;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = b,
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                _ if depth == 0 && b.is_ascii_whitespace() => return i,
                _ => {}
            }
        }
        i += 1;
    }
    s.len()
}

fn extract_font<'a>(val: &'a str, prop: &str) -> Option<&'a str> {
    let (mut style, mut weight, mut size, mut line_height, mut family) =
        ("normal", "normal", None, "normal", None);
    let mut offset = 0_usize;
    while let Some(rest) = val.get(offset..).map(str::trim_start) {
        if rest.is_empty() {
            break;
        }
        let end_rel = next_top_level_ws(rest);
        let tok = rest.get(..end_rel)?;
        let lo = tok.to_ascii_lowercase();
        if matches!(lo.as_str(), "italic" | "oblique") {
            style = tok;
        } else if is_font_weight_kw(tok) {
            weight = tok;
        } else if lo != "normal" {
            let (sz, lh) = split_top_level_slash(tok);
            if is_font_size_tok(sz) {
                size = Some(sz);
                let (parsed_lh, tail) = split_font_line_height(lh, rest.get(end_rel..)?.trim());
                line_height = parsed_lh;
                family = (!tail.is_empty()).then_some(tail);
                break;
            }
        }
        offset = val.len() - rest.len() + end_rel;
    }
    match prop {
        "font-style" => Some(style),
        "font-weight" => Some(weight),
        "font-size" => size,
        "line-height" => Some(line_height),
        "font-family" => family,
        _ => None,
    }
}

fn split_top_level_slash(s: &str) -> (&str, Option<&str>) {
    let mut depth = 0_u32;
    for (i, b) in s.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b'/' if depth == 0 => {
                let left = s.get(..i).unwrap_or(s).trim();
                let right = s.get(i + 1..).map(str::trim);
                return (left, right);
            }
            _ => {}
        }
    }
    (s.trim(), None)
}

#[cfg(test)]
mod tests {
    use super::extract_non_box_longhand;

    #[test]
    fn extracts_background_edge_cases() {
        let bg = "url(a.png) center / cover rgb(18, 52, 86)";
        let bg2 = "linear-gradient(red, blue) left top / 100px 50% rgb(18, 52, 86)";
        let bg3 = "url(top.png) top left";
        let bg4 = "linear-gradient(to left, rgb(1, 1, 1), rgb(2, 2, 2)) left top";
        for (val, prop, want) in [
            (bg, "background-image", Some("url(a.png)")),
            (bg, "background-position", Some("center")),
            (bg, "background-size", Some("cover")),
            (bg, "background-color", Some("rgb(18, 52, 86)")),
            (bg2, "background-position", Some("left top")),
            (bg2, "background-size", Some("100px 50%")),
            (bg2, "background-color", Some("rgb(18, 52, 86)")),
            (bg3, "background-position", Some("top left")),
            (bg4, "background-position", Some("left top")),
        ] {
            assert_eq!(extract_non_box_longhand("background", val, prop), want);
        }
    }

    #[test]
    fn extracts_flex_and_font_edge_cases() {
        for (val, prop, want) in [
            ("200px 1", "flex-grow", Some("1")),
            ("200px 1", "flex-basis", Some("200px")),
            ("200px 1 2", "flex-grow", Some("1")),
            ("200px 1 2", "flex-shrink", Some("2")),
            ("200px 1 2", "flex-basis", Some("200px")),
            ("10ch", "flex-basis", Some("10ch")),
            ("10dvh", "flex-basis", Some("10dvh")),
        ] {
            assert_eq!(extract_non_box_longhand("flex", val, prop), want);
        }

        let font = "italic bold 16px / 24px Inter";
        for (prop, want) in [
            ("font-style", Some("italic")),
            ("font-weight", Some("bold")),
            ("font-size", Some("16px")),
            ("line-height", Some("24px")),
            ("font-family", Some("Inter")),
        ] {
            assert_eq!(extract_non_box_longhand("font", font, prop), want);
        }
    }
}
