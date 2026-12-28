//! Keyword parsers and contain-intrinsic value decoders for `prop_layout`.

use crate::atoms::AtomPool;
use crate::calc_expr::{CalcEvalCtx, parse_length_px, parse_number_expr};
use crate::computed_style::ComputedNodeStyle;
use crate::css_split::split_top_level_ws;
use krui_style::{
    AlignItems, ContainIntrinsicAxis, ContainIntrinsicSize, ContentVisibility, DisplayMode,
    JustifyContent, ObjectFit, OverflowMode, PositionMode,
};

pub(super) fn parse_display_mode(v: &str) -> Option<DisplayMode> {
    match v.to_ascii_lowercase().as_str() {
        "flex" => Some(DisplayMode::Flex),
        "inline-flex" => Some(DisplayMode::InlineFlex),
        "grid" => Some(DisplayMode::Grid),
        "inline-grid" => Some(DisplayMode::InlineGrid),
        "block" | "flow-root" | "list-item" | "table" => Some(DisplayMode::Block),
        "inline" => Some(DisplayMode::Inline),
        "inline-block" => Some(DisplayMode::InlineBlock),
        "contents" => Some(DisplayMode::Contents),
        "none" => Some(DisplayMode::None),
        _ => None,
    }
}

pub(super) fn parse_position_mode(v: &str) -> Option<PositionMode> {
    match v.to_ascii_lowercase().as_str() {
        "static" => Some(PositionMode::Static),
        "relative" => Some(PositionMode::Relative),
        "absolute" => Some(PositionMode::Absolute),
        "fixed" => Some(PositionMode::Fixed),
        "sticky" => Some(PositionMode::Sticky),
        _ => None,
    }
}

pub(super) fn parse_overflow(v: &str) -> Option<OverflowMode> {
    match v.to_ascii_lowercase().as_str() {
        "visible" => Some(OverflowMode::Visible),
        "hidden" | "clip" => Some(OverflowMode::Hidden),
        "scroll" | "auto" => Some(OverflowMode::Scroll),
        _ => None,
    }
}

pub(super) fn parse_overflow_two(v: &str, style: &mut ComputedNodeStyle) -> bool {
    let toks = split_top_level_ws(v);
    match toks.as_slice() {
        [a] => parse_overflow(a).is_some_and(|m| {
            style.layout.overflow = m;
            style.layout.overflow_x = None;
            style.layout.overflow_y = None;
            true
        }),
        [x, y] => match (parse_overflow(x), parse_overflow(y)) {
            (Some(mx), Some(my)) => {
                style.layout.overflow_x = Some(mx);
                style.layout.overflow_y = Some(my);
                true
            }
            _ => false,
        },
        _ => false,
    }
}

pub(super) fn parse_justify(v: &str) -> Option<JustifyContent> {
    match v.to_ascii_lowercase().as_str() {
        "flex-start" | "start" | "left" => Some(JustifyContent::FlexStart),
        "center" => Some(JustifyContent::Center),
        "flex-end" | "end" | "right" => Some(JustifyContent::FlexEnd),
        "space-between" => Some(JustifyContent::SpaceBetween),
        "space-around" => Some(JustifyContent::SpaceAround),
        "space-evenly" => Some(JustifyContent::SpaceEvenly),
        _ => None,
    }
}

pub(super) fn parse_align(v: &str) -> Option<AlignItems> {
    match v.to_ascii_lowercase().as_str() {
        "stretch" | "normal" => Some(AlignItems::Stretch),
        "flex-start" | "start" | "self-start" => Some(AlignItems::FlexStart),
        "center" => Some(AlignItems::Center),
        "flex-end" | "end" | "self-end" => Some(AlignItems::FlexEnd),
        "baseline" => Some(AlignItems::Baseline),
        _ => None,
    }
}

pub(super) fn parse_align_opt(v: &str) -> Option<Option<AlignItems>> {
    if v.eq_ignore_ascii_case("auto") {
        Some(None)
    } else {
        parse_align(v).map(Some)
    }
}

pub(super) fn parse_aspect_ratio(v: &str, ctx: CalcEvalCtx) -> Option<Option<f32>> {
    if v.eq_ignore_ascii_case("auto") {
        return Some(None);
    }
    let slash_parts = crate::css_split::split_top_level_slash(v);
    if slash_parts.len() == 2 {
        let w = parse_number_expr(slash_parts[0], ctx).filter(|n| *n > 0.0)?;
        let h = parse_number_expr(slash_parts[1], ctx).filter(|n| *n > 0.0)?;
        let ratio = w / h;
        return ratio.is_finite().then_some(Some(ratio));
    }
    if slash_parts.len() > 2 {
        return None;
    }
    parse_number_expr(v, ctx).filter(|n| *n > 0.0).map(Some)
}

