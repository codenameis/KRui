//! W3C property inheritance classification and `initial` / `inherit` / `unset` / IACVT resets.

use std::rc::Rc;

use crate::calc_expr::CssDimValue;
use crate::computed_style::{ComputedNodeStyle, DeferredDims};
use krui_style::{
    AlignItems, AnimationListRef, BoxSizing, Color, ColorScheme, ContainIntrinsicSize,
    ContentVisibility, CornerRadii, CssFilterEffect, CursorStyle, DisplayMode, Edges,
    FlexDirection, FontFamilyStack, FontVariationList, GridAutoFlow, GridLinePair, GridTrackList,
    JustifyContent, LineHeight, ObjectFit, OverflowMode, OverflowWrapMode, PositionMode,
    ScrollbarWidth, ShadowStack, StandaloneTransform, TextAlign, TextAlignOrigin, TextBoxEdge,
    TextBoxTrim, TextDirection, TransformListRef, TransitionSpec, UserSelect, WhiteSpaceMode,
    WordBreakMode,
};

/// Returns `true` if `prop` inherits by default in CSS (used by `unset` and IACVT fallback).
pub(crate) fn is_inherited_property(prop: &str) -> bool {
    matches!(
        prop,
        "color"
            | "color-scheme"
            | "direction"
            | "font"
            | "font-family"
            | "font-size"
            | "font-style"
            | "font-weight"
            | "font-variation-settings"
            | "letter-spacing"
            | "line-height"
            | "overflow-wrap"
            | "word-wrap"
            | "text-align"
            | "white-space"
            | "word-break"
            | "visibility"
            | "pointer-events"
            | "cursor"
            | "caret-color"
            | "accent-color"
            | "scrollbar-color"
            | "text-box-edge"
            | "--krui-text-box-edge"
    )
}

/// Applies `all: initial | inherit | unset` onto `style`.
pub(crate) fn apply_all_shorthand(
    kw: &str,
    default_display: DisplayMode,
    parent: Option<&ComputedNodeStyle>,
    style: &mut ComputedNodeStyle,
) -> bool {
    let custom_props = Rc::clone(&style.inherited.custom_props);
    if kw.eq_ignore_ascii_case("initial") {
        *style = ComputedNodeStyle::default();
        style.layout.display = default_display;
    } else if kw.eq_ignore_ascii_case("inherit") {
        if let Some(p) = parent {
            *style = p.clone();
        } else {
            *style = ComputedNodeStyle::default();
        }
    } else if kw.eq_ignore_ascii_case("unset")
        || kw.eq_ignore_ascii_case("revert")
        || kw.eq_ignore_ascii_case("revert-layer")
    {
        *style =
            ComputedNodeStyle::from_parent_inherited(parent.map(|p| &p.inherited), default_display);
    } else {
        style.inherited.custom_props = custom_props;
        return false;
    }
    style.inherited.custom_props = custom_props;
    true
}

/// Resets one property to its inherited value or W3C initial value (for `inherit`, `initial`, `unset`, or IACVT).
pub(crate) fn reset_single_property(
    prop: &str,
    use_inherited: bool,
    default_display: DisplayMode,
    parent: Option<&ComputedNodeStyle>,
    style: &mut ComputedNodeStyle,
) {
    if use_inherited {
        if let Some(p) = parent {
            copy_prop_from(prop, p, style);
            return;
        }
    }
    reset_prop_to_initial(prop, default_display, style);
}

fn reset_prop_to_initial(prop: &str, default_display: DisplayMode, style: &mut ComputedNodeStyle) {
    if reset_deferred_layout_initial(prop, style)
        || reset_layout_initial(prop, default_display, style)
        || reset_paint_initial(prop, style)
    {
        return;
    }
    reset_text_initial(prop, style);
}

fn reset_deferred_layout_initial(prop: &str, style: &mut ComputedNodeStyle) -> bool {
    let apply_dim = |def: &mut DeferredDims| -> bool {
        match prop {
            "width" | "inline-size" => def.width = CssDimValue::Auto,
            "height" | "block-size" => def.height = CssDimValue::Auto,
            "min-width" | "min-inline-size" => def.min_width = CssDimValue::Auto,
            "min-height" | "min-block-size" => def.min_height = CssDimValue::Auto,
            "max-width" | "max-inline-size" => def.max_width = CssDimValue::None,
            "max-height" | "max-block-size" => def.max_height = CssDimValue::None,
            "flex-basis" => def.flex_basis = CssDimValue::Auto,
            "inset" => def.inset = [const { CssDimValue::Auto }; 4],
            "top" => def.inset[0] = CssDimValue::Auto,
            "right" => def.inset[1] = CssDimValue::Auto,
            "bottom" => def.inset[2] = CssDimValue::Auto,
            "left" => def.inset[3] = CssDimValue::Auto,
            "margin" => def.margin = [const { CssDimValue::Px(0.0) }; 4],
            "padding" => def.padding = [const { CssDimValue::Px(0.0) }; 4],
            _ => return false,
        }
        true
    };
    if prop == "padding" {
        style.layout.padding_explicit = false;
    }
    if let Some(def) = style.deferred.as_deref_mut() {
        return apply_dim(def);
    }
    matches!(
        prop,
        "width"
            | "inline-size"
            | "height"
            | "block-size"
            | "min-width"
            | "min-inline-size"
            | "min-height"
            | "min-block-size"
            | "max-width"
            | "max-inline-size"
            | "max-height"
            | "max-block-size"
            | "flex-basis"
            | "inset"
            | "top"
            | "right"
            | "bottom"
            | "left"
            | "margin"
            | "padding"
    )
}

