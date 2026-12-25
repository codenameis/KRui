//! `transition*` and `animation*` shorthand/list token parsing helpers.

use crate::calc_expr::parse_duration_ms;
use crate::computed_style::{AnimationLonghands, ComputedNodeStyle, TransitionLonghands};
use crate::prop_layout::grid::split_top_level_ws;
use krui_style::{
    layout_property_bit, paint_property_bit, parse_transition_delay_ms, parse_transition_time_ms,
    AnimationDirection, AnimationFillMode, AnimationListRef, AnimationSpec, LayoutTransitionMask,
    TransitionClause, TransitionCurve, TransitionMask, TransitionSpec,
};

fn parse_single_tolerant_clause(clause_s: &str) -> TransitionClause {
    let mut dur = 0_u16;
    let mut delay = 0_i32;
    let mut saw_dur = false;
    let mut curve = TransitionCurve::Ease;
    let mut p_mask = None;
    let mut l_mask = None;
    for tok in split_top_level_ws(clause_s.trim()) {
        if !saw_dur {
            if let Some(ms) = parse_transition_time_ms(tok) {
                dur = ms;
                saw_dur = true;
                continue;
            }
        }
        if let Some(d_ms) = parse_transition_delay_ms(tok) {
            delay = d_ms;
            continue;
        }
        if let Some(c) = TransitionCurve::parse_css(tok) {
            curve = c;
            continue;
        }
        let low = tok.to_ascii_lowercase();
        p_mask = Some(p_mask.unwrap_or(0) | tolerant_paint_bit(&low));
        l_mask = Some(l_mask.unwrap_or(0) | layout_property_bit(&low).unwrap_or(0));
    }
    TransitionClause {
        mask: TransitionMask(p_mask.unwrap_or(TransitionMask::ALL.0)),
        layout_mask: LayoutTransitionMask(l_mask.unwrap_or(LayoutTransitionMask::ALL.0)),
        duration_ms: dur,
        delay_ms: delay,
        curve,
    }
}

pub(super) fn apply_transition_shorthand(v: &str, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.transition_lh = Some(Box::new(TransitionLonghands {
            properties: Some(vec![(TransitionMask::NONE, LayoutTransitionMask::NONE)]),
            durations_ms: None,
            delays_ms: None,
            curves: None,
        }));
        style.paint.transition = TransitionSpec::NONE;
        style.paint.transition.explicit_props = true;
        return true;
    }
    let clauses: Vec<TransitionClause> = split_top_level_commas(v)
        .into_iter()
        .map(parse_single_tolerant_clause)
        .collect();
    if clauses.is_empty() {
        return false;
    }
    style.transition_lh = Some(Box::new(TransitionLonghands {
        properties: Some(clauses.iter().map(|c| (c.mask, c.layout_mask)).collect()),
        durations_ms: Some(clauses.iter().map(|c| c.duration_ms).collect()),
        delays_ms: Some(clauses.iter().map(|c| c.delay_ms).collect()),
        curves: Some(clauses.iter().map(|c| c.curve).collect()),
    }));
    style.paint.transition = super::filter_active_transition_spec(&clauses, true);
    true
}

pub(super) fn parse_comma_list<T>(v: &str, parse_item: fn(&str) -> Option<T>) -> Option<Vec<T>> {
    let mut out = Vec::new();
    for part in split_top_level_commas(v) {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            return None;
        }
        out.push(parse_item(trimmed)?);
    }
    (!out.is_empty()).then_some(out)
}

fn parse_transition_prop_item(item: &str) -> Option<(TransitionMask, LayoutTransitionMask)> {
    let low = item.trim().to_ascii_lowercase();
    if low.is_empty() {
        return None;
    }
    if low == "none" {
        return Some((TransitionMask::NONE, LayoutTransitionMask::NONE));
    }
    Some((
        TransitionMask(tolerant_paint_bit(&low)),
        LayoutTransitionMask(layout_property_bit(&low).unwrap_or(0)),
    ))
}

pub(super) fn apply_transition_property(v: &str, style: &mut ComputedNodeStyle) -> bool {
    let Some(props) = parse_comma_list(v, parse_transition_prop_item) else {
        return false;
    };
    style.transition_lh_mut().properties = Some(props);
    true
}

pub(super) fn apply_transition_duration(v: &str, style: &mut ComputedNodeStyle) -> bool {
    let Some(durs) = parse_comma_list(v, parse_transition_time_ms) else {
        return false;
    };
    style.transition_lh_mut().durations_ms = Some(durs);
    true
}

