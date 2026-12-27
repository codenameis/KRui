//! Per-property W3C initial value resets for layout, paint, border, and typography fields.

use crate::computed_style::ComputedNodeStyle;
use krui_style::{
    AlignItems, AnimationListRef, BoxSizing, Color, ColorScheme, ContainIntrinsicAxis,
    ContainIntrinsicSize, ContentVisibility, CssFilterEffect, CursorStyle, DisplayMode,
    FlexDirection, FontFamilyStack, FontVariationList, GridAutoFlow, GridLinePair, GridTrackList,
    JustifyContent, LineHeight, ObjectFit, OverflowMode, OverflowWrapMode, PositionMode,
    ScrollbarWidth, ShadowStack, TextAlign, TextAlignOrigin, TextBoxEdge, TextBoxTrim,
    TextDirection, TransformListRef, TransitionSpec, UserSelect, WhiteSpaceMode, WordBreakMode,
};

pub(super) fn reset_layout_initial(prop: &str, style: &mut ComputedNodeStyle) -> bool {
    match prop {
        "display" => {
            style.layout.display = DisplayMode::Inline;
            style.layout.explicit_flags.set_display_explicit_flex(false);
        }
        "position" => style.layout.position = PositionMode::Static,
        "box-sizing" => style.layout.box_sizing = BoxSizing::ContentBox,
        "overflow" => {
            style.layout.overflow = OverflowMode::Visible;
            style.layout.overflow_x = None;
            style.layout.overflow_y = None;
        }
        "overflow-x" => style.layout.overflow_x = None,
        "overflow-y" => style.layout.overflow_y = None,
        "z-index" => {
            style.layout.z_index = 0;
            style.layout.has_z_index = false;
        }
        "aspect-ratio" => style.layout.aspect_ratio = None,
        "flex-grow" => style.layout.flex_grow = 0.0,
        "flex-shrink" => style.layout.flex_shrink = 1.0,
        "flex-direction" => {
            style.layout.flex_direction = FlexDirection::Column;
            style
                .layout
                .explicit_flags
                .set_flex_direction_explicit(false);
        }
        "flex-wrap" => style.layout.flex_wrap = false,
        "flex-flow" => {
            style.layout.flex_direction = FlexDirection::Column;
            style
                .layout
                .explicit_flags
                .set_flex_direction_explicit(false);
            style.layout.flex_wrap = false;
        }
        "justify-content" => style.layout.justify_content = JustifyContent::FlexStart,
        "align-items" => style.layout.align_items = AlignItems::Stretch,
        "align-self" => style.layout.align_self = None,
        "justify-items" => style.layout.justify_items = None,
        "justify-self" => style.layout.justify_self = None,
        "place-items" => {
            style.layout.align_items = AlignItems::Stretch;
            style.layout.justify_items = None;
        }
        "place-self" => {
            style.layout.align_self = None;
            style.layout.justify_self = None;
        }
        _ => return reset_grid_or_container_initial(prop, style),
    }
    true
}

fn reset_grid_or_container_initial(prop: &str, style: &mut ComputedNodeStyle) -> bool {
    match prop {
        "gap" => {
            style.layout.gap = 0.0;
            style.layout.row_gap = None;
            style.layout.column_gap = None;
        }
        "row-gap" => style.layout.row_gap = None,
        "column-gap" => style.layout.column_gap = None,
        "grid-template-columns" => style.layout.grid_template_columns = GridTrackList::EMPTY,
        "grid-template-rows" => style.layout.grid_template_rows = GridTrackList::EMPTY,
        "grid-auto-flow" => style.layout.grid_auto_flow = GridAutoFlow::Row,
        "grid-column" => style.layout.grid_column = GridLinePair::AUTO,
        "grid-column-start" => style.layout.grid_column.start = krui_style::GridPlacementAtom::Auto,
        "grid-column-end" => style.layout.grid_column.end = krui_style::GridPlacementAtom::Auto,
        "grid-row" => style.layout.grid_row = GridLinePair::AUTO,
        "grid-row-start" => style.layout.grid_row.start = krui_style::GridPlacementAtom::Auto,
        "grid-row-end" => style.layout.grid_row.end = krui_style::GridPlacementAtom::Auto,
        "scrollbar-width" => style.layout.scrollbar_width = ScrollbarWidth::Auto,
        "container" => style.container = crate::computed_style::ContainerMeta::default(),
        "container-type" => {
            style.container.inline_size = false;
            style.container.block_size = false;
        }
        "container-name" => style.container.names.clear(),
        "content-visibility" | "--krui-content-visibility" => {
            style.content_visibility = ContentVisibility::Visible;
        }
        "contain-intrinsic-size" | "--krui-contain-intrinsic-size" => {
            style.contain_intrinsic_size = ContainIntrinsicSize::default();
        }
        "contain-intrinsic-width" | "--krui-contain-intrinsic-width" => {
            style.contain_intrinsic_size.width = ContainIntrinsicAxis::None;
        }
        "contain-intrinsic-height" | "--krui-contain-intrinsic-height" => {
            style.contain_intrinsic_size.height = ContainIntrinsicAxis::None;
        }
        _ => return false,
    }
    true
}