fn reset_layout_initial(
    prop: &str,
    default_display: DisplayMode,
    style: &mut ComputedNodeStyle,
) -> bool {
    match prop {
        "display" => {
            style.layout.display = default_display;
            style.layout.display_explicit_flex = false;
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
            style.layout.flex_direction_explicit = false;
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
        "grid-row" => style.layout.grid_row = GridLinePair::AUTO,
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

fn reset_paint_initial(prop: &str, style: &mut ComputedNodeStyle) -> bool {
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
        }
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

fn reset_text_initial(prop: &str, style: &mut ComputedNodeStyle) {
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

fn copy_prop_from(prop: &str, src: &ComputedNodeStyle, dst: &mut ComputedNodeStyle) {
    match prop {
        "color" => {
            dst.paint.text_color = src.paint.text_color;
            dst.inherited.color = src.inherited.color;
            dst.inherited.text.color = src.inherited.text.color;
        }
        "color-scheme" => dst.inherited.color_scheme = src.inherited.color_scheme,
        "font-size" => {
            dst.text.font_size = src.text.font_size;
            dst.inherited.font_size_px = src.inherited.font_size_px;
            dst.inherited.text.font_size = src.inherited.text.font_size;
        }
        "font-weight" => {
            dst.text.font_weight = src.text.font_weight;
            dst.inherited.text.font_weight = src.inherited.text.font_weight;
        }
        "font-style" => {
            dst.text.italic = src.text.italic;
            dst.inherited.text.italic = src.inherited.text.italic;
        }
        "font-family" => {
            dst.text.font_family = src.text.font_family;
            dst.inherited.text.font_family = src.inherited.text.font_family;
        }
        "line-height" => {
            dst.text.line_height = src.text.line_height;
            dst.inherited.text.line_height = src.inherited.text.line_height;
        }
        "letter-spacing" => {
            dst.text.letter_spacing_px = src.text.letter_spacing_px;
            dst.inherited.text.letter_spacing_px = src.inherited.text.letter_spacing_px;
        }
        "text-align" => {
            dst.text.text_align = src.text.text_align;
            dst.text.text_align_origin = src.text.text_align_origin;
            dst.inherited.text.text_align = src.inherited.text.text_align;
        }
        "direction" => {
            dst.text.direction = src.text.direction;
            dst.inherited.text.direction = src.inherited.text.direction;
        }
        "visibility" => dst.inherited.visibility_hidden = src.inherited.visibility_hidden,
        "pointer-events" => dst.inherited.pointer_events_none = src.inherited.pointer_events_none,
        "cursor" => {
            dst.paint.cursor = src.paint.cursor;
            dst.inherited.cursor = src.inherited.cursor;
        }
        "background-color" => dst.paint.background_color = src.paint.background_color,
        "border-width" => {
            dst.layout.border_width = src.layout.border_width;
            dst.layout.border_edges = src.layout.border_edges;
            let _ = dst.paint.set_raw_border_width(src.paint.raw_border_width);
        }
        "border-style" => {
            let _ = dst.paint.set_border_style_mask(src.paint.border_style_mask);
            dst.layout.border_style_mask = src.layout.border_style_mask;
        }
        "border-color" => {
            dst.paint.border_color = src.paint.border_color;
            dst.paint.border_side_colors = src.paint.border_side_colors;
        }
        "width" => dst.deferred_mut().width = src.inherited_width_dim(),
        "height" => dst.deferred_mut().height = src.inherited_height_dim(),
        "padding" => dst.deferred_mut().padding = src.inherited_padding_dims(),
        "margin" => dst.deferred_mut().margin = src.inherited_margin_dims(),
        "display" => {
            dst.layout.display = src.layout.display;
            dst.layout.display_explicit_flex = src.layout.display_explicit_flex;
        }
        _ => {}
    }
}

/// Ensures unused edge import won't trigger lint if not needed directly.
pub(crate) fn _sync_edges_guard(e: Edges) -> Edges {
    e
}
