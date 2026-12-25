//! Per-property W3C initial value resets for layout, paint, border, and typography fields.

use crate::computed_style::ComputedNodeStyle;
use krui_style::{
    AlignItems, AnimationListRef, BoxSizing, Color, ColorScheme, ContainIntrinsicSize,
    ContentVisibility, CornerRadii, CssFilterEffect, CursorStyle, DisplayMode, FlexDirection,
    FontFamilyStack, FontVariationList, GridAutoFlow, GridLinePair, GridTrackList, JustifyContent,
    LineHeight, ObjectFit, OverflowMode, OverflowWrapMode, PositionMode, ScrollbarWidth,
    ShadowStack, StandaloneTransform, TextAlign, TextAlignOrigin, TextBoxEdge, TextBoxTrim,
    TextDirection, TransformListRef, TransitionSpec, UserSelect, WhiteSpaceMode, WordBreakMode,
};

pub(super) fn reset_layout_initial(
    prop: &str,
    default_display: DisplayMode,
    style: &mut ComputedNodeStyle,
) -> bool {
    match prop {
        "display" => {
            style.layout.display = default_display;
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
        "justify-content" => style.layout.justify_content = JustifyContent::FlexStart,
        "align-items" => style.layout.align_items = AlignItems::Stretch,
        "align-self" => style.layout.align_self = None,
        "justify-items" => style.layout.justify_items = None,
        "justify-self" => style.layout.justify_self = None,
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
        "content-visibility" | "--krui-content-visibility" => {
            style.content_visibility = ContentVisibility::Visible;
        }
        "contain-intrinsic-size" | "--krui-contain-intrinsic-size" => {
            style.contain_intrinsic_size = ContainIntrinsicSize::default();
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
        "background" => {
            style.paint.background_color = Color::TRANSPARENT;
            style.paint.background_gradient = None;
            style.paint.radial_gradient = None;
            style.paint.conic_gradient = None;
        }
        "opacity" => style.paint.opacity = 1.0,
        "border-width"
        | "border-style"
        | "border-color"
        | "border"
        | "border-radius"
        | "border-top-left-radius"
        | "border-top-right-radius"
        | "border-bottom-right-radius"
        | "border-bottom-left-radius"
        | "border-top-color"
        | "border-right-color"
        | "border-bottom-color"
        | "border-left-color"
        | "border-top-width"
        | "border-right-width"
        | "border-bottom-width"
        | "border-left-width" => reset_border_initial(prop, style),
        "outline" | "outline-width" => style.paint.outline_width = 0.0,
        "outline-offset" => style.paint.outline_offset = 0.0,
        "box-shadow" => {
            style.paint.box_shadow = None;
            style.paint.secondary_shadow = None;
            style.paint.shadow_stack = ShadowStack::EMPTY;
        }
        "transform" => style.paint.transform_list = TransformListRef::Empty,
        "translate" | "rotate" | "scale" | "transform-origin" => {
            style.paint.standalone_transform = StandaloneTransform::IDENTITY;
        }
        "filter" => style.paint.filter = CssFilterEffect::IDENTITY,
        "backdrop-filter" => style.paint.backdrop_blur_px = 0.0,
        "clip-path" => style.paint.clip_path = None,
        "transition" => {
            style.paint.transition = TransitionSpec::NONE;
            style.transition_lh = None;
        }
        "animation" => {
            style.paint.animations = AnimationListRef::Empty;
            style.animation_lh = None;
        }
        "cursor" => {
            style.paint.cursor = CursorStyle::Auto;
            style.inherited.cursor = CursorStyle::Auto;
        }
        "user-select" | "-webkit-user-select" => style.paint.user_select = UserSelect::Auto,
        "object-fit" => style.paint.object_fit = ObjectFit::Fill,
        _ => return false,
    }
    true
}

pub(super) fn reset_text_initial(prop: &str, style: &mut ComputedNodeStyle) {
    match prop {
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
        _ => {}
    }
}

fn reset_border_initial(prop: &str, style: &mut ComputedNodeStyle) {
    match prop {
        "border-width" => {
            style.layout.border_width = 0.0;
            style.layout.border_edges = None;
            style.paint.set_raw_border_width(0.0);
        }
        "border-style" => {
            let _ = style.paint.set_border_style_mask(0);
            style.layout.border_style_mask = 0;
        }
        "border-color" => {
            style.paint.border_color = Color::TRANSPARENT;
            style.paint.border_side_colors = None;
            style.border_color_explicit_mask = 0;
        }
        "border-top-color" => reset_side_color(0, style),
        "border-right-color" => reset_side_color(1, style),
        "border-bottom-color" => reset_side_color(2, style),
        "border-left-color" => reset_side_color(3, style),
        "border-top-width" => reset_side_width(0, style),
        "border-right-width" => reset_side_width(1, style),
        "border-bottom-width" => reset_side_width(2, style),
        "border-left-width" => reset_side_width(3, style),
        "border" => {
            style.layout.border_width = 0.0;
            style.layout.border_edges = None;
            style.layout.border_style_mask = 0;
            style.paint.raw_border_width = 0.0;
            style.paint.border_width = 0.0;
            style.paint.border_style_mask = 0;
            style.paint.border_side_colors = None;
            style.border_color_explicit_mask = 0;
        }
        "border-radius" => {
            style.paint.border_radius = 0.0;
            style.paint.corner_radii = CornerRadii::ZERO;
            style.paint.corner_radii_pct_mask = 0;
        }
        "border-top-left-radius" => {
            style.paint.corner_radii.top_left = 0.0;
            style.paint.corner_radii_pct_mask &= !0x01;
            style.paint.border_radius = style.paint.corner_radii.max_radius();
        }
        "border-top-right-radius" => {
            style.paint.corner_radii.top_right = 0.0;
            style.paint.corner_radii_pct_mask &= !0x02;
            style.paint.border_radius = style.paint.corner_radii.max_radius();
        }
        "border-bottom-right-radius" => {
            style.paint.corner_radii.bottom_right = 0.0;
            style.paint.corner_radii_pct_mask &= !0x04;
            style.paint.border_radius = style.paint.corner_radii.max_radius();
        }
        "border-bottom-left-radius" => {
            style.paint.corner_radii.bottom_left = 0.0;
            style.paint.corner_radii_pct_mask &= !0x08;
            style.paint.border_radius = style.paint.corner_radii.max_radius();
        }
        _ => {}
    }
}

fn reset_side_color(side: usize, style: &mut ComputedNodeStyle) {
    style.border_color_explicit_mask &= !(1_u8 << side);
    if let Some(mut sides) = style.paint.border_side_colors {
        sides[side] = Color::TRANSPARENT;
        style.paint.border_side_colors = Some(sides);
    }
}

fn reset_side_width(side: usize, style: &mut ComputedNodeStyle) {
    let mut edges = style.layout.raw_border_edges();
    match side {
        0 => edges.top = 0.0,
        1 => edges.right = 0.0,
        2 => edges.bottom = 0.0,
        3 => edges.left = 0.0,
        _ => {}
    }
    style.layout.border_edges = Some(edges);
    style.layout.border_width = edges.top.max(edges.right).max(edges.bottom).max(edges.left);
    let _ = style.paint.set_raw_border_width(style.layout.border_width);
}