pub(super) fn reset_paint_initial(prop: &str, style: &mut ComputedNodeStyle) -> bool {
    match prop {
        "background-color" => style.paint.background_color = Color::TRANSPARENT,
        "background-image" => {
            style.paint.background_gradient = None;
            style.paint.radial_gradient = None;
            style.paint.conic_gradient = None;
        }
        "background-size" => {
            style.paint.bg_size_scale = None;
            style.paint.bg_size_px_mask = 0;
        }
        "background-position" => style.paint.bg_position = None,
        "background" => {
            style.paint.background_color = Color::TRANSPARENT;
            style.paint.background_gradient = None;
            style.paint.radial_gradient = None;
            style.paint.conic_gradient = None;
            style.paint.bg_size_scale = None;
            style.paint.bg_size_px_mask = 0;
            style.paint.bg_position = None;
        }
        "opacity" => style.paint.opacity = 1.0,
        "box-shadow" => {
            style.paint.box_shadow = None;
            style.paint.secondary_shadow = None;
            style.paint.shadow_stack = ShadowStack::EMPTY;
        }
        "cursor" => {
            style.paint.cursor = CursorStyle::Auto;
            style.inherited.cursor = CursorStyle::Auto;
        }
        "caret-color" => {
            style.paint.caret_color = None;
            style.paint.flags.set_caret_uses_current_color(false);
            style.inherited.text.caret_color = None;
            style.inherited.text.caret_uses_current_color = None;
        }
        "accent-color" => {
            style.paint.accent_color = None;
            style.paint.flags.set_author_accent_color(false);
            style.inherited.text.accent_color = None;
            style.inherited.text.author_accent_color = None;
        }
        "scrollbar-color" => {
            style.paint.scrollbar_color = None;
            style.inherited.text.scrollbar_color = None;
        }
        "appearance" | "-webkit-appearance" => style.paint.flags.set_appearance_none(false),
        "user-select" | "-webkit-user-select" => style.paint.user_select = UserSelect::Auto,
        "object-fit" => style.paint.object_fit = ObjectFit::Fill,
        _ => return reset_transform_or_effect_initial(prop, style),
    }
    true
}

fn reset_transform_or_effect_initial(prop: &str, style: &mut ComputedNodeStyle) -> bool {
    match prop {
        "transform" => style.paint.transform_list = TransformListRef::Empty,
        "translate" => {
            style.paint.standalone_transform.translate_x =
                krui_style::standalone_transform::TranslateAxis::ZERO;
            style.paint.standalone_transform.translate_y =
                krui_style::standalone_transform::TranslateAxis::ZERO;
        }
        "rotate" => style.paint.standalone_transform.rotate_deg = 0.0,
        "scale" => {
            style.paint.standalone_transform.scale_x = 1.0;
            style.paint.standalone_transform.scale_y = 1.0;
        }
        "transform-origin" => {
            style.paint.standalone_transform.origin_x = krui_style::origin_axis::OriginAxis::CENTER;
            style.paint.standalone_transform.origin_y = krui_style::origin_axis::OriginAxis::CENTER;
        }
        "perspective" => style.paint.standalone_transform.perspective_px = None,
        "perspective-origin" => {
            style.paint.standalone_transform.perspective_origin_x =
                krui_style::origin_axis::OriginAxis::CENTER;
            style.paint.standalone_transform.perspective_origin_y =
                krui_style::origin_axis::OriginAxis::CENTER;
        }
        "transform-style" => style.paint.standalone_transform.preserve_3d = false,
        "backface-visibility" => style.paint.standalone_transform.backface_visible = true,
        "filter" => style.paint.filter = CssFilterEffect::IDENTITY,
        "backdrop-filter" | "-webkit-backdrop-filter" => style.paint.backdrop_blur_px = 0.0,
        "clip-path" => style.paint.clip_path = None,
        "transition" => {
            style.paint.transition = TransitionSpec::NONE;
            style.transition_lh = None;
        }
        "transition-property"
        | "transition-duration"
        | "transition-timing-function"
        | "transition-delay" => reset_transition_longhand(prop, style),
        "animation" => {
            style.paint.animations = AnimationListRef::Empty;
            style.animation_lh = None;
        }
        "animation-name"
        | "animation-duration"
        | "animation-timing-function"
        | "animation-delay"
        | "animation-iteration-count"
        | "animation-direction"
        | "animation-fill-mode"
        | "animation-play-state" => reset_anim_longhand(prop, style),
        _ => return false,
    }
    true
}

