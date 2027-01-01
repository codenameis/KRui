//! CSS color, typography, BiDi direction, text-box trim/edge, line-clamp, and `content` parser.

use crate::calc_expr::{CalcEvalCtx, CssDimValue, parse_dim_value, parse_length_px};
use crate::color_parse::{ColorCtx, parse_color_with_ctx};
use crate::computed_style::ComputedNodeStyle;
use crate::css_split::split_top_level_ws;
use krui_style::{
    ColorScheme, FontFamilyStack, FontVariationList, LineHeight, OverflowWrapMode, TextAlign,
    TextAlignOrigin, TextBoxEdge, TextBoxTrim, TextDirection, WhiteSpaceMode, WordBreakMode,
    parse_css_font_weight, parse_text_box_shorthand,
};

#[derive(Clone, Copy, Debug)]
pub(crate) struct FontInheritCtx {
    pub(crate) font_size: f32,
    pub(crate) font_weight: u16,
}

impl FontInheritCtx {
    pub(crate) const fn new(font_size: f32, font_weight: u16) -> Self {
        Self {
            font_size,
            font_weight,
        }
    }
}

pub(crate) fn apply_text_prop(
    name: &str,
    value: &str,
    parent_font: FontInheritCtx,
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let v = value.trim();
    match name {
        "color" => parse_color_with_ctx(v, color_ctx).is_some_and(|c| {
            style.paint.text_color = c;
            style.paint.flags.set_inherits_text_color(false);
            style.paint.flags.set_provides_inherited_text_color(true);
            style.inherited.color = Some(c);
            style.inherited.text.color = Some(c);
            true
        }),
        "color-scheme" => parse_color_scheme(v).is_some_and(|cs| {
            style.inherited.color_scheme = cs;
            true
        }),
        "direction" => apply_direction_prop(v, style),
        "content" => apply_content_prop(v, style),
        _ => {
            apply_font_prop(name, v, parent_font, calc_ctx, style)
                || apply_text_layout_prop(name, v, style)
        }
    }
}

fn apply_direction_prop(v: &str, style: &mut ComputedNodeStyle) -> bool {
    let dir = match v.to_ascii_lowercase().as_str() {
        "ltr" => TextDirection::Ltr,
        "rtl" => TextDirection::Rtl,
        _ => return false,
    };
    style.text.direction = dir;
    style.inherited.text.direction = Some(dir);
    true
}

fn apply_content_prop(v: &str, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("none") || v.eq_ignore_ascii_case("normal") {
        style.content = None;
        return true;
    }
    parse_css_content_string(v).is_some_and(|s| {
        style.content = Some(s);
        true
    })
}

fn apply_font_prop(
    name: &str,
    v: &str,
    parent_font: FontInheritCtx,
    calc_ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let parent_font_size = parent_font.font_size;
    match name {
        "font-size" => parse_font_size(v, parent_font_size, calc_ctx).is_some_and(|sz| {
            let clamped = sz.max(0.0);
            style.text.font_size = clamped;
            style.inherited.font_size_px = clamped;
            style.inherited.text.font_size = Some(clamped);
            true
        }),
        "font-weight" => parse_font_weight(v, parent_font.font_weight).is_some_and(|w| {
            style.text.font_weight = w;
            style.inherited.text.font_weight = Some(w);
            true
        }),
        "font-style" => {
            let toks: Vec<&str> = v.split_whitespace().collect();
            let italic = match toks.as_slice() {
                [k] if k.eq_ignore_ascii_case("normal") => false,
                [k] if k.eq_ignore_ascii_case("italic") || k.eq_ignore_ascii_case("oblique") => {
                    true
                }
                [k, ang] if k.eq_ignore_ascii_case("oblique") => {
                    let Some(deg) = crate::calc_expr::parse_angle_deg(ang) else {
                        return false;
                    };
                    if !(-90.0..=90.0).contains(&deg) {
                        return false;
                    }
                    deg.abs() > 0.0
                }
                _ => return false,
            };
            style.text.italic = italic;
            style.inherited.text.italic = Some(italic);
            true
        }
        "font-family" => {
            let stack = FontFamilyStack::parse_css(v);
            style.text.font_family = stack;
            style.inherited.text.font_family = Some(stack);
            true
        }
        "font-variation-settings" => apply_font_variations_prop(v, style),
        "font" => apply_font_shorthand(v, parent_font_size, calc_ctx, style),
        "line-height" => parse_line_height(v, calc_ctx).is_some_and(|lh| {
            let resolved = lh.resolve_on_element(style.text.font_size);
            style.text.line_height = resolved;
            style.inherited.text.line_height = Some(resolved);
            true
        }),
        "letter-spacing" => {
            let px = if v.eq_ignore_ascii_case("normal") {
                Some(0.0)
            } else {
                parse_length_px(v, calc_ctx)
            };
            px.is_some_and(|px| {
                style.text.letter_spacing_px = px;
                style.inherited.text.letter_spacing_px = Some(px);
                true
            })
        }
        _ => false,
    }
}

