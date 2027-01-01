//! CSS paint, visual effects, borders, gradients, transforms, UI chrome, and animation parsers.

pub(crate) mod anim;
pub(super) mod borders;
pub(super) mod gradients;
pub(crate) mod keyframes;
pub(super) mod transforms;

use crate::calc_expr::{CalcEvalCtx, parse_number_expr};
use crate::color_parse::{ColorCtx, parse_color_with_ctx};
use crate::computed_style::ComputedNodeStyle;
use crate::css_split::split_top_level_ws;
use anim::apply_transition_or_anim_prop;
use borders::apply_border_or_shadow_prop;
use gradients::apply_background_prop;
use krui_style::{CursorStyle, UserSelect};
use transforms::apply_transform_or_effect_prop;

pub(crate) fn apply_paint_prop(
    name: &str,
    value: &str,
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    if apply_background_prop(name, value, calc_ctx, color_ctx, style) {
        return true;
    }
    if apply_border_or_shadow_prop(name, value, calc_ctx, color_ctx, style) {
        return true;
    }
    if apply_transform_or_effect_prop(name, value, calc_ctx, style) {
        return true;
    }
    if apply_transition_or_anim_prop(name, value, style) {
        return true;
    }
    apply_misc_paint_prop(name, value, calc_ctx, color_ctx, style)
}

fn apply_misc_paint_prop(
    name: &str,
    value: &str,
    calc_ctx: CalcEvalCtx,
    color_ctx: ColorCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let v = value.trim();
    match name {
        "opacity" => parse_opacity(v, calc_ctx).is_some_and(|op| {
            style.paint.opacity = op;
            style.placeholder_opacity = op;
            true
        }),
        "visibility" => match v.to_ascii_lowercase().as_str() {
            "visible" => {
                style.inherited.visibility_hidden = false;
                true
            }
            "hidden" | "collapse" => {
                style.inherited.visibility_hidden = true;
                true
            }
            _ => false,
        },
        "pointer-events" => match v.to_ascii_lowercase().as_str() {
            "auto" | "visiblepainted" | "all" => {
                style.inherited.pointer_events_none = false;
                true
            }
            "none" => {
                style.inherited.pointer_events_none = true;
                true
            }
            _ => false,
        },
        "user-select" | "-webkit-user-select" => parse_user_select(v).is_some_and(|us| {
            style.paint.user_select = us;
            true
        }),
        "cursor" => parse_cursor_style(v).is_some_and(|cs| {
            style.paint.cursor = cs;
            style.inherited.cursor = cs;
            true
        }),
        "appearance" | "-webkit-appearance" => {
            if v.eq_ignore_ascii_case("none") {
                style.paint.flags.set_appearance_none(true);
                true
            } else if v.eq_ignore_ascii_case("auto") {
                style.paint.flags.set_appearance_none(false);
                true
            } else {
                false
            }
        }
        _ => apply_control_color_prop(name, v, color_ctx, style),
    }
}

fn apply_control_color_prop(
    name: &str,
    v: &str,
    color_ctx: ColorCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    match name {
        "accent-color" => {
            if v.eq_ignore_ascii_case("auto") {
                style.paint.accent_color = None;
                style.paint.flags.set_author_accent_color(false);
                style.inherited.text.accent_color = Some(None);
                style.inherited.text.author_accent_color = Some(false);
                true
            } else if let Some(c) = parse_color_with_ctx(v, color_ctx) {
                style.paint.accent_color = Some(c);
                style.paint.flags.set_author_accent_color(true);
                style.inherited.text.accent_color = Some(Some(c));
                style.inherited.text.author_accent_color = Some(true);
                true
            } else {
                false
            }
        }
        "caret-color" => {
            if v.eq_ignore_ascii_case("auto") {
                style.paint.caret_color = None;
                style.paint.flags.set_caret_uses_current_color(false);
                style.inherited.text.caret_color = None;
                style.inherited.text.caret_uses_current_color = Some(false);
                true
            } else if v.eq_ignore_ascii_case("currentcolor") {
                style.paint.caret_color = None;
                style.paint.flags.set_caret_uses_current_color(true);
                style.inherited.text.caret_color = None;
                style.inherited.text.caret_uses_current_color = Some(true);
                true
            } else if let Some(c) = parse_color_with_ctx(v, color_ctx) {
                style.paint.caret_color = Some(c);
                style.paint.flags.set_caret_uses_current_color(false);
                style.inherited.text.caret_color = Some(c);
                style.inherited.text.caret_uses_current_color = Some(false);
                true
            } else {
                false
            }
        }
        "scrollbar-color" => parse_scrollbar_color(v, color_ctx, style),
        _ => false,
    }
}

