//! CSS `transition` duration, delay, property-bit, and clause parsing helpers.

use super::{TransitionClause, TransitionCurve, TransitionMask};
use crate::transition_layout::{layout_property_bit, LayoutTransitionMask};

/// Parses a CSS non-negative time duration token (`200ms`, `0.2s`, `0s`) into milliseconds.
pub fn parse_transition_time_ms(raw: &str) -> Option<u16> {
    let ms = parse_transition_delay_ms(raw)?;
    (ms >= 0).then_some(ms.clamp(0, u16::MAX as i32) as u16)
}

/// Parses a CSS signed time token (`-150ms`, `0.2s`, `0s`) into signed milliseconds.
pub fn parse_transition_delay_ms(raw: &str) -> Option<i32> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower == "0s" || lower == "0ms" {
        return Some(0);
    }
    let ms = if let Some(v) = lower.strip_suffix("ms") {
        v.parse::<f32>().ok()?
    } else {
        let v = lower.strip_suffix('s')?;
        v.parse::<f32>().ok()? * 1000.0
    };
    if !ms.is_finite() {
        return None;
    }
    Some(ms.round().clamp(-3_600_000.0, 3_600_000.0) as i32)
}

/// Maps a lowercase CSS property name onto a Tier-1 compositor [`TransitionMask`] bit.
pub fn paint_property_bit(prop: &str) -> Option<u16> {
    Some(match prop {
        "none" => 0,
        "all" => TransitionMask::ALL.0,
        "transform" | "translate" | "rotate" | "scale" | "transform-origin" => {
            TransitionMask::TRANSFORM
        }
        "opacity" => TransitionMask::OPACITY,
        "background" => TransitionMask::BG_COLOR | TransitionMask::RADIAL_GRADIENT,
        "background-color" => TransitionMask::BG_COLOR,
        "background-image" | "background-size" | "background-position" => {
            TransitionMask::RADIAL_GRADIENT
        }
        "backdrop-filter" | "-webkit-backdrop-filter" => TransitionMask::BACKDROP_FILTER,
        "filter" => TransitionMask::FILTER,
        "color" => TransitionMask::TEXT_COLOR,
        "border-color"
        | "border-top-color"
        | "border-right-color"
        | "border-bottom-color"
        | "border-left-color" => TransitionMask::BORDER_COLOR,
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            TransitionMask::BORDER_COLOR | TransitionMask::BORDER_WIDTH
        }
        "box-shadow" => TransitionMask::BOX_SHADOW,
        "border-radius"
        | "border-top-left-radius"
        | "border-top-right-radius"
        | "border-bottom-right-radius"
        | "border-bottom-left-radius" => TransitionMask::BORDER_RADIUS,
        "border-width"
        | "border-top-width"
        | "border-right-width"
        | "border-bottom-width"
        | "border-left-width" => TransitionMask::BORDER_WIDTH,
        "outline" | "outline-width" | "outline-color" | "outline-offset" => TransitionMask::OUTLINE,
        _ => return None,
    })
}

pub(super) fn property_bit(prop: &str) -> Option<u16> {
    paint_property_bit(prop)
}

pub(super) fn parse_single_transition_clause(clause: &str) -> Option<TransitionClause> {
    let tokens = split_ws_preserving_parens(clause);
    if tokens.is_empty() {
        return None;
    }
    let (mut p_mask, mut l_mask) = (None::<u16>, None::<u16>);
    let (mut dur, mut delay, mut saw_dur, mut saw_delay, mut saw_curve, mut curve) =
        (None, 0_i32, false, false, false, TransitionCurve::Ease);
    for tok in tokens {
        if !saw_dur {
            if let Some(ms) = parse_transition_time_ms(tok) {
                (dur, saw_dur) = (Some(ms), true);
                continue;
            }
        }
        if let Some(d_ms) = parse_transition_delay_ms(tok) {
            if saw_dur && !saw_delay {
                (delay, saw_delay) = (d_ms, true);
                continue;
            }
            return None;
        }
        if let Some(c) = TransitionCurve::parse_css(tok) {
            if saw_curve {
                return None;
            }
            (curve, saw_curve) = (c, true);
        } else if p_mask.is_none() && l_mask.is_none() {
            let low = tok.to_ascii_lowercase();
            let pb = property_bit(&low).unwrap_or(0);
            let lb = layout_property_bit(&low).unwrap_or(0);
            if pb == 0 && lb == 0 && low != "none" {
                return None;
            }
            (p_mask, l_mask) = (Some(pb), Some(lb));
        } else {
            return None;
        }
    }
    let resolved_p = p_mask.unwrap_or(TransitionMask::ALL.0);
    let resolved_l = l_mask.unwrap_or(LayoutTransitionMask::ALL.0);
    let duration_ms = dur.unwrap_or(0);
    Some(TransitionClause {
        mask: TransitionMask(resolved_p),
        layout_mask: LayoutTransitionMask(resolved_l),
        duration_ms,
        delay_ms: delay,
        curve,
    })
}

pub(crate) fn split_top_level_commas(s: &str) -> Vec<&str> {
    let (mut out, mut start, mut depth) = (Vec::new(), 0_usize, 0_usize);
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

fn split_ws_preserving_parens(s: &str) -> Vec<&str> {
    let (mut out, mut start, mut depth) = (Vec::new(), None, 0_usize);
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => {
                start.get_or_insert(i);
                depth += 1;
            }
            ')' => depth = depth.saturating_sub(1),
            _ if ch.is_whitespace() && depth == 0 => {
                if let Some(st) = start.take() {
                    out.push(&s[st..i]);
                }
            }
            _ => {
                start.get_or_insert(i);
            }
        }
    }
    if let Some(st) = start {
        out.push(&s[st..]);
    }
    out
}