fn apply_font_variations_prop(v: &str, style: &mut ComputedNodeStyle) -> bool {
    let vars = if v.eq_ignore_ascii_case("normal") {
        Some(FontVariationList::EMPTY)
    } else {
        FontVariationList::parse_css(v)
    };
    vars.is_some_and(|vars| {
        style.text.variations = vars;
        style.inherited.text.variations = Some(vars);
        true
    })
}

fn apply_text_layout_prop(name: &str, v: &str, style: &mut ComputedNodeStyle) -> bool {
    match name {
        "text-align" => parse_text_align(v, style.text.direction).is_some_and(|ta| {
            style.text.text_align = ta;
            style.text.text_align_origin = TextAlignOrigin::Explicit;
            style.inherited.text.text_align = Some(ta);
            true
        }),
        "white-space" => parse_white_space(v).is_some_and(|ws| {
            style.text.white_space = ws;
            style.inherited.text.white_space = Some(ws);
            true
        }),
        "word-break" => parse_word_break(v, style),
        "overflow-wrap" | "word-wrap" => parse_overflow_wrap(v).is_some_and(|ow| {
            style.text.overflow_wrap = ow;
            style.inherited.text.overflow_wrap = Some(ow);
            true
        }),
        "text-overflow" => match v.to_ascii_lowercase().as_str() {
            "clip" => {
                style.text.text_overflow_ellipsis = false;
                true
            }
            "ellipsis" => {
                style.text.text_overflow_ellipsis = true;
                true
            }
            _ => false,
        },
        "line-clamp" | "-webkit-line-clamp" | "--krui-line-clamp" => {
            if v.eq_ignore_ascii_case("none") {
                style.text.line_clamp = None;
                true
            } else {
                v.parse::<u16>().ok().filter(|n| *n > 0).is_some_and(|n| {
                    style.text.line_clamp = Some(n);
                    true
                })
            }
        }
        "text-box-trim" | "--krui-text-box-trim" => TextBoxTrim::parse_css(v).is_some_and(|tb| {
            style.text.text_box_trim = tb;
            true
        }),
        "text-box-edge" | "--krui-text-box-edge" => TextBoxEdge::parse_css(v).is_some_and(|edge| {
            style.text.text_box_edge = edge;
            style.inherited.text.text_box_edge = Some(edge);
            true
        }),
        "text-box" | "--krui-text-box" => parse_text_box_shorthand(v).is_some_and(|(t, edge)| {
            style.text.text_box_trim = t;
            style.text.text_box_edge = edge;
            style.inherited.text.text_box_edge = Some(edge);
            true
        }),
        _ => false,
    }
}

