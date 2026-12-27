//! CSS `transition*` and `animation*` property parsers.

mod parse;

use self::parse::{
    apply_animation_shorthand, apply_transition_delay, apply_transition_duration,
    apply_transition_property, apply_transition_shorthand, apply_transition_timing,
    parse_anim_direction, parse_anim_fill, parse_comma_list,
};
use crate::calc_expr::parse_duration_ms;
use crate::computed_style::ComputedNodeStyle;
use crate::css_split::split_top_level_commas;
use krui_style::{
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
    let Some(lh) = style.transition_lh.as_deref() else {
        return;
    };
    if !lh.is_any_set() {
        return;
    }
    let default_props = [(TransitionMask::ALL, LayoutTransitionMask::ALL)];
    let props = lh
        .properties
        .as_deref()
        .filter(|p| !p.is_empty())
        .unwrap_or(&default_props);
    let explicit_props = lh.properties.is_some();
    if props.len() == 1 && props[0].0 .0 == 0 && props[0].1 .0 == 0 {
        style.paint.transition = TransitionSpec::NONE;
        style.paint.transition.explicit_props = explicit_props;
        return;
    }
    let durs = lh
        .durations_ms
        .as_deref()
        .filter(|d| !d.is_empty())
        .unwrap_or(&[0]);
    let delays = lh
        .delays_ms
        .as_deref()
        .filter(|d| !d.is_empty())
        .unwrap_or(&[0]);
    let curves = lh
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
    let Some(lh) = style.animation_lh.as_deref() else {
        return;
    };
    let Some(ref names) = lh.names else {
        return;
    };
    if names.is_empty() {
        style.paint.animations = AnimationListRef::Empty;
        return;
    }
    let durs = lh
        .durations_ms
        .as_deref()
        .filter(|v| !v.is_empty())
        .unwrap_or(&[0]);
    let delays = lh
        .delays_ms
        .as_deref()
        .filter(|v| !v.is_empty())
        .unwrap_or(&[0]);
    let curves = lh
        .curves
        .as_deref()
        .filter(|v| !v.is_empty())
        .unwrap_or(&[TransitionCurve::Ease]);
    let iters = lh
        .iterations
        .as_deref()
        .filter(|v| !v.is_empty())
        .unwrap_or(&[Some(1.0)]);
    let dirs = lh
        .directions
        .as_deref()
        .filter(|v| !v.is_empty())
        .unwrap_or(&[AnimationDirection::Normal]);
    let fills = lh
        .fill_modes
        .as_deref()
        .filter(|v| !v.is_empty())
        .unwrap_or(&[AnimationFillMode::None]);
    let paused = lh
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
            if parts.is_empty() {
                return false;
            }
            let mut names = Vec::with_capacity(parts.len());
            for raw in &parts {
                let mut parser = cssparser::Parser::new(raw.trim());
                let parsed = match parser.next() {
                    Ok(cssparser::Token::Ident(s)) => {
                        if s.eq_ignore_ascii_case("none") {
                            String::new()
                        } else {
                            s.as_ref().to_owned()
                        }
                    }
                    Ok(cssparser::Token::QuotedString(s)) => s.as_ref().to_owned(),
                    _ => return false,
                };
                if !parser.is_exhausted() {
                    return false;
                }
                names.push(parsed);
            }
            if names.len() == 1 && names[0].is_empty() {
                style.animation_lh_mut().names = Some(Vec::new());
            } else {
                style.animation_lh_mut().names = Some(names);
            }
            true
        }
        "animation-duration" => {
            let Some(durs) = parse_comma_list(v, parse_nonneg_duration_ms) else {
                return false;
            };
            style.animation_lh_mut().durations_ms = Some(durs);
            true
        }
        "animation-delay" => {
            let Some(delays) = parse_comma_list(v, parse_duration_ms) else {
                return false;
            };
            style.animation_lh_mut().delays_ms = Some(delays);
            true
        }
        "animation-timing-function" => {
            let Some(curves) = parse_comma_list(v, TransitionCurve::parse_css) else {
                return false;
            };
            style.animation_lh_mut().curves = Some(curves);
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
            style.animation_lh_mut().iterations = Some(iters);
            true
        }
        "animation-direction" => {
            let Some(dirs) = parse_comma_list(v, parse_anim_direction) else {
                return false;
            };
            style.animation_lh_mut().directions = Some(dirs);
            true
        }
        "animation-fill-mode" => {
            let Some(fills) = parse_comma_list(v, parse_anim_fill) else {
                return false;
            };
            style.animation_lh_mut().fill_modes = Some(fills);
            true
        }
        "animation-play-state" => {
            let Some(paused) = parse_comma_list(v, parse_anim_paused) else {
                return false;
            };
            style.animation_lh_mut().play_states = Some(paused);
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
