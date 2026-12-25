//! `@media`, `@container`, and `@supports` expression parsing and evaluation.

use super::range_syntax::{
    find_top_level_char, looks_like_boolean_group, parse_mq_length_px, parse_range_comparisons,
    split_boolean_kw, split_first_ident, strip_leading_kw, unwrap_outer_paren,
};
use super::{CmpOp, ContainerCond, MediaDeps, MediaFeature, MediaQuery, MediaType, SizeAxis};
use crate::atoms::AtomPool;
use crate::selector_parse::parse_selector_list_str;
use crate::{DeviceConfig, PointerKind};
use krui_style::ColorScheme;

pub(super) fn parse_single_media_query(raw: &str, deps: &mut MediaDeps) -> Option<MediaQuery> {
    let mut s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let mut negated = false;
    if let Some(rest) = strip_leading_kw(s, "not") {
        negated = true;
        s = rest;
    } else if let Some(rest) = strip_leading_kw(s, "only") {
        s = rest;
    }
    let mut media_type = MediaType::All;
    if !s.starts_with('(') {
        let (kw, rest) = split_first_ident(s);
        media_type = match kw.to_ascii_lowercase().as_str() {
            "all" => MediaType::All,
            "screen" => MediaType::Screen,
            "print" => MediaType::Print,
            "" => MediaType::All,
            _ => {
                return Some(MediaQuery {
                    negated: false,
                    media_type: MediaType::All,
                    feature: Some(MediaFeature::Const(false)),
                })
            }
        };
        s = strip_leading_kw(rest, "and").unwrap_or(rest).trim();
    }
    let feature = if s.is_empty() {
        None
    } else {
        Some(parse_media_expr(s, deps))
    };
    Some(MediaQuery {
        negated,
        media_type,
        feature,
    })
}

pub(super) fn eval_media_query(q: &MediaQuery, cfg: DeviceConfig) -> bool {
    let type_ok = matches!(q.media_type, MediaType::All | MediaType::Screen);
    let feat_ok = q
        .feature
        .as_ref()
        .is_none_or(|f| eval_media_feature(f, cfg));
    let raw = type_ok && feat_ok;
    if q.negated {
        !raw
    } else {
        raw
    }
}

fn eval_media_feature(feat: &MediaFeature, cfg: DeviceConfig) -> bool {
    match feat {
        MediaFeature::Width(op, v) => op.eval(cfg.viewport_width, *v),
        MediaFeature::Height(op, v) => op.eval(cfg.viewport_height, *v),
        MediaFeature::AspectRatio(op, v) => {
            let ratio = if cfg.viewport_height > 0.0 {
                cfg.viewport_width / cfg.viewport_height
            } else {
                0.0
            };
            op.eval(ratio, *v)
        }
        MediaFeature::ColorScheme(cs) => cfg.color_scheme == *cs,
        MediaFeature::Pointer(p) => cfg.pointer == *p,
        MediaFeature::Hover(want_hover) => {
            (*want_hover) == matches!(cfg.pointer, PointerKind::FineHover)
        }
        MediaFeature::And(items) => items.iter().all(|f| eval_media_feature(f, cfg)),
        MediaFeature::Or(items) => items.iter().any(|f| eval_media_feature(f, cfg)),
        MediaFeature::Not(inner) => !eval_media_feature(inner, cfg),
        MediaFeature::Const(b) => *b,
    }
}

fn parse_media_expr(raw: &str, deps: &mut MediaDeps) -> MediaFeature {
    let s = raw.trim();
    if let Some(parts) = split_boolean_kw(s, "or") {
        return MediaFeature::Or(
            parts
                .into_iter()
                .map(|p| parse_media_expr(p, deps))
                .collect(),
        );
    }
    if let Some(parts) = split_boolean_kw(s, "and") {
        return MediaFeature::And(
            parts
                .into_iter()
                .map(|p| parse_media_expr(p, deps))
                .collect(),
        );
    }
    if let Some(rest) = strip_leading_kw(s, "not") {
        return MediaFeature::Not(Box::new(parse_media_expr(rest, deps)));
    }
    if let Some(inner) = unwrap_outer_paren(s) {
        if looks_like_boolean_group(inner) {
            return parse_media_expr(inner, deps);
        }
        return parse_single_media_feature(inner, deps);
    }
    MediaFeature::Const(false)
}

