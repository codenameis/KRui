//! Transition and animation shorthand longhand extractors for CSS Cascade `revert` fallbacks.

use crate::css_split::{split_top_level_commas, split_top_level_ws};

pub(super) fn first_comma_layer(val: &str) -> &str {
    split_top_level_commas(val)
        .into_iter()
        .next()
        .unwrap_or(val)
}

fn is_time_tok(tok: &str) -> bool {
    crate::calc_expr::parse_duration_ms(tok).is_some()
}

fn is_timing_fn_tok(tok: &str) -> bool {
    let lo = tok.to_ascii_lowercase();
    matches!(
        lo.as_str(),
        "ease" | "linear" | "ease-in" | "ease-out" | "ease-in-out" | "step-start" | "step-end"
    ) || lo.starts_with("cubic-bezier(")
        || lo.starts_with("steps(")
}

pub(super) fn extract_transition<'a>(val: &'a str, prop: &str) -> Option<&'a str> {
    let toks = split_top_level_ws(first_comma_layer(val));
    let mut times = toks.iter().copied().filter(|t| is_time_tok(t));
    let dur = times.next().unwrap_or("0s");
    let delay = times.next().unwrap_or("0s");
    let timing = toks
        .iter()
        .copied()
        .find(|t| is_timing_fn_tok(t))
        .unwrap_or("ease");
    let t_prop = toks
        .iter()
        .copied()
        .find(|t| !is_time_tok(t) && !is_timing_fn_tok(t))
        .unwrap_or("all");
    match prop {
        "transition-property" => Some(t_prop),
        "transition-duration" => Some(dur),
        "transition-timing-function" => Some(timing),
        "transition-delay" => Some(delay),
        _ => None,
    }
}

pub(super) fn extract_animation<'a>(val: &'a str, prop: &str) -> Option<&'a str> {
    let toks = split_top_level_ws(first_comma_layer(val));
    let mut times = toks.iter().copied().filter(|t| is_time_tok(t));
    let dur = times.next().unwrap_or("0s");
    let delay = times.next().unwrap_or("0s");
    let mut timing = "ease";
    let mut iter = "1";
    let mut dir = "normal";
    let mut fill = "none";
    let mut play = "running";
    let mut name = "none";
    for tok in toks {
        if is_time_tok(tok) {
            continue;
        }
        let lo = tok.to_ascii_lowercase();
        if is_timing_fn_tok(tok) {
            timing = tok;
        } else if lo == "infinite" || tok.parse::<f32>().is_ok() {
            iter = tok;
        } else if matches!(
            lo.as_str(),
            "normal" | "reverse" | "alternate" | "alternate-reverse"
        ) {
            dir = tok;
        } else if matches!(lo.as_str(), "none" | "forwards" | "backwards" | "both") {
            fill = tok;
        } else if matches!(lo.as_str(), "running" | "paused") {
            play = tok;
        } else {
            name = tok;
        }
    }
    match prop {
        "animation-name" => Some(name),
        "animation-duration" => Some(dur),
        "animation-timing-function" => Some(timing),
        "animation-delay" => Some(delay),
        "animation-iteration-count" => Some(iter),
        "animation-direction" => Some(dir),
        "animation-fill-mode" => Some(fill),
        "animation-play-state" => Some(play),
        _ => None,
    }
}
