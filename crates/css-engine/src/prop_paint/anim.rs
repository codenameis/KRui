//! CSS `transition*` and `animation*` property parsers.

use crate::calc_expr::parse_duration_ms;
use crate::computed_style::{AnimationLonghands, ComputedNodeStyle, TransitionLonghands};
use crate::prop_layout::grid::split_top_level_ws;
use krui_style::{
    layout_property_bit, paint_property_bit, parse_transition_delay_ms, parse_transition_time_ms,
    AnimationDirection, AnimationFillMode, AnimationListRef, AnimationSpec, LayoutTransitionMask,
    TransitionClause, TransitionCurve, TransitionMask, TransitionSpec,
};

pub(crate) fn apply_transition_or_anim_prop(
    name: &str,
    value: &str,
    style: &mut ComputedNodeStyle,
) -> bool {
    let v = value.trim();
    match name {
        "transition" => apply_transition_shorthand(v, style),
        "transition-property" => apply_transition_property(v, style),
        "transition-duration" => apply_transition_duration(v, style),
        "transition-delay" => apply_transition_delay(v, style),
        "transition-timing-function" => apply_transition_timing(v, style),
        "animation" => apply_animation_shorthand(v, style),
        _ => apply_anim_timing_prop(name, v, style) || apply_anim_playback_prop(name, v, style),
    }
}

fn filter_active_transition_spec(
    clauses: &[TransitionClause],
    explicit_props: bool,
) -> TransitionSpec {
    let active: Vec<TransitionClause> = clauses
        .iter()
        .copied()
        .filter(|cl| {
            (cl.mask.0 != 0 || cl.layout_mask.0 != 0) && (cl.duration_ms > 0 || cl.delay_ms > 0)
        })
        .collect();
    let mut spec = if active.is_empty() {
        TransitionSpec::NONE
    } else {
        TransitionSpec::from_clauses(&active)
    };
    spec.explicit_props = explicit_props;
    spec
}

/// Combines independent `transition-*` longhand lists with W3C modulo cycling after cascade.
pub(crate) fn finalize_transition_longhands(style: &mut ComputedNodeStyle) {
    if !style.transition_lh.is_any_set() {
        return;
    }
    let default_props = [(TransitionMask::ALL, LayoutTransitionMask::ALL)];
    let props = style
        .transition_lh
        .properties
        .as_deref()
        .filter(|p| !p.is_empty())
        .unwrap_or(&default_props);
    let explicit_props = style.transition_lh.properties.is_some();
    if props.len() == 1 && props[0].0 .0 == 0 && props[0].1 .0 == 0 {
        style.paint.transition = TransitionSpec::NONE;
        style.paint.transition.explicit_props = explicit_props;
        return;
    }
    let durs = style
        .transition_lh
        .durations_ms
        .as_deref()
        .filter(|d| !d.is_empty())
        .unwrap_or(&[0]);
    let delays = style
        .transition_lh
        .delays_ms
        .as_deref()
        .filter(|d| !d.is_empty())
        .unwrap_or(&[0]);
    let curves = style
        .transition_lh
        .curves
        .as_deref()
        .filter(|c| !c.is_empty())
        .unwrap_or(&[TransitionCurve::Ease]);
    let clauses: Vec<TransitionClause> = props
        .iter()
        .enumerate()
        .map(|(i, &(mask, layout_mask))| TransitionClause {
            mask,
            layout_mask,
            duration_ms: durs[i % durs.len()],
            delay_ms: delays[i % delays.len()],
            curve: curves[i % curves.len()],
        })
        .collect();
    style.paint.transition = filter_active_transition_spec(&clauses, explicit_props);
}