fn parse_single_media_feature(raw: &str, deps: &mut MediaDeps) -> MediaFeature {
    let s = raw.trim();
    if let Some(colon) = find_top_level_char(s, b':') {
        let name = s[..colon].trim().to_ascii_lowercase();
        let val = s[colon + 1..].trim();
        return parse_colon_media_feature(&name, val, deps);
    }
    if let Some(feat) = parse_range_media_feature(s, deps) {
        return feat;
    }
    match s.to_ascii_lowercase().as_str() {
        "hover" | "any-hover" => {
            deps.mark_pointer();
            MediaFeature::Hover(true)
        }
        "pointer" | "any-pointer" => {
            deps.mark_pointer();
            MediaFeature::Const(true)
        }
        "color" => MediaFeature::Const(true),
        _ => MediaFeature::Const(false),
    }
}

fn parse_colon_media_feature(name: &str, val: &str, deps: &mut MediaDeps) -> MediaFeature {
    let vlow = val.to_ascii_lowercase();
    match name {
        "prefers-color-scheme" => match vlow.as_str() {
            "dark" => MediaFeature::ColorScheme(ColorScheme::Dark),
            "light" => MediaFeature::ColorScheme(ColorScheme::Light),
            _ => MediaFeature::Const(false),
        },
        "pointer" | "any-pointer" => {
            deps.mark_pointer();
            match vlow.as_str() {
                "fine" => MediaFeature::Pointer(PointerKind::FineHover),
                "coarse" => MediaFeature::Pointer(PointerKind::CoarseTouch),
                _ => MediaFeature::Const(false),
            }
        }
        "hover" | "any-hover" => {
            deps.mark_pointer();
            match vlow.as_str() {
                "hover" => MediaFeature::Hover(true),
                "none" => MediaFeature::Hover(false),
                _ => MediaFeature::Const(false),
            }
        }
        "min-width" | "min-device-width" => {
            deps.mark_viewport();
            parse_mq_length_px(&vlow).map_or(MediaFeature::Const(false), |px| {
                MediaFeature::Width(CmpOp::Ge, px)
            })
        }
        "max-width" | "max-device-width" => {
            deps.mark_viewport();
            parse_mq_length_px(&vlow).map_or(MediaFeature::Const(false), |px| {
                MediaFeature::Width(CmpOp::Le, px)
            })
        }
        "width" | "device-width" => {
            deps.mark_viewport();
            parse_mq_length_px(&vlow).map_or(MediaFeature::Const(false), |px| {
                MediaFeature::Width(CmpOp::Eq, px)
            })
        }
        "min-height" | "min-device-height" => {
            deps.mark_viewport();
            parse_mq_length_px(&vlow).map_or(MediaFeature::Const(false), |px| {
                MediaFeature::Height(CmpOp::Ge, px)
            })
        }
        "max-height" | "max-device-height" => {
            deps.mark_viewport();
            parse_mq_length_px(&vlow).map_or(MediaFeature::Const(false), |px| {
                MediaFeature::Height(CmpOp::Le, px)
            })
        }
        "height" | "device-height" => {
            deps.mark_viewport();
            parse_mq_length_px(&vlow).map_or(MediaFeature::Const(false), |px| {
                MediaFeature::Height(CmpOp::Eq, px)
            })
        }
        "orientation" => {
            deps.mark_viewport();
            match vlow.as_str() {
                "landscape" => MediaFeature::AspectRatio(CmpOp::Ge, 1.0),
                "portrait" => MediaFeature::AspectRatio(CmpOp::Lt, 1.0),
                _ => MediaFeature::Const(false),
            }
        }
        _ => MediaFeature::Const(false),
    }
}

fn parse_range_media_feature(raw: &str, deps: &mut MediaDeps) -> Option<MediaFeature> {
    let ops = parse_range_comparisons(raw)?;
    let mut features = Vec::new();
    for (axis_name, op, val_str) in ops {
        let px = parse_mq_length_px(val_str)?;
        deps.mark_viewport();
        match axis_name {
            "width" => features.push(MediaFeature::Width(op, px)),
            "height" => features.push(MediaFeature::Height(op, px)),
            _ => return None,
        }
    }
    match features.len() {
        0 => None,
        1 => features.pop(),
        _ => Some(MediaFeature::And(features)),
    }
}

pub(super) fn parse_container_expr(raw: &str) -> ContainerCond {
    let s = raw.trim();
    if let Some(parts) = split_boolean_kw(s, "or") {
        return ContainerCond::Or(parts.into_iter().map(parse_container_expr).collect());
    }
    if let Some(parts) = split_boolean_kw(s, "and") {
        return ContainerCond::And(parts.into_iter().map(parse_container_expr).collect());
    }
    if let Some(rest) = strip_leading_kw(s, "not") {
        return ContainerCond::Not(Box::new(parse_container_expr(rest)));
    }
    if let Some(inner) = unwrap_outer_paren(s) {
        if looks_like_boolean_group(inner) {
            return parse_container_expr(inner);
        }
        return parse_single_container_cond(inner);
    }
    ContainerCond::Const(false)
}