pub(super) fn apply_transition_delay(v: &str, style: &mut ComputedNodeStyle) -> bool {
    let Some(delays) = parse_comma_list(v, parse_transition_delay_ms) else {
        return false;
    };
    style.transition_lh_mut().delays_ms = Some(delays);
    true
}

pub(super) fn apply_transition_timing(v: &str, style: &mut ComputedNodeStyle) -> bool {
    let Some(curves) = parse_comma_list(v, |s| TransitionCurve::parse_css(s.trim())) else {
        return false;
    };
    style.transition_lh_mut().curves = Some(curves);
    true
}

fn tolerant_paint_bit(low: &str) -> u16 {
    if let Some(b) = paint_property_bit(low) {
        return b;
    }
    match low {
        "fill" | "stroke" | "text-decoration-color" => TransitionMask::TEXT_COLOR,
        "filter" => TransitionMask::BACKDROP_FILTER,
        _ => 0,
    }
}

pub(super) fn apply_animation_shorthand(v: &str, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.animation_lh = Some(Box::new(AnimationLonghands {
            names: Some(Vec::new()),
            ..AnimationLonghands::default()
        }));
        style.paint.animations = AnimationListRef::Empty;
        return true;
    }
    let mut specs = Vec::new();
    for item in split_top_level_commas(v) {
        let Some(spec) = parse_single_animation(item.trim()) else {
            return false;
        };
        specs.push(spec);
    }
    style.animation_lh = Some(Box::new(AnimationLonghands {
        names: Some(specs.iter().map(|s| s.name.clone()).collect()),
        durations_ms: Some(specs.iter().map(|s| s.duration_ms).collect()),
        delays_ms: Some(specs.iter().map(|s| s.delay_ms).collect()),
        curves: Some(specs.iter().map(|s| s.timing).collect()),
        iterations: Some(specs.iter().map(|s| s.iterations).collect()),
        directions: Some(specs.iter().map(|s| s.direction).collect()),
        fill_modes: Some(specs.iter().map(|s| s.fill_mode).collect()),
        play_states: Some(specs.iter().map(|s| s.paused).collect()),
    }));
    super::finalize_animation_longhands(style);
    true
}

fn parse_single_animation(raw: &str) -> Option<AnimationSpec> {
    let mut spec = AnimationSpec {
        iterations: Some(1.0),
        ..AnimationSpec::default()
    };
    let mut saw_dur = false;
    for tok in split_top_level_ws(raw) {
        if !saw_dur {
            if let Some(ms) = parse_duration_ms(tok).filter(|m| *m >= 0) {
                spec.duration_ms = ms as u32;
                saw_dur = true;
                continue;
            }
        }
        if let Some(d_ms) = parse_duration_ms(tok) {
            spec.delay_ms = d_ms;
            continue;
        }
        if let Some(curve) = TransitionCurve::parse_css(tok) {
            spec.timing = curve;
            continue;
        }
        if let Some(dir) = parse_anim_direction(tok) {
            spec.direction = dir;
            continue;
        }
        if let Some(fill) = parse_anim_fill(tok) {
            spec.fill_mode = fill;
            continue;
        }
        if tok.eq_ignore_ascii_case("paused") {
            spec.paused = true;
            continue;
        }
        if tok.eq_ignore_ascii_case("running") {
            spec.paused = false;
            continue;
        }
        if tok.eq_ignore_ascii_case("infinite") {
            spec.iterations = None;
            continue;
        }
        if let Ok(n) = tok.parse::<f32>() {
            if n.is_finite() && n >= 0.0 {
                spec.iterations = Some(n);
                continue;
            }
        }
        if !tok.eq_ignore_ascii_case("none") {
            spec.name = tok.trim_matches(|c| c == '"' || c == '\'').to_owned();
        }
    }
    Some(spec)
}

pub(super) fn parse_anim_direction(tok: &str) -> Option<AnimationDirection> {
    match tok.to_ascii_lowercase().as_str() {
        "normal" => Some(AnimationDirection::Normal),
        "reverse" => Some(AnimationDirection::Reverse),
        "alternate" => Some(AnimationDirection::Alternate),
        "alternate-reverse" => Some(AnimationDirection::AlternateReverse),
        _ => None,
    }
}

pub(super) fn parse_anim_fill(tok: &str) -> Option<AnimationFillMode> {
    match tok.to_ascii_lowercase().as_str() {
        "none" => Some(AnimationFillMode::None),
        "forwards" => Some(AnimationFillMode::Forwards),
        "backwards" => Some(AnimationFillMode::Backwards),
        "both" => Some(AnimationFillMode::Both),
        _ => None,
    }
}

pub(super) fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut depth = 0_u32;
    let mut start = 0_usize;
    let mut out = Vec::new();
    for (i, &b) in s.as_bytes().iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out
}