fn parse_opacity(v: &str, calc_ctx: CalcEvalCtx) -> Option<f32> {
    if let Some(p) = v.strip_suffix('%') {
        return p
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|n| n.is_finite())
            .map(|n| (n * 0.01).clamp(0.0, 1.0));
    }
    parse_number_expr(v, calc_ctx).map(|n| n.clamp(0.0, 1.0))
}

fn parse_user_select(v: &str) -> Option<UserSelect> {
    match v.to_ascii_lowercase().as_str() {
        "auto" => Some(UserSelect::Auto),
        "none" => Some(UserSelect::None),
        "text" => Some(UserSelect::Text),
        "all" => Some(UserSelect::All),
        _ => None,
    }
}

fn parse_scrollbar_color(v: &str, color_ctx: ColorCtx, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("auto") {
        style.paint.scrollbar_color = None;
        style.inherited.text.scrollbar_color = Some(None);
        return true;
    }
    let toks = split_top_level_ws(v);
    if toks.len() != 2 {
        return false;
    }
    if let (Some(thumb), Some(track)) = (
        parse_color_with_ctx(toks[0], color_ctx),
        parse_color_with_ctx(toks[1], color_ctx),
    ) {
        style.paint.scrollbar_color = Some((thumb, track));
        style.inherited.text.scrollbar_color = Some(Some((thumb, track)));
        true
    } else {
        false
    }
}

fn parse_cursor_style(v: &str) -> Option<CursorStyle> {
    let last = v.split(',').next_back()?.trim().to_ascii_lowercase();
    match last.as_str() {
        "auto" => Some(CursorStyle::Auto),
        "default" => Some(CursorStyle::Default),
        "none" => Some(CursorStyle::None),
        "pointer" => Some(CursorStyle::Pointer),
        "text" => Some(CursorStyle::Text),
        "crosshair" => Some(CursorStyle::Crosshair),
        "move" => Some(CursorStyle::Move),
        "grab" => Some(CursorStyle::Grab),
        "grabbing" => Some(CursorStyle::Grabbing),
        "ew-resize" | "e-resize" | "w-resize" => Some(CursorStyle::EwResize),
        "ns-resize" | "n-resize" | "s-resize" => Some(CursorStyle::NsResize),
        "nesw-resize" | "ne-resize" | "sw-resize" => Some(CursorStyle::NeswResize),
        "nwse-resize" | "nw-resize" | "se-resize" => Some(CursorStyle::NwseResize),
        "col-resize" => Some(CursorStyle::ColResize),
        "row-resize" => Some(CursorStyle::RowResize),
        "not-allowed" | "no-drop" => Some(CursorStyle::NotAllowed),
        "wait" => Some(CursorStyle::Wait),
        "progress" => Some(CursorStyle::Progress),
        "zoom-in" => Some(CursorStyle::ZoomIn),
        "zoom-out" => Some(CursorStyle::ZoomOut),
        "help" => Some(CursorStyle::Help),
        "copy" => Some(CursorStyle::Copy),
        "alias" => Some(CursorStyle::Alias),
        "cell" => Some(CursorStyle::Cell),
        "all-scroll" => Some(CursorStyle::AllScroll),
        _ => None,
    }
}