/// Combines independent `animation-*` longhand lists with W3C modulo cycling after cascade.
pub(crate) fn finalize_animation_longhands(style: &mut ComputedNodeStyle) {
    let Some(ref names) = style.animation_lh.names else {
        return;
    };
    if names.is_empty() {
        style.paint.animations = AnimationListRef::Empty;
        return;
    }
    let durs = style
        .animation_lh
        .durations_ms
        .as_deref()
        .filter(|v| !v.is_empty())
        .unwrap_or(&[0]);
    let delays = style
        .animation_lh
        .delays_ms
        .as_deref()
        .filter(|v| !v.is_empty())
        .unwrap_or(&[0]);
    let curves = style
        .animation_lh
        .curves
        .as_deref()
        .filter(|v| !v.is_empty())
        .unwrap_or(&[TransitionCurve::Ease]);
    let iters = style
        .animation_lh
        .iterations
        .as_deref()
        .filter(|v| !v.is_empty())
        .unwrap_or(&[Some(1.0)]);
    let dirs = style
        .animation_lh
        .directions
        .as_deref()
        .filter(|v| !v.is_empty())
        .unwrap_or(&[AnimationDirection::Normal]);
    let fills = style
        .animation_lh
        .fill_modes
        .as_deref()
        .filter(|v| !v.is_empty())
        .unwrap_or(&[AnimationFillMode::None]);
    let paused = style
        .animation_lh
        .play_states
        .as_deref()
        .filter(|v| !v.is_empty())
        .unwrap_or(&[false]);

    let mut specs = Vec::with_capacity(names.len());
    for (i, name) in names.iter().enumerate() {
        let duration_ms = durs[i % durs.len()];
        if name.is_empty() || duration_ms == 0 {
            continue;
        }
        specs.push(AnimationSpec {
            name: name.clone(),
            duration_ms,
            delay_ms: delays[i % delays.len()],
            timing: curves[i % curves.len()],
            iterations: iters[i % iters.len()],
            direction: dirs[i % dirs.len()],
            fill_mode: fills[i % fills.len()],
            paused: paused[i % paused.len()],
        });
    }
    style.paint.animations = AnimationListRef::from_vec(specs);
}

fn apply_anim_timing_prop(name: &str, v: &str, style: &mut ComputedNodeStyle) -> bool {
    match name {
        "animation-name" => {
            let parts = split_top_level_commas(v);
            if parts.len() == 1 && parts[0].eq_ignore_ascii_case("none") {
                style.animation_lh.names = Some(Vec::new());
                return true;
            }
            let names = parts
                .into_iter()
                .map(|raw| {
                    let cleaned = raw.trim().trim_matches(|c| c == '"' || c == '\'');
                    if cleaned.eq_ignore_ascii_case("none") {
                        String::new()
                    } else {
                        cleaned.to_owned()
                    }
                })
                .collect();
            style.animation_lh.names = Some(names);
            true
        }
        "animation-duration" => {
            let Some(durs) = parse_comma_list(v, parse_nonneg_duration_ms) else {
                return false;
            };
            style.animation_lh.durations_ms = Some(durs);
            true
        }
        "animation-delay" => {
            let Some(delays) = parse_comma_list(v, parse_duration_ms) else {
                return false;
            };
            style.animation_lh.delays_ms = Some(delays);
            true
        }
        "animation-timing-function" => {
            let Some(curves) = parse_comma_list(v, TransitionCurve::parse_css) else {
                return false;
            };
            style.animation_lh.curves = Some(curves);
            true
        }
        _ => false,
    }
}

fn apply_anim_playback_prop(name: &str, v: &str, style: &mut ComputedNodeStyle) -> bool {
    match name {
        "animation-iteration-count" => {
            let Some(iters) = parse_comma_list(v, parse_anim_iteration) else {
                return false;
            };
            style.animation_lh.iterations = Some(iters);
            true
        }
        "animation-direction" => {
            let Some(dirs) = parse_comma_list(v, parse_anim_direction) else {
                return false;
            };
            style.animation_lh.directions = Some(dirs);
            true
        }
        "animation-fill-mode" => {
            let Some(fills) = parse_comma_list(v, parse_anim_fill) else {
                return false;
            };
            style.animation_lh.fill_modes = Some(fills);
            true
        }
        "animation-play-state" => {
            let Some(paused) = parse_comma_list(v, parse_anim_paused) else {
                return false;
            };
            style.animation_lh.play_states = Some(paused);
            true
        }
        _ => false,
    }
}

fn parse_nonneg_duration_ms(tok: &str) -> Option<u32> {
    parse_duration_ms(tok).filter(|m| *m >= 0).map(|m| m as u32)
}