pub(super) fn parse_object_fit(v: &str) -> Option<ObjectFit> {
    match v.to_ascii_lowercase().as_str() {
        "fill" => Some(ObjectFit::Fill),
        "contain" => Some(ObjectFit::Contain),
        "cover" => Some(ObjectFit::Cover),
        "scale-down" => Some(ObjectFit::ScaleDown),
        "none" => Some(ObjectFit::None),
        _ => None,
    }
}

pub(super) fn parse_container_type(v: &str, style: &mut ComputedNodeStyle) -> bool {
    match v.to_ascii_lowercase().as_str() {
        "normal" => {
            style.container.inline_size = false;
            style.container.block_size = false;
            true
        }
        "inline-size" => {
            style.container.inline_size = true;
            style.container.block_size = false;
            true
        }
        "size" => {
            style.container.inline_size = true;
            style.container.block_size = true;
            true
        }
        _ => false,
    }
}

pub(super) fn parse_container_name(
    v: &str,
    atoms: &mut AtomPool,
    style: &mut ComputedNodeStyle,
) -> bool {
    let mut parser = cssparser::Parser::new(v);
    let mut names = Vec::new();
    while !parser.is_exhausted() {
        let Ok(cssparser::Token::Ident(ident)) = parser.next() else {
            return false;
        };
        let lo = ident.to_ascii_lowercase();
        if matches!(
            lo.as_str(),
            "initial"
                | "inherit"
                | "unset"
                | "revert"
                | "revert-layer"
                | "default"
                | "and"
                | "or"
                | "not"
        ) {
            return false;
        }
        names.push(ident.as_ref().to_owned());
    }
    if names.is_empty() {
        return false;
    }
    if names.len() == 1 && names[0].eq_ignore_ascii_case("none") {
        style.container.names.clear();
        return true;
    }
    if names.iter().any(|n| n.eq_ignore_ascii_case("none")) {
        return false;
    }
    style.container.names = names.into_iter().map(|p| atoms.intern(&p)).collect();
    true
}

pub(super) fn parse_content_visibility(v: &str) -> Option<ContentVisibility> {
    match v.to_ascii_lowercase().as_str() {
        "visible" => Some(ContentVisibility::Visible),
        "auto" => Some(ContentVisibility::Auto),
        "hidden" => Some(ContentVisibility::Hidden),
        _ => None,
    }
}

pub(super) fn parse_contain_intrinsic_size(
    v: &str,
    ctx: CalcEvalCtx,
    out: &mut ContainIntrinsicSize,
) -> bool {
    let toks = split_top_level_ws(v);
    let mut axes = Vec::with_capacity(2);
    let mut i = 0;
    while i < toks.len() {
        if toks[i].eq_ignore_ascii_case("auto") {
            let Some(next) = toks.get(i + 1) else {
                return false;
            };
            let Some(px) = parse_length_px(next, ctx).filter(|p| *p >= 0.0) else {
                return false;
            };
            axes.push(ContainIntrinsicAxis::AutoLength(px));
            i += 2;
        } else if toks[i].eq_ignore_ascii_case("none") {
            axes.push(ContainIntrinsicAxis::None);
            i += 1;
        } else if let Some(px) = parse_length_px(toks[i], ctx).filter(|p| *p >= 0.0) {
            axes.push(ContainIntrinsicAxis::Length(px));
            i += 1;
        } else {
            return false;
        }
    }
    match axes.as_slice() {
        [a] => {
            out.width = *a;
            out.height = *a;
            true
        }
        [w, h] => {
            out.width = *w;
            out.height = *h;
            true
        }
        _ => false,
    }
}

pub(super) fn parse_contain_axis(v: &str, ctx: CalcEvalCtx) -> Option<ContainIntrinsicAxis> {
    let toks = split_top_level_ws(v);
    match toks.as_slice() {
        [a] if a.eq_ignore_ascii_case("none") => Some(ContainIntrinsicAxis::None),
        [a] => parse_length_px(a, ctx)
            .filter(|p| *p >= 0.0)
            .map(ContainIntrinsicAxis::Length),
        [a, b] if a.eq_ignore_ascii_case("auto") => parse_length_px(b, ctx)
            .filter(|p| *p >= 0.0)
            .map(ContainIntrinsicAxis::AutoLength),
        _ => None,
    }
}