fn parse_color_scheme(v: &str) -> Option<Option<ColorScheme>> {
    let toks: Vec<String> = v.split_whitespace().map(str::to_ascii_lowercase).collect();
    if toks.is_empty() {
        return None;
    }
    if toks.len() == 1 && toks[0] == "normal" {
        return Some(None);
    }
    let has_light = toks.iter().any(|t| t == "light");
    let has_dark = toks.iter().any(|t| t == "dark");
    let valid_tokens = toks
        .iter()
        .all(|t| matches!(t.as_str(), "light" | "dark" | "only"));
    if !valid_tokens || (!has_light && !has_dark) {
        return None;
    }
    match (has_light, has_dark) {
        (true, true) => Some(None),
        (true, false) => Some(Some(ColorScheme::Light)),
        (false, true) => Some(Some(ColorScheme::Dark)),
        (false, false) => None,
    }
}

fn parse_font_size(v: &str, parent_font_size: f32, calc_ctx: CalcEvalCtx) -> Option<f32> {
    match v.to_ascii_lowercase().as_str() {
        "xx-small" => return Some(9.0),
        "x-small" => return Some(10.0),
        "small" => return Some(13.0),
        "medium" => return Some(16.0),
        "large" => return Some(18.0),
        "x-large" => return Some(24.0),
        "xx-large" => return Some(32.0),
        "smaller" => return Some(parent_font_size / 1.2),
        "larger" => return Some(parent_font_size * 1.2),
        _ => {}
    }
    let ctx = CalcEvalCtx {
        em_px: parent_font_size,
        ..calc_ctx
    };
    match parse_dim_value(v, ctx)? {
        CssDimValue::Px(px) if px.is_finite() && px >= 0.0 => Some(px),
        CssDimValue::Percent(pct) if pct.is_finite() && pct >= 0.0 => {
            Some(parent_font_size * (pct * 0.01))
        }
        CssDimValue::Calc(e) => {
            let px = e.eval(parent_font_size);
            (px.is_finite() && px >= 0.0).then_some(px)
        }
        _ => None,
    }
}

fn parse_font_weight(v: &str, parent_w: u16) -> Option<u16> {
    if v.eq_ignore_ascii_case("lighter") {
        return Some(match parent_w {
            0..=549 => 100,
            550..=749 => 400,
            _ => 700,
        });
    }
    if v.eq_ignore_ascii_case("bolder") {
        return Some(match parent_w {
            0..=349 => 400,
            350..=549 => 700,
            _ => 900,
        });
    }
    parse_css_font_weight(v)
}

fn apply_font_shorthand(
    v: &str,
    parent_font_size: f32,
    calc_ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let toks = split_top_level_ws(v);
    let mut size_idx = None;
    for (idx, tok) in toks.iter().enumerate() {
        let size_part = tok.split('/').next().unwrap_or(tok);
        if parse_font_size(size_part, parent_font_size, calc_ctx).is_some() {
            size_idx = Some(idx);
            break;
        }
    }
    let Some(s_idx) = size_idx else {
        return false;
    };
    if s_idx + 1 >= toks.len() {
        return false;
    }
    let mut next_italic = false;
    let mut next_weight = krui_style::DEFAULT_FONT_WEIGHT;
    for prefix in &toks[..s_idx] {
        if prefix.eq_ignore_ascii_case("italic") || prefix.eq_ignore_ascii_case("oblique") {
            next_italic = true;
        } else if let Some(w) = parse_css_font_weight(prefix) {
            next_weight = w;
        } else if !prefix.eq_ignore_ascii_case("normal")
            && !prefix.eq_ignore_ascii_case("small-caps")
        {
            return false;
        }
    }
    let mut split = toks[s_idx].splitn(2, '/');
    let sz_raw = split.next().unwrap_or("");
    let Some(sz) =
        parse_font_size(sz_raw, parent_font_size, calc_ctx).filter(|s| s.is_finite() && *s >= 0.0)
    else {
        return false;
    };
    let (lh_opt, fam_start) = match split.next() {
        Some(s) if !s.is_empty() => (Some(s), s_idx + 1),
        Some(_) => (Some(toks.get(s_idx + 1).copied().unwrap_or("")), s_idx + 2),
        None if toks.get(s_idx + 1) == Some(&"/") => {
            (Some(toks.get(s_idx + 2).copied().unwrap_or("")), s_idx + 3)
        }
        None => match toks.get(s_idx + 1).and_then(|t| t.strip_prefix('/')) {
            Some(rest) => (Some(rest), s_idx + 2),
            None => (None, s_idx + 1),
        },
    };
    let next_lh = match lh_opt {
        Some(lh_raw) => match parse_line_height(lh_raw, calc_ctx) {
            Some(lh) => lh.resolve_on_element(sz),
            None => return false,
        },
        None => LineHeight::Normal,
    };
    if fam_start >= toks.len() {
        return false;
    }
    let fam_str = toks[fam_start..].join(" ");
    if fam_str.trim().is_empty() {
        return false;
    }
    let stack = FontFamilyStack::parse_css(&fam_str);
    style.text.italic = next_italic;
    style.inherited.text.italic = Some(next_italic);
    style.text.font_weight = next_weight;
    style.inherited.text.font_weight = Some(next_weight);
    style.text.font_size = sz;
    style.inherited.font_size_px = sz;
    style.inherited.text.font_size = Some(sz);
    style.text.line_height = next_lh;
    style.inherited.text.line_height = Some(next_lh);
    style.text.font_family = stack;
    style.inherited.text.font_family = Some(stack);
    true
}

