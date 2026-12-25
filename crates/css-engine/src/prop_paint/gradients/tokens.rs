//! Gradient color-stop interpolation resampling and top-level token splitters.

use crate::color_parse::{mix_colors, HueMethod, MixSpace, MixWeights};
use krui_style::GradientStop;

pub(super) fn resample_interpolated_stops(
    stops: Vec<GradientStop>,
    interp: Option<(MixSpace, HueMethod)>,
) -> Vec<GradientStop> {
    let Some((space, hue)) = interp else {
        return stops;
    };
    if space == MixSpace::Srgb || stops.len() < 2 {
        return stops;
    }
    const STEPS_PER_SPAN: usize = 16;
    let mut out = Vec::with_capacity((stops.len() - 1) * STEPS_PER_SPAN + 1);
    for (pair_idx, win) in stops.windows(2).enumerate() {
        let a = win[0];
        let b = win[1];
        let start_k = usize::from(pair_idx > 0);
        for k in start_k..=STEPS_PER_SPAN {
            let t = k as f32 / STEPS_PER_SPAN as f32;
            let color = mix_colors(
                space,
                hue,
                a.color,
                b.color,
                MixWeights {
                    w1: 1.0 - t,
                    w2: t,
                    alpha_mult: 1.0,
                },
            );
            let position = a.position + (b.position - a.position) * t;
            out.push(GradientStop {
                color,
                position,
                is_px: a.is_px && b.is_px,
            });
        }
    }
    out
}

pub(super) fn split_color_interpolation(s: &str) -> (&str, Option<(MixSpace, HueMethod)>) {
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        if i + 3 <= bytes.len()
            && (i == 0 || bytes[i - 1].is_ascii_whitespace())
            && bytes[i..i + 2].eq_ignore_ascii_case(b"in")
            && bytes[i + 2].is_ascii_whitespace()
        {
            let geom = s[..i].trim_end();
            let rest = s[i + 3..].trim();
            let toks: Vec<String> = rest
                .split_whitespace()
                .map(str::to_ascii_lowercase)
                .collect();
            let space = match toks.first().map(String::as_str) {
                Some("oklab") => MixSpace::Oklab,
                Some("oklch") => MixSpace::Oklch,
                Some("lab") => MixSpace::Lab,
                Some("lch") => MixSpace::Lch,
                Some("srgb-linear") => MixSpace::SrgbLinear,
                Some("srgb") => MixSpace::Srgb,
                _ => return (geom, None),
            };
            let hue = match toks.get(1).map(String::as_str) {
                Some("longer") => HueMethod::Longer,
                Some("increasing") => HueMethod::Increasing,
                Some("decreasing") => HueMethod::Decreasing,
                _ => HueMethod::Shorter,
            };
            return (geom, Some((space, hue)));
        }
    }
    (s, None)
}

pub(super) fn split_at_keyword(s: &str) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        if i + 3 <= bytes.len()
            && (i == 0 || bytes[i - 1].is_ascii_whitespace())
            && bytes[i..i + 2].eq_ignore_ascii_case(b"at")
            && bytes[i + 2].is_ascii_whitespace()
        {
            return Some((s[..i].trim(), s[i + 3..].trim()));
        }
    }
    None
}

pub(super) fn split_outer_function(s: &str) -> Option<(&str, &str)> {
    let open = s.find('(')?;
    if !s.ends_with(')') {
        return None;
    }
    let mut depth = 0_u32;
    for (i, &b) in s.as_bytes().iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return (i + 1 == s.len())
                        .then(|| (s[..open].trim(), &s[open + 1..s.len() - 1]));
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) fn strip_outer_fn_ci<'a>(s: &'a str, fn_name: &str) -> Option<&'a str> {
    let (name, inner) = split_outer_function(s)?;
    name.eq_ignore_ascii_case(fn_name).then_some(inner)
}

pub(in crate::prop_paint) fn split_top_level_commas(s: &str) -> Vec<&str> {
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
