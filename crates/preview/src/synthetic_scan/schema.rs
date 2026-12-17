//! Synthetic registry schema types, isolated component rewriting, and type-hint inference.

use crate::design_context::tag_scan::{read_tag_slice, skip_comment_or_raw_block, tag_name_lower};
use krui_compiler::{BinaryOp, TemplateExpr, TemplateLit};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Inferred value category for a synthesized binding path inside [`SyntheticRegistry`](crate::synthetic_registry::SyntheticRegistry).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SyntheticFieldKind {
    Bool,
    Int,
    Float,
    ScaleFloat,
    SizeFloat,
    String,
    List,
    Command,
    InputHandler,
    PointerHandler,
    WheelHandler,
    SwipeHandler,
    PinchHandler,
    LongPressHandler,
    CanvasDraw,
    FastTransform,
    TextCall,
}

#[derive(Clone, Debug)]
pub(crate) struct SyntheticListSchema {
    pub(crate) item_var: String,
    pub(crate) scalar_key: bool,
    pub(crate) fields: BTreeMap<String, SyntheticFieldKind>,
}

#[derive(Default)]
pub(crate) struct CollectedRequirements {
    pub(crate) fields: BTreeMap<String, SyntheticFieldKind>,
    pub(crate) lists: HashMap<String, SyntheticListSchema>,
    pub(crate) actions: BTreeSet<String>,
    pub(crate) text_calls: BTreeSet<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HintStrength {
    Heuristic,
    Hard,
}

pub(super) fn build_isolated_component_source(source: &str, component_name: &str) -> String {
    let mut out = String::with_capacity(source.len() + component_name.len() + 8);
    let bytes = source.as_bytes();
    let (mut i, mut depth, mut keeping_component) = (0_usize, 0_usize, false);
    while i < bytes.len() {
        if let Some(next) = skip_comment_or_raw_block(source, i) {
            push_kept_or_blank(&source[i..next], depth == 0 || keeping_component, &mut out);
            i = next;
            continue;
        }
        if bytes[i] == b'<' {
            if let Some((tag_end, tag_slice)) = read_tag_slice(source, i) {
                advance_tag_for_isolation(tag_slice, &mut depth, &mut keeping_component, &mut out);
                i = tag_end;
                continue;
            }
        }
        let ch = source[i..].chars().next().unwrap_or(' ');
        out.push(if depth == 0 || keeping_component || ch == '\n' {
            ch
        } else {
            ' '
        });
        i += ch.len_utf8();
    }
    out.push_str(&format!("\n<{component_name} />\n"));
    out
}

fn advance_tag_for_isolation(
    tag_slice: &str,
    depth: &mut usize,
    keeping_component: &mut bool,
    out: &mut String,
) {
    let lower_name = tag_name_lower(tag_slice);
    let self_closing = tag_slice.trim_end().ends_with("/>");
    let is_closing = lower_name.starts_with('/');
    let is_top_decl = *depth == 0 && matches!(lower_name.as_str(), "component" | "style" | "link");
    push_kept_or_blank(
        tag_slice,
        is_top_decl || (*keeping_component && *depth > 0),
        out,
    );
    if !self_closing && !is_closing && !is_void_html_tag(&lower_name) {
        if *depth == 0 && lower_name == "component" {
            *keeping_component = true;
        }
        *depth += 1;
    } else if is_closing {
        *depth = depth.saturating_sub(1);
        if *depth == 0 {
            *keeping_component = false;
        }
    }
}

fn push_kept_or_blank(slice: &str, keep: bool, out: &mut String) {
    if keep {
        out.push_str(slice);
    } else {
        for ch in slice.chars() {
            out.push(if ch == '\n' { '\n' } else { ' ' });
        }
    }
}

fn is_void_html_tag(tag_lower: &str) -> bool {
    matches!(tag_lower, "link" | "img" | "input" | "br" | "hr" | "meta")
}

pub(super) fn normalize_hint(path: &str, hint: SyntheticFieldKind) -> SyntheticFieldKind {
    if hint != SyntheticFieldKind::TextCall {
        return hint;
    }
    let leaf = path.rsplit('.').next().unwrap_or(path);
    if leaf.starts_with("is_") || leaf.starts_with("has_") || leaf.starts_with("can_") {
        SyntheticFieldKind::Bool
    } else if leaf.contains("count") || leaf.contains("total") || leaf.contains("index") {
        SyntheticFieldKind::Int
    } else {
        SyntheticFieldKind::String
    }
}

pub(super) fn infer_binary_hint(
    op: BinaryOp,
    left: &TemplateExpr,
    right: &TemplateExpr,
) -> (SyntheticFieldKind, HintStrength) {
    if matches!(op, BinaryOp::And | BinaryOp::Or)
        || matches!(left, TemplateExpr::Literal(TemplateLit::Bool(_)))
        || matches!(right, TemplateExpr::Literal(TemplateLit::Bool(_)))
    {
        return (SyntheticFieldKind::Bool, HintStrength::Hard);
    }
    if matches!(left, TemplateExpr::Literal(TemplateLit::Str(_)))
        || matches!(right, TemplateExpr::Literal(TemplateLit::Str(_)))
    {
        return (SyntheticFieldKind::String, HintStrength::Hard);
    }
    if matches!(left, TemplateExpr::Literal(TemplateLit::Float(_)))
        || matches!(right, TemplateExpr::Literal(TemplateLit::Float(_)))
    {
        return (SyntheticFieldKind::Float, HintStrength::Hard);
    }
    if matches!(left, TemplateExpr::Literal(TemplateLit::Int(_)))
        || matches!(right, TemplateExpr::Literal(TemplateLit::Int(_)))
        || matches!(
            op,
            BinaryOp::Add
                | BinaryOp::Sub
                | BinaryOp::Mul
                | BinaryOp::Div
                | BinaryOp::Rem
                | BinaryOp::Lt
                | BinaryOp::Le
                | BinaryOp::Gt
                | BinaryOp::Ge
        )
    {
        return (SyntheticFieldKind::Int, HintStrength::Hard);
    }
    (SyntheticFieldKind::String, HintStrength::Heuristic)
}

pub(super) fn insert_with_priority(
    fields: &mut BTreeMap<String, SyntheticFieldKind>,
    strengths: &mut BTreeMap<String, HintStrength>,
    kind: SyntheticFieldKind,
    strength: HintStrength,
    path: String,
) {
    match (fields.get(&path).copied(), strengths.get(&path).copied()) {
        (Some(_), Some(HintStrength::Hard)) if strength == HintStrength::Heuristic => {}
        (Some(_), Some(HintStrength::Heuristic)) if strength == HintStrength::Hard => {
            fields.insert(path.clone(), kind);
            strengths.insert(path, strength);
        }
        (Some(prev), _) if prev == kind => {}
        (Some(SyntheticFieldKind::String), _) if kind != SyntheticFieldKind::String => {
            fields.insert(path.clone(), kind);
            strengths.insert(path, strength);
        }
        (None, _) => {
            fields.insert(path.clone(), kind);
            strengths.insert(path, strength);
        }
        (Some(_), _) => {}
    }
}
