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

const MAX_QUERY_NESTING_DEPTH: usize = 64;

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
                });
            }
        };
        s = strip_leading_kw(rest, "and").unwrap_or(rest).trim();
    }
    let feature = if s.is_empty() {
        None
    } else {
        Some(parse_media_expr(s, deps, 0))
    };
    Some(MediaQuery {
        negated,
        media_type,
        feature,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TriBool {
    True,
    False,
    Unknown,
}

impl TriBool {
    #[inline]
    const fn from_bool(b: bool) -> Self {
        if b { Self::True } else { Self::False }
    }

    #[inline]
    const fn is_true(self) -> bool {
        matches!(self, Self::True)
    }

    #[inline]
    const fn not(self) -> Self {
        match self {
            Self::True => Self::False,
            Self::False => Self::True,
            Self::Unknown => Self::Unknown,
        }
    }

    #[inline]
    const fn and(self, rhs: Self) -> Self {
        match (self, rhs) {
            (Self::False, _) | (_, Self::False) => Self::False,
            (Self::True, Self::True) => Self::True,
            _ => Self::Unknown,
        }
    }

    #[inline]
    const fn or(self, rhs: Self) -> Self {
        match (self, rhs) {
            (Self::True, _) | (_, Self::True) => Self::True,
            (Self::False, Self::False) => Self::False,
            _ => Self::Unknown,
        }
    }
}

pub(super) fn eval_media_query(q: &MediaQuery, cfg: DeviceConfig) -> bool {
    let type_ok = TriBool::from_bool(matches!(q.media_type, MediaType::All | MediaType::Screen));
    let feat_ok = q
        .feature
        .as_ref()
        .map_or(TriBool::True, |f| eval_media_feature(f, cfg));
    let raw = type_ok.and(feat_ok);
    if q.negated {
        raw.not().is_true()
    } else {
        raw.is_true()
    }
}

fn eval_media_feature(feat: &MediaFeature, cfg: DeviceConfig) -> TriBool {
    match feat {
        MediaFeature::Width(op, v) => TriBool::from_bool(op.eval(cfg.viewport_width, *v)),
        MediaFeature::Height(op, v) => TriBool::from_bool(op.eval(cfg.viewport_height, *v)),
        MediaFeature::AspectRatio(op, v) => {
            let ratio = if cfg.viewport_height > 0.0 {
                cfg.viewport_width / cfg.viewport_height
            } else {
                0.0
            };
            TriBool::from_bool(op.eval(ratio, *v))
        }
        MediaFeature::ColorScheme(cs) => TriBool::from_bool(cfg.color_scheme == *cs),
        MediaFeature::Pointer(p) => TriBool::from_bool(cfg.pointer == *p),
        MediaFeature::Hover(want_hover) => {
            TriBool::from_bool((*want_hover) == matches!(cfg.pointer, PointerKind::FineHover))
        }
        MediaFeature::And(items) => items
            .iter()
            .fold(TriBool::True, |acc, f| acc.and(eval_media_feature(f, cfg))),
        MediaFeature::Or(items) => items
            .iter()
            .fold(TriBool::False, |acc, f| acc.or(eval_media_feature(f, cfg))),
        MediaFeature::Not(inner) => eval_media_feature(inner, cfg).not(),
        MediaFeature::Const(b) => TriBool::from_bool(*b),
        MediaFeature::Unknown => TriBool::Unknown,
    }
}

fn parse_media_expr(raw: &str, deps: &mut MediaDeps, depth: usize) -> MediaFeature {
    if depth >= MAX_QUERY_NESTING_DEPTH {
        return MediaFeature::Unknown;
    }
    let s = raw.trim();
    if let Some(parts) = split_boolean_kw(s, "or") {
        return MediaFeature::Or(
            parts
                .into_iter()
                .map(|p| parse_media_expr(p, deps, depth + 1))
                .collect(),
        );
    }
    if let Some(parts) = split_boolean_kw(s, "and") {
        return MediaFeature::And(
            parts
                .into_iter()
                .map(|p| parse_media_expr(p, deps, depth + 1))
                .collect(),
        );
    }
    if let Some(rest) = strip_leading_kw(s, "not") {
        return MediaFeature::Not(Box::new(parse_media_expr(rest, deps, depth + 1)));
    }
    if let Some(inner) = unwrap_outer_paren(s) {
        if looks_like_boolean_group(inner) {
            return parse_media_expr(inner, deps, depth + 1);
        }
        return parse_single_media_feature(inner, deps);
    }
    MediaFeature::Unknown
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
        _ => MediaFeature::Unknown,
    }
}

fn parse_colon_media_feature(name: &str, val: &str, deps: &mut MediaDeps) -> MediaFeature {
    let vlow = val.to_ascii_lowercase();
    match name {
        "prefers-color-scheme" => match vlow.as_str() {
            "dark" => MediaFeature::ColorScheme(ColorScheme::Dark),
            "light" => MediaFeature::ColorScheme(ColorScheme::Light),
            _ => MediaFeature::Unknown,
        },
        "pointer" | "any-pointer" => {
            deps.mark_pointer();
            match vlow.as_str() {
                "fine" => MediaFeature::Pointer(PointerKind::FineHover),
                "coarse" => MediaFeature::Pointer(PointerKind::CoarseTouch),
                _ => MediaFeature::Unknown,
            }
        }
        "hover" | "any-hover" => {
            deps.mark_pointer();
            match vlow.as_str() {
                "hover" => MediaFeature::Hover(true),
                "none" => MediaFeature::Hover(false),
                _ => MediaFeature::Unknown,
            }
        }
        "min-width" | "min-device-width" => {
            deps.mark_viewport();
            parse_mq_length_px(&vlow).map_or(MediaFeature::Unknown, |px| {
                MediaFeature::Width(CmpOp::Ge, px)
            })
        }
        "max-width" | "max-device-width" => {
            deps.mark_viewport();
            parse_mq_length_px(&vlow).map_or(MediaFeature::Unknown, |px| {
                MediaFeature::Width(CmpOp::Le, px)
            })
        }
        "width" | "device-width" => {
            deps.mark_viewport();
            parse_mq_length_px(&vlow).map_or(MediaFeature::Unknown, |px| {
                MediaFeature::Width(CmpOp::Eq, px)
            })
        }
        "min-height" | "min-device-height" => {
            deps.mark_viewport();
            parse_mq_length_px(&vlow).map_or(MediaFeature::Unknown, |px| {
                MediaFeature::Height(CmpOp::Ge, px)
            })
        }
        "max-height" | "max-device-height" => {
            deps.mark_viewport();
            parse_mq_length_px(&vlow).map_or(MediaFeature::Unknown, |px| {
                MediaFeature::Height(CmpOp::Le, px)
            })
        }
        "height" | "device-height" => {
            deps.mark_viewport();
            parse_mq_length_px(&vlow).map_or(MediaFeature::Unknown, |px| {
                MediaFeature::Height(CmpOp::Eq, px)
            })
        }
        "orientation" => {
            deps.mark_viewport();
            match vlow.as_str() {
                "landscape" => MediaFeature::AspectRatio(CmpOp::Ge, 1.0),
                "portrait" => MediaFeature::AspectRatio(CmpOp::Lt, 1.0),
                _ => MediaFeature::Unknown,
            }
        }
        _ => MediaFeature::Unknown,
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
    parse_container_expr_depth(raw, 0)
}

fn parse_container_expr_depth(raw: &str, depth: usize) -> ContainerCond {
    if depth >= MAX_QUERY_NESTING_DEPTH {
        return ContainerCond::Unknown;
    }
    let s = raw.trim();
    if let Some(parts) = split_boolean_kw(s, "or") {
        return ContainerCond::Or(
            parts
                .into_iter()
                .map(|p| parse_container_expr_depth(p, depth + 1))
                .collect(),
        );
    }
    if let Some(parts) = split_boolean_kw(s, "and") {
        return ContainerCond::And(
            parts
                .into_iter()
                .map(|p| parse_container_expr_depth(p, depth + 1))
                .collect(),
        );
    }
    if let Some(rest) = strip_leading_kw(s, "not") {
        return ContainerCond::Not(Box::new(parse_container_expr_depth(rest, depth + 1)));
    }
    if let Some(inner) = unwrap_outer_paren(s) {
        if looks_like_boolean_group(inner) {
            return parse_container_expr_depth(inner, depth + 1);
        }
        return parse_single_container_cond(inner);
    }
    ContainerCond::Unknown
}

fn parse_single_container_cond(raw: &str) -> ContainerCond {
    let s = raw.trim();
    if let Some(colon) = find_top_level_char(s, b':') {
        let name = s[..colon].trim().to_ascii_lowercase();
        let val = s[colon + 1..].trim();
        let Some(px) = parse_mq_length_px(val) else {
            return ContainerCond::Unknown;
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
            _ => ContainerCond::Unknown,
        };
    }
    if let Some(ops) = parse_range_comparisons(s) {
        let mut items = Vec::new();
        for (axis_str, op, val_str) in ops {
            let Some(px) = parse_mq_length_px(val_str) else {
                return ContainerCond::Unknown;
            };
            let axis = match axis_str {
                "width" | "inline-size" => SizeAxis::Width,
                "height" | "block-size" => SizeAxis::Height,
                _ => return ContainerCond::Unknown,
            };
            items.push(ContainerCond::SizeCmp {
                axis,
                op,
                val_px: px,
            });
        }
        return match items.len() {
            0 => ContainerCond::Unknown,
            1 => items.pop().unwrap_or(ContainerCond::Unknown),
            _ => ContainerCond::And(items),
        };
    }
    ContainerCond::Unknown
}

pub(super) fn eval_container_cond(cond: &ContainerCond, w: Option<f32>, h: Option<f32>) -> bool {
    eval_container_tri(cond, w, h).is_true()
}

fn eval_container_tri(cond: &ContainerCond, w: Option<f32>, h: Option<f32>) -> TriBool {
    match cond {
        ContainerCond::SizeCmp { axis, op, val_px } => {
            let measured = match axis {
                SizeAxis::Width => w,
                SizeAxis::Height => h,
            };
            measured.map_or(TriBool::Unknown, |m| {
                TriBool::from_bool(op.eval(m, *val_px))
            })
        }
        ContainerCond::And(items) => items
            .iter()
            .fold(TriBool::True, |acc, c| acc.and(eval_container_tri(c, w, h))),
        ContainerCond::Or(items) => items
            .iter()
            .fold(TriBool::False, |acc, c| acc.or(eval_container_tri(c, w, h))),
        ContainerCond::Not(inner) => eval_container_tri(inner, w, h).not(),
        ContainerCond::Unknown => TriBool::Unknown,
    }
}

pub(super) fn eval_supports_expr(
    raw: &str,
    atoms: &mut AtomPool,
    prop_validator: &mut dyn FnMut(&str, &str, &mut AtomPool) -> bool,
) -> bool {
    eval_supports_expr_depth(raw, atoms, prop_validator, 0)
}

fn eval_supports_expr_depth(
    raw: &str,
    atoms: &mut AtomPool,
    prop_validator: &mut dyn FnMut(&str, &str, &mut AtomPool) -> bool,
    depth: usize,
) -> bool {
    if depth >= MAX_QUERY_NESTING_DEPTH {
        return false;
    }
    let s = raw.trim();
    if let Some(parts) = split_boolean_kw(s, "or") {
        return parts
            .into_iter()
            .any(|p| eval_supports_expr_depth(p, atoms, prop_validator, depth + 1));
    }
    if let Some(parts) = split_boolean_kw(s, "and") {
        return parts
            .into_iter()
            .all(|p| eval_supports_expr_depth(p, atoms, prop_validator, depth + 1));
    }
    if let Some(rest) = strip_leading_kw(s, "not") {
        return !eval_supports_expr_depth(rest, atoms, prop_validator, depth + 1);
    }
    if let Some(inner) = strip_selector_fn(s) {
        return parse_selector_list_str(inner.trim(), atoms)
            .is_ok_and(|list| list.0.iter().all(|sel| !sel.pseudo_never_matches));
    }
    if let Some(inner) = unwrap_outer_paren(s) {
        if looks_like_boolean_group(inner) || strip_selector_fn(inner.trim()).is_some() {
            return eval_supports_expr_depth(inner, atoms, prop_validator, depth + 1);
        }
        if let Some(colon) = find_top_level_char(inner, b':') {
            let prop = inner[..colon].trim();
            let val = inner[colon + 1..].trim();
            return !prop.is_empty() && !val.is_empty() && prop_validator(prop, val, atoms);
        }
    }
    false
}

fn strip_selector_fn(s: &str) -> Option<&str> {
    let bytes = s.as_bytes();
    (bytes.len() >= 10
        && bytes[..9].eq_ignore_ascii_case(b"selector(")
        && bytes[bytes.len() - 1] == b')')
        .then(|| &s[9..s.len() - 1])
}