fn parse_line_height(v: &str, calc_ctx: CalcEvalCtx) -> Option<LineHeight> {
    if let Some(lh) = LineHeight::parse_css_simple(v, calc_ctx.rem_px) {
        return Some(lh);
    }
    parse_length_px(v, calc_ctx).map(|px| LineHeight::Px(px.max(0.0)))
}

fn parse_text_align(v: &str, dir: TextDirection) -> Option<TextAlign> {
    let rtl = matches!(dir, TextDirection::Rtl);
    Some(match v.to_ascii_lowercase().as_str() {
        "left" | "justify" => TextAlign::Left,
        "center" | "-webkit-center" => TextAlign::Center,
        "right" => TextAlign::Right,
        "start" if rtl => TextAlign::Right,
        "start" => TextAlign::Left,
        "end" if rtl => TextAlign::Left,
        "end" => TextAlign::Right,
        _ => return None,
    })
}

fn parse_white_space(v: &str) -> Option<WhiteSpaceMode> {
    match v.to_ascii_lowercase().as_str() {
        "normal" => Some(WhiteSpaceMode::Normal),
        "nowrap" => Some(WhiteSpaceMode::NoWrap),
        "pre" => Some(WhiteSpaceMode::Pre),
        "pre-wrap" => Some(WhiteSpaceMode::PreWrap),
        "pre-line" => Some(WhiteSpaceMode::PreLine),
        "break-spaces" => Some(WhiteSpaceMode::BreakSpaces),
        _ => None,
    }
}

fn parse_word_break(v: &str, style: &mut ComputedNodeStyle) -> bool {
    let wb = match v.to_ascii_lowercase().as_str() {
        "normal" => WordBreakMode::Normal,
        "break-all" => WordBreakMode::BreakAll,
        "keep-all" => WordBreakMode::KeepAll,
        "break-word" => {
            style.text.overflow_wrap = OverflowWrapMode::BreakWord;
            style.inherited.text.overflow_wrap = Some(OverflowWrapMode::BreakWord);
            return true;
        }
        _ => return false,
    };
    style.text.word_break = wb;
    style.inherited.text.word_break = Some(wb);
    true
}

fn parse_overflow_wrap(v: &str) -> Option<OverflowWrapMode> {
    match v.to_ascii_lowercase().as_str() {
        "normal" => Some(OverflowWrapMode::Normal),
        "break-word" => Some(OverflowWrapMode::BreakWord),
        "anywhere" => Some(OverflowWrapMode::Anywhere),
        _ => None,
    }
}

fn parse_css_content_string(v: &str) -> Option<String> {
    let t = v.trim();
    let inner_opt = t
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| t.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')));
    if let Some(inner) = inner_opt {
        if !inner.contains('\\') {
            return Some(inner.to_owned());
        }
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                if let Some(esc) = chars.next() {
                    out.push(esc);
                }
            } else {
                out.push(c);
            }
        }
        return Some(out);
    }
    None
}
