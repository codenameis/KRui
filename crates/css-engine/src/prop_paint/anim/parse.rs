//! `transition*` and `animation*` shorthand/list token parsing helpers.

use crate::calc_expr::parse_duration_ms;
use crate::computed_style::{AnimationLonghands, ComputedNodeStyle, TransitionLonghands};
use crate::css_split::split_top_level_commas;
use crate::css_split::split_top_level_ws;
use krui_style::{
    layout_property_bit, paint_property_bit, parse_transition_delay_ms, parse_transition_time_ms,
    AnimationDirection, AnimationFillMode, AnimationListRef, AnimationSpec, LayoutTransitionMask,
    TransitionClause, TransitionCurve, TransitionMask, TransitionSpec,
};

fn is_valid_css_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let first_ok = first.is_ascii_alphabetic() || first == '_' || first == '-' || !first.is_ascii();
    first_ok && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || !c.is_ascii())
}

fn is_valid_anim_name_tok(s: &str) -> bool {
    if let Some(inner) = s
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .or_else(|| s.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')))
    {
        return !inner.is_empty();
    }
    is_valid_css_ident(s)
}

fn parse_single_tolerant_clause(clause_s: &str) -> Option<TransitionClause> {
    let toks = split_top_level_ws(clause_s.trim());
    if toks.is_empty() {
        return None;
    }
    let (mut dur, mut delay, mut saw_dur, mut saw_delay) = (0_u16, 0_i32, false, false);
    let (mut curve, mut saw_curve, mut saw_prop) = (TransitionCurve::Ease, false, false);
    let (mut p_mask, mut l_mask) = (None, None);
    for tok in toks {
        if !saw_dur {
            if let Some(ms) = parse_transition_time_ms(tok) {
                dur = ms;
                saw_dur = true;
                continue;
            }
        }
        if let Some(d_ms) = parse_transition_delay_ms(tok) {
            if !saw_dur || saw_delay {
                return None;
            }
            delay = d_ms;
            saw_delay = true;
            continue;
        }
        if let Some(c) = TransitionCurve::parse_css(tok) {
            if saw_curve {
                return None;
            }
            curve = c;
            saw_curve = true;
            continue;
        }
        if saw_prop || !is_valid_css_ident(tok) {
            return None;
        }
        saw_prop = true;
        let low = tok.to_ascii_lowercase();
        if low == "none" {
            p_mask = Some(0);
            l_mask = Some(0);
        } else {
            p_mask = Some(tolerant_paint_bit(&low));
            l_mask = Some(layout_property_bit(&low).unwrap_or(0));
        }
    }
    Some(TransitionClause {
        mask: TransitionMask(p_mask.unwrap_or(TransitionMask::ALL.0)),
        layout_mask: LayoutTransitionMask(l_mask.unwrap_or(LayoutTransitionMask::ALL.0)),
        duration_ms: dur,
        delay_ms: delay,
        curve,
    })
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
    let Some(clauses) = split_top_level_commas(v)
        .into_iter()
        .map(parse_single_tolerant_clause)
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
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
    let mut parser = cssparser::Parser::new(item.trim());
    let ident = parser.expect_ident().ok()?.to_ascii_lowercase();
    if !parser.is_exhausted() {
        return None;
    }
    if ident == "none" {
        return Some((TransitionMask::NONE, LayoutTransitionMask::NONE));
    }
    Some((
        TransitionMask(tolerant_paint_bit(&ident)),
        LayoutTransitionMask(layout_property_bit(&ident).unwrap_or(0)),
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
    paint_property_bit(low).unwrap_or(0)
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
    if specs.is_empty() {
        return false;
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

struct AnimSeen {
    mask: u8,
    none_in_fill: bool,
}

impl AnimSeen {
    const DUR: u8 = 1 << 0;
    const DELAY: u8 = 1 << 1;
    const CURVE: u8 = 1 << 2;
    const DIR: u8 = 1 << 3;
    const FILL: u8 = 1 << 4;
    const PLAY: u8 = 1 << 5;
    const ITER: u8 = 1 << 6;
    const NAME: u8 = 1 << 7;

    fn claim(&mut self, bit: u8) -> bool {
        if (self.mask & bit) != 0 {
            return false;
        }
        self.mask |= bit;
        true
    }
}

fn parse_single_animation(raw: &str) -> Option<AnimationSpec> {
    let toks = split_top_level_ws(raw);
    if toks.is_empty() {
        return None;
    }
    let mut spec = AnimationSpec {
        iterations: Some(1.0),
        ..AnimationSpec::default()
    };
    let mut seen = AnimSeen {
        mask: 0,
        none_in_fill: false,
    };
    for tok in toks {
        if (seen.mask & AnimSeen::DUR) == 0 {
            if let Some(ms) = parse_duration_ms(tok).filter(|m| *m >= 0) {
                spec.duration_ms = ms as u32;
                seen.mask |= AnimSeen::DUR;
                continue;
            }
        }
        if let Some(d_ms) = parse_duration_ms(tok) {
            if (seen.mask & AnimSeen::DUR) == 0 || !seen.claim(AnimSeen::DELAY) {
                return None;
            }
            spec.delay_ms = d_ms;
            continue;
        }
        if !apply_anim_meta_token(tok, &mut spec, &mut seen) {
            return None;
        }
    }
    Some(spec)
}

fn apply_anim_meta_token(tok: &str, spec: &mut AnimationSpec, seen: &mut AnimSeen) -> bool {
    if let Some(curve) = TransitionCurve::parse_css(tok) {
        spec.timing = curve;
        return seen.claim(AnimSeen::CURVE);
    }
    if let Some(dir) = parse_anim_direction(tok) {
        spec.direction = dir;
        return seen.claim(AnimSeen::DIR);
    }
    if let Some(fill) = parse_anim_fill(tok) {
        if (seen.mask & AnimSeen::FILL) == 0 {
            spec.fill_mode = fill;
            seen.none_in_fill = tok.eq_ignore_ascii_case("none");
            return seen.claim(AnimSeen::FILL);
        }
        if !tok.eq_ignore_ascii_case("none") {
            if seen.none_in_fill && (seen.mask & AnimSeen::NAME) == 0 {
                seen.none_in_fill = false;
                seen.mask |= AnimSeen::NAME;
                spec.fill_mode = fill;
                return true;
            }
            return false;
        }
    }
    if tok.eq_ignore_ascii_case("paused") || tok.eq_ignore_ascii_case("running") {
        spec.paused = tok.eq_ignore_ascii_case("paused");
        return seen.claim(AnimSeen::PLAY);
    }
    if tok.eq_ignore_ascii_case("infinite") {
        spec.iterations = None;
        return seen.claim(AnimSeen::ITER);
    }
    if let Ok(n) = tok.parse::<f32>() {
        spec.iterations = Some(n);
        return n.is_finite() && n >= 0.0 && seen.claim(AnimSeen::ITER);
    }
    if !is_valid_anim_name_tok(tok) || !seen.claim(AnimSeen::NAME) {
        return false;
    }
    if !tok.eq_ignore_ascii_case("none") {
        spec.name = tok.trim_matches(|c| c == '"' || c == '\'').to_owned();
    }
    true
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