fn parse_single_container_cond(raw: &str) -> ContainerCond {
    let s = raw.trim();
    if let Some(colon) = find_top_level_char(s, b':') {
        let name = s[..colon].trim().to_ascii_lowercase();
        let val = s[colon + 1..].trim();
        let Some(px) = parse_mq_length_px(val) else {
            return ContainerCond::Const(false);
        };
        return match name.as_str() {
            "min-width" | "min-inline-size" => ContainerCond::SizeCmp {
                axis: SizeAxis::Width,
                op: CmpOp::Ge,
                val_px: px,
            },
            "max-width" | "max-inline-size" => ContainerCond::SizeCmp {
                axis: SizeAxis::Width,
                op: CmpOp::Le,
                val_px: px,
            },
            "width" | "inline-size" => ContainerCond::SizeCmp {
                axis: SizeAxis::Width,
                op: CmpOp::Eq,
                val_px: px,
            },
            "min-height" | "min-block-size" => ContainerCond::SizeCmp {
                axis: SizeAxis::Height,
                op: CmpOp::Ge,
                val_px: px,
            },
            "max-height" | "max-block-size" => ContainerCond::SizeCmp {
                axis: SizeAxis::Height,
                op: CmpOp::Le,
                val_px: px,
            },
            "height" | "block-size" => ContainerCond::SizeCmp {
                axis: SizeAxis::Height,
                op: CmpOp::Eq,
                val_px: px,
            },
            _ => ContainerCond::Const(false),
        };
    }
    if let Some(ops) = parse_range_comparisons(s) {
        let mut items = Vec::new();
        for (axis_str, op, val_str) in ops {
            let Some(px) = parse_mq_length_px(val_str) else {
                return ContainerCond::Const(false);
            };
            let axis = match axis_str {
                "width" | "inline-size" => SizeAxis::Width,
                "height" | "block-size" => SizeAxis::Height,
                _ => return ContainerCond::Const(false),
            };
            items.push(ContainerCond::SizeCmp {
                axis,
                op,
                val_px: px,
            });
        }
        return match items.len() {
            0 => ContainerCond::Const(false),
            1 => items.pop().unwrap_or(ContainerCond::Const(false)),
            _ => ContainerCond::And(items),
        };
    }
    ContainerCond::Const(false)
}

pub(super) fn eval_container_cond(cond: &ContainerCond, w: Option<f32>, h: Option<f32>) -> bool {
    match cond {
        ContainerCond::SizeCmp { axis, op, val_px } => {
            let measured = match axis {
                SizeAxis::Width => w,
                SizeAxis::Height => h,
            };
            measured.is_some_and(|m| op.eval(m, *val_px))
        }
        ContainerCond::And(items) => items.iter().all(|c| eval_container_cond(c, w, h)),
        ContainerCond::Or(items) => items.iter().any(|c| eval_container_cond(c, w, h)),
        ContainerCond::Not(inner) => !eval_container_cond(inner, w, h),
        ContainerCond::Const(b) => *b,
    }
}

pub(super) fn eval_supports_expr(
    raw: &str,
    atoms: &mut AtomPool,
    prop_validator: &mut dyn FnMut(&str, &str, &mut AtomPool) -> bool,
) -> bool {
    let s = raw.trim();
    if let Some(parts) = split_boolean_kw(s, "or") {
        return parts
            .into_iter()
            .any(|p| eval_supports_expr(p, atoms, prop_validator));
    }
    if let Some(parts) = split_boolean_kw(s, "and") {
        return parts
            .into_iter()
            .all(|p| eval_supports_expr(p, atoms, prop_validator));
    }
    if let Some(rest) = strip_leading_kw(s, "not") {
        return !eval_supports_expr(rest, atoms, prop_validator);
    }
    if let Some(inner) = s
        .strip_prefix("selector(")
        .and_then(|r| r.strip_suffix(')'))
    {
        return parse_selector_list_str(inner.trim(), atoms)
            .is_ok_and(|list| list.0.iter().all(|sel| !sel.pseudo_never_matches));
    }
    if let Some(inner) = unwrap_outer_paren(s) {
        if looks_like_boolean_group(inner) {
            return eval_supports_expr(inner, atoms, prop_validator);
        }
        if let Some(colon) = find_top_level_char(inner, b':') {
            let prop = inner[..colon].trim();
            let val = inner[colon + 1..].trim();
            return !prop.is_empty() && !val.is_empty() && prop_validator(prop, val, atoms);
        }
    }
    false
}
