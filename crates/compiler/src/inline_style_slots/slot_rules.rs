//! Inline `style="..."` slot classification rules, cliff warnings, and paren helpers.

use crate::expr::TemplateExpr;
use crate::{CompileWarning, CompileWarningKind, HtmlTag, PaintSlot, PaintSlotBinding};

pub(super) fn push_single(
    opt: Option<(String, TemplateExpr)>,
    slot: PaintSlot,
    out: &mut Vec<PaintSlotBinding>,
) -> bool {
    let Some((sig, expr)) = opt else {
        return false;
    };
    out.push(PaintSlotBinding {
        slot,
        signal_ident: sig,
        expr,
    });
    true
}

pub(super) fn build_slot_cliff_warning(tag: HtmlTag, prop: &str, sig: &str) -> CompileWarning {
    let (msg, fix) = match prop {
        "left" => (
            format!(
                "Layout Performance Cliff on <{}>: dynamic `left` triggers relayout",
                tag.as_str()
            ),
            format!("transform: translateX({{{sig}}}px)"),
        ),
        "top" => (
            format!(
                "Layout Performance Cliff on <{}>: dynamic `top` triggers relayout",
                tag.as_str()
            ),
            format!("transform: translateY({{{sig}}}px)"),
        ),
        _ => (
            format!(
                "Layout Performance Cliff on <{}>: dynamic `{prop}` triggers relayout",
                tag.as_str()
            ),
            "Use transform/opacity compositor slots where layout geometry need not change".into(),
        ),
    };
    CompileWarning {
        kind: CompileWarningKind::LayoutPerformanceCliff,
        suppressed: false,
        node_tag: tag.as_str().to_string(),
        property: prop.to_string(),
        signal_expr: sig.to_string(),
        message: msg,
        suggested_fix: fix,
    }
}

pub(super) fn build_layout_cliff_warning(
    tag: HtmlTag,
    prop: &str,
    raw_val: &str,
) -> CompileWarning {
    CompileWarning {
        kind: CompileWarningKind::LayoutPerformanceCliff,
        suppressed: false,
        node_tag: tag.as_str().to_string(),
        property: prop.to_string(),
        signal_expr: raw_val.to_string(),
        message: format!(
            "Layout Performance Cliff on <{}>: dynamic `{prop}` triggers relayout",
            tag.as_str()
        ),
        suggested_fix:
            "Prefer compositor properties (`transform`, `opacity`) when animation geometry permits"
                .into(),
    }
}

pub(super) fn is_frame_driven_signal(raw_val: &str, signal_expr: &str) -> bool {
    let lower_raw = raw_val.to_ascii_lowercase();
    if lower_raw.contains("{frame:") || signal_ident_looks_frame_driven(signal_expr) {
        return true;
    }
    let mut rest = lower_raw.as_str();
    while let Some((open, after)) = rest.split_once('{') {
        let _ = open;
        let Some((inner, next)) = after.split_once('}') else {
            break;
        };
        if signal_ident_looks_frame_driven(inner) {
            return true;
        }
        rest = next;
    }
    false
}

fn signal_ident_looks_frame_driven(expr: &str) -> bool {
    let lower = expr.trim().to_ascii_lowercase();
    let tail = lower.rsplit('.').next().unwrap_or(&lower);
    let matches_pattern = |s: &str| {
        [
            "frame:", "frame_", "anim_", "spring_", "shake_", "nudge_", "tick_",
        ]
        .iter()
        .any(|p| s.starts_with(p))
            || ["_frame", "_anim", "_spring"]
                .iter()
                .any(|suf| s.ends_with(suf))
    };
    matches_pattern(&lower) || matches_pattern(tail)
}

pub(super) fn is_layout_cliff_prop(prop: &str) -> bool {
    const PROPS: &str = "width height min-width max-width min-height max-height \
        top left right bottom margin margin-top margin-right margin-bottom margin-left \
        padding padding-top padding-right padding-bottom padding-left gap row-gap column-gap font-size";
    PROPS.split_ascii_whitespace().any(|p| p == prop)
}

pub(super) fn find_matching_paren(s: &str, open_idx: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut depth = 1usize;
    let mut i = open_idx + 1;
    while i < b.len() {
        match b[i] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}