pub(super) fn reset_text_initial(prop: &str, style: &mut ComputedNodeStyle) -> bool {
    match prop {
        "font" => {
            for sub in [
                "font-size",
                "font-weight",
                "font-style",
                "font-family",
                "font-variation-settings",
                "line-height",
            ] {
                let _ = reset_text_initial(sub, style);
            }
        }
        "text-box" | "--krui-text-box" => {
            style.text.text_box_trim = TextBoxTrim::None;
            style.text.text_box_edge = TextBoxEdge::AUTO;
            style.inherited.text.text_box_edge = None;
        }
        "color" => {
            style.paint.text_color = Color::BLACK;
            style.inherited.color = None;
            style.inherited.text.color = None;
        }
        "color-scheme" => style.inherited.color_scheme = Some(ColorScheme::Light),
        "font-size" => {
            style.text.font_size = krui_style::DEFAULT_FONT_SIZE_PX;
            style.inherited.font_size_px = krui_style::DEFAULT_FONT_SIZE_PX;
            style.inherited.text.font_size = None;
        }
        "font-weight" => {
            style.text.font_weight = krui_style::DEFAULT_FONT_WEIGHT;
            style.inherited.text.font_weight = None;
        }
        "font-style" => {
            style.text.italic = false;
            style.inherited.text.italic = None;
        }
        "font-family" => {
            style.text.font_family = FontFamilyStack::Serif;
            style.inherited.text.font_family = None;
        }
        "font-variation-settings" => {
            style.text.variations = FontVariationList::EMPTY;
            style.inherited.text.variations = None;
        }
        "line-height" => {
            style.text.line_height = LineHeight::Normal;
            style.inherited.text.line_height = None;
        }
        "letter-spacing" => {
            style.text.letter_spacing_px = 0.0;
            style.inherited.text.letter_spacing_px = None;
        }
        _ => return reset_wrapping_text_initial(prop, style),
    }
    true
}

fn reset_wrapping_text_initial(prop: &str, style: &mut ComputedNodeStyle) -> bool {
    match prop {
        "text-align" => {
            style.text.text_align = TextAlign::Left;
            style.text.text_align_origin = TextAlignOrigin::Default;
            style.inherited.text.text_align = None;
        }
        "direction" => {
            style.text.direction = TextDirection::Auto;
            style.inherited.text.direction = None;
        }
        "white-space" => {
            style.text.white_space = WhiteSpaceMode::Normal;
            style.inherited.text.white_space = None;
        }
        "word-break" => {
            style.text.word_break = WordBreakMode::Normal;
            style.inherited.text.word_break = None;
        }
        "overflow-wrap" | "word-wrap" => {
            style.text.overflow_wrap = OverflowWrapMode::Normal;
            style.inherited.text.overflow_wrap = None;
        }
        "text-overflow" => style.text.text_overflow_ellipsis = false,
        "line-clamp" | "-webkit-line-clamp" | "--krui-line-clamp" => style.text.line_clamp = None,
        "text-box-trim" | "--krui-text-box-trim" => style.text.text_box_trim = TextBoxTrim::None,
        "text-box-edge" | "--krui-text-box-edge" => {
            style.text.text_box_edge = TextBoxEdge::AUTO;
            style.inherited.text.text_box_edge = None;
        }
        "visibility" => style.inherited.visibility_hidden = false,
        "pointer-events" => style.inherited.pointer_events_none = false,
        "content" => style.content = None,
        _ => return false,
    }
    true
}

fn reset_transition_longhand(prop: &str, style: &mut ComputedNodeStyle) {
    if let Some(lh) = style.transition_lh.as_deref_mut() {
        match prop {
            "transition-property" => lh.properties = None,
            "transition-duration" => lh.durations_ms = None,
            "transition-timing-function" => lh.curves = None,
            "transition-delay" => lh.delays_ms = None,
            _ => {}
        }
    }
    if style
        .transition_lh
        .as_deref()
        .is_none_or(|lh| !lh.is_any_set())
    {
        style.paint.transition = TransitionSpec::NONE;
    }
}

fn reset_anim_longhand(prop: &str, style: &mut ComputedNodeStyle) {
    if prop == "animation-name" {
        style.paint.animations = AnimationListRef::Empty;
    }
    let Some(lh) = style.animation_lh.as_deref_mut() else {
        return;
    };
    match prop {
        "animation-name" => lh.names = None,
        "animation-duration" => lh.durations_ms = None,
        "animation-timing-function" => lh.curves = None,
        "animation-delay" => lh.delays_ms = None,
        "animation-iteration-count" => lh.iterations = None,
        "animation-direction" => lh.directions = None,
        "animation-fill-mode" => lh.fill_modes = None,
        "animation-play-state" => lh.play_states = None,
        _ => {}
    }
}