fn parse_anim_iteration(tok: &str) -> Option<Option<f32>> {
    if tok.eq_ignore_ascii_case("infinite") {
        Some(None)
    } else {
        tok.parse::<f32>()
            .ok()
            .filter(|n| n.is_finite() && *n >= 0.0)
            .map(Some)
    }
}

fn parse_anim_paused(tok: &str) -> Option<bool> {
    if tok.eq_ignore_ascii_case("paused") {
        Some(true)
    } else if tok.eq_ignore_ascii_case("running") {
        Some(false)
    } else {
        None
    }
}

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

fn apply_transition_shorthand(v: &str, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.transition_lh = TransitionLonghands {
            properties: Some(vec![(TransitionMask::NONE, LayoutTransitionMask::NONE)]),
            durations_ms: None,
            delays_ms: None,
            curves: None,
        };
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
    style.transition_lh = TransitionLonghands {
        properties: Some(clauses.iter().map(|c| (c.mask, c.layout_mask)).collect()),
        durations_ms: Some(clauses.iter().map(|c| c.duration_ms).collect()),
        delays_ms: Some(clauses.iter().map(|c| c.delay_ms).collect()),
        curves: Some(clauses.iter().map(|c| c.curve).collect()),
    };
    style.paint.transition = filter_active_transition_spec(&clauses, true);
    true
}

fn parse_comma_list<T>(v: &str, parse_item: fn(&str) -> Option<T>) -> Option<Vec<T>> {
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

fn apply_transition_property(v: &str, style: &mut ComputedNodeStyle) -> bool {
    let Some(props) = parse_comma_list(v, parse_transition_prop_item) else {
        return false;
    };
    style.transition_lh.properties = Some(props);
    true
}

fn apply_transition_duration(v: &str, style: &mut ComputedNodeStyle) -> bool {
    let Some(durs) = parse_comma_list(v, parse_transition_time_ms) else {
        return false;
    };
    style.transition_lh.durations_ms = Some(durs);
    true
}

fn apply_transition_delay(v: &str, style: &mut ComputedNodeStyle) -> bool {
    let Some(delays) = parse_comma_list(v, parse_transition_delay_ms) else {
        return false;
    };
    style.transition_lh.delays_ms = Some(delays);
    true
}

fn apply_transition_timing(v: &str, style: &mut ComputedNodeStyle) -> bool {
    let Some(curves) = parse_comma_list(v, |s| TransitionCurve::parse_css(s.trim())) else {
        return false;
    };
    style.transition_lh.curves = Some(curves);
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

fn apply_animation_shorthand(v: &str, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.animation_lh = AnimationLonghands {
            names: Some(Vec::new()),
            ..AnimationLonghands::default()
        };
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
    style.animation_lh = AnimationLonghands {
        names: Some(specs.iter().map(|s| s.name.clone()).collect()),
        durations_ms: Some(specs.iter().map(|s| s.duration_ms).collect()),
        delays_ms: Some(specs.iter().map(|s| s.delay_ms).collect()),
        curves: Some(specs.iter().map(|s| s.timing).collect()),
        iterations: Some(specs.iter().map(|s| s.iterations).collect()),
        directions: Some(specs.iter().map(|s| s.direction).collect()),
        fill_modes: Some(specs.iter().map(|s| s.fill_mode).collect()),
        play_states: Some(specs.iter().map(|s| s.paused).collect()),
    };
    finalize_animation_longhands(style);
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

fn parse_anim_direction(tok: &str) -> Option<AnimationDirection> {
    match tok.to_ascii_lowercase().as_str() {
        "normal" => Some(AnimationDirection::Normal),
        "reverse" => Some(AnimationDirection::Reverse),
        "alternate" => Some(AnimationDirection::Alternate),
        "alternate-reverse" => Some(AnimationDirection::AlternateReverse),
        _ => None,
    }
}

fn parse_anim_fill(tok: &str) -> Option<AnimationFillMode> {
    match tok.to_ascii_lowercase().as_str() {
        "none" => Some(AnimationFillMode::None),
        "forwards" => Some(AnimationFillMode::Forwards),
        "backwards" => Some(AnimationFillMode::Backwards),
        "both" => Some(AnimationFillMode::Both),
        _ => None,
    }
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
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
