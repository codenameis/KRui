//! Box-layout, typography, and compositor paint keyframe patch operations (`LayoutPatchOp`,
//! `TextPatchOp`, `PaintPatchOp`).

use crate::box_edges::{BoxSide, ScrollbarWidth};
use crate::box_layout::{
    AlignItems, BoxSizing, Dimension, DisplayMode, Edges, FlexDirection, InsetEdges,
    JustifyContent, LayoutStyle, OverflowMode, PositionMode,
};
use crate::font::FontFamilyStack;
use crate::grid::{GridAutoFlow, GridLinePair, GridPlacementAtom, GridTrackList};
use crate::typography::{FontVariationList, LineHeight, TextBoxEdge, TextBoxTrim};
use crate::{TextAlign, TextAlignOrigin, TextDirection, TextStyle};

/// Box-layout field mutation used by `@keyframes` and layout transitions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LayoutPatchOp {
    /// Sets `layout.display`.
    Display(DisplayMode),
    /// Sets `layout.position`.
    Position(PositionMode),
    /// Sets `layout.overflow` and clears explicit `overflow_x`/`overflow_y` overrides.
    Overflow(OverflowMode),
    /// Sets `layout.flex_direction`.
    FlexDirection(FlexDirection),
    /// Sets `layout.flex_wrap`.
    FlexWrap(bool),
    /// Sets `layout.justify_content`.
    JustifyContent(JustifyContent),
    /// Sets `layout.align_items`.
    AlignItems(AlignItems),
    /// Sets `layout.flex_grow`.
    FlexGrow(f32),
    /// Sets `layout.flex_shrink`.
    FlexShrink(f32),
    /// Sets `layout.grid_columns`.
    GridColumns(u16),
    /// Sets `layout.grid_template_columns`.
    GridTemplateColumns(GridTrackList),
    /// Sets `layout.grid_template_rows`.
    GridTemplateRows(GridTrackList),
    /// Sets `layout.width`.
    Width(Dimension),
    /// Sets `layout.height`.
    Height(Dimension),
    /// Sets `layout.min_width`.
    MinWidth(Dimension),
    /// Sets `layout.min_height`.
    MinHeight(Dimension),
    /// Sets `layout.max_width`.
    MaxWidth(Dimension),
    /// Sets `layout.max_height`.
    MaxHeight(Dimension),
    /// Sets `layout.inset.top`.
    InsetTop(Dimension),
    /// Sets `layout.inset.right`.
    InsetRight(Dimension),
    /// Sets `layout.inset.bottom`.
    InsetBottom(Dimension),
    /// Sets `layout.inset.left`.
    InsetLeft(Dimension),
    /// Sets `layout.padding.top` (syncs `layout.padding_dims` if present).
    PaddingTop(f32),
    /// Sets `layout.padding.right` (syncs `layout.padding_dims` if present).
    PaddingRight(f32),
    /// Sets `layout.padding.bottom` (syncs `layout.padding_dims` if present).
    PaddingBottom(f32),
    /// Sets `layout.padding.left` (syncs `layout.padding_dims` if present).
    PaddingLeft(f32),
    /// Sets `layout.margin.top` (syncs `layout.margin_dims` if present).
    MarginTop(f32),
    /// Sets `layout.margin.right` (syncs `layout.margin_dims` if present).
    MarginRight(f32),
    /// Sets `layout.margin.bottom` (syncs `layout.margin_dims` if present).
    MarginBottom(f32),
    /// Sets `layout.margin.left` (syncs `layout.margin_dims` if present).
    MarginLeft(f32),
    /// Sets `layout.border_width` and clears per-side `layout.border_edges`.
    BorderWidth(f32),
    /// Sets `layout.border_edges`.
    BorderEdges(Option<Edges>),
    /// Sets one border side (`0=top, 1=right, 2=bottom, 3=left`) in `layout.border_edges`.
    BorderEdgeSide(u8, f32),
    /// Sets `layout.border_style_mask` (`0..=0x0F`).
    BorderStyleMask(u8),
    /// Sets `layout.overflow_x`.
    OverflowX(Option<OverflowMode>),
    /// Sets `layout.overflow_y`.
    OverflowY(Option<OverflowMode>),
    /// Sets `layout.gap` and clears explicit `row_gap`/`column_gap` overrides.
    Gap(f32),
    /// Sets `layout.row_gap`.
    RowGap(Option<f32>),
    /// Sets `layout.column_gap`.
    ColumnGap(Option<f32>),
    /// Sets `layout.aspect_ratio`.
    AspectRatio(Option<f32>),
    /// Sets `layout.z_index`.
    ZIndex(i32),
    /// Sets `layout.has_z_index` (`false` for `z-index: auto`).
    HasZIndex(bool),
    /// Sets `layout.display_explicit_flex`.
    DisplayExplicitFlex(bool),
    /// Sets `layout.flex_direction_explicit`.
    FlexDirectionExplicit(bool),
    /// Sets `layout.margin_dims` (and syncs `layout.margin`).
    MarginDims(Option<InsetEdges>),
    /// Sets `layout.padding_dims` (and syncs `layout.padding`).
    PaddingDims(Option<InsetEdges>),
    /// Sets `layout.flex_basis`.
    FlexBasis(Dimension),
    /// Sets `layout.align_self`.
    AlignSelf(Option<AlignItems>),
    /// Sets `layout.justify_items`.
    JustifyItems(Option<AlignItems>),
    /// Sets `layout.justify_self`.
    JustifySelf(Option<AlignItems>),
    /// Sets `layout.box_sizing`.
    BoxSizing(BoxSizing),
    /// Sets `layout.grid_auto_flow`.
    GridAutoFlow(GridAutoFlow),
    /// Sets `layout.grid_column`.
    GridColumn(GridLinePair),
    /// Sets `layout.grid_row`.
    GridRow(GridLinePair),
    /// Sets one margin edge (`BoxSide`) to any `Dimension` while syncing `margin` and `margin_dims`.
    MarginSideDim(BoxSide, Dimension),
    /// Sets one padding edge (`BoxSide`) to any `Dimension` while syncing `padding` and `padding_dims`.
    PaddingSideDim(BoxSide, Dimension),
    /// Sets `layout.grid_column.start`.
    GridColumnStart(GridPlacementAtom),
    /// Sets `layout.grid_column.end`.
    GridColumnEnd(GridPlacementAtom),
    /// Sets `layout.grid_row.start`.
    GridRowStart(GridPlacementAtom),
    /// Sets `layout.grid_row.end`.
    GridRowEnd(GridPlacementAtom),
    /// Sets `layout.padding_explicit`.
    PaddingExplicit(bool),
    /// Sets `layout.scrollbar_width`.
    ScrollbarWidth(ScrollbarWidth),
}

impl LayoutPatchOp {
    /// Applies this layout field mutation to `layout`.
    pub fn apply_to(self, layout: &mut LayoutStyle) {
        match self {
            Self::Display(v) => layout.display = v,
            Self::Position(v) => layout.position = v,
            Self::Overflow(v) => {
                (layout.overflow, layout.overflow_x, layout.overflow_y) = (v, None, None);
            }
            Self::OverflowX(v) => layout.overflow_x = v,
            Self::OverflowY(v) => layout.overflow_y = v,
            Self::FlexDirection(v) => layout.flex_direction = v,
            Self::FlexWrap(v) => layout.flex_wrap = v,
            Self::JustifyContent(v) => layout.justify_content = v,
            Self::AlignItems(v) => layout.align_items = v,
            Self::FlexGrow(v) => layout.flex_grow = v,
            Self::FlexShrink(v) => layout.flex_shrink = v,
            Self::GridColumns(v) => layout.grid_columns = v,
            Self::GridTemplateColumns(v) => layout.grid_template_columns = v,
            Self::GridTemplateRows(v) => layout.grid_template_rows = v,
            Self::Width(v) => layout.width = v,
            Self::Height(v) => layout.height = v,
            Self::MinWidth(v) => layout.min_width = v,
            Self::MinHeight(v) => layout.min_height = v,
            Self::MaxWidth(v) => layout.max_width = v,
            Self::MaxHeight(v) => layout.max_height = v,
            Self::InsetTop(v) => layout.inset.top = v,
            Self::InsetRight(v) => layout.inset.right = v,
            Self::InsetBottom(v) => layout.inset.bottom = v,
            Self::InsetLeft(v) => layout.inset.left = v,
            Self::PaddingTop(v) => layout.set_padding_side(BoxSide::Top, Dimension::Px(v)),
            Self::PaddingRight(v) => layout.set_padding_side(BoxSide::Right, Dimension::Px(v)),
            Self::PaddingBottom(v) => layout.set_padding_side(BoxSide::Bottom, Dimension::Px(v)),
            Self::PaddingLeft(v) => layout.set_padding_side(BoxSide::Left, Dimension::Px(v)),
            Self::MarginTop(v) => layout.set_margin_side(BoxSide::Top, Dimension::Px(v)),
            Self::MarginRight(v) => layout.set_margin_side(BoxSide::Right, Dimension::Px(v)),
            Self::MarginBottom(v) => layout.set_margin_side(BoxSide::Bottom, Dimension::Px(v)),
            Self::MarginLeft(v) => layout.set_margin_side(BoxSide::Left, Dimension::Px(v)),
            Self::MarginSideDim(side, v) => layout.set_margin_side(side, v),
            Self::PaddingSideDim(side, v) => layout.set_padding_side(side, v),
            Self::MarginDims(d) => apply_opt_margin_dims(layout, d),
            Self::PaddingDims(d) => apply_opt_padding_dims(layout, d),
            Self::FlexBasis(v) => layout.flex_basis = v,
            Self::AlignSelf(v) => layout.align_self = v,
            Self::JustifyItems(v) => layout.justify_items = v,
            Self::JustifySelf(v) => layout.justify_self = v,
            Self::BoxSizing(v) => layout.box_sizing = v,
            Self::GridAutoFlow(v) => layout.grid_auto_flow = v,
            Self::GridColumn(v) => layout.grid_column = v,
            Self::GridRow(v) => layout.grid_row = v,
            Self::GridColumnStart(v) => layout.grid_column.start = v,
            Self::GridColumnEnd(v) => layout.grid_column.end = v,
            Self::GridRowStart(v) => layout.grid_row.start = v,
            Self::GridRowEnd(v) => layout.grid_row.end = v,
            Self::BorderWidth(v) => (layout.border_width, layout.border_edges) = (v, None),
            Self::BorderEdges(v) => layout.border_edges = v,
            Self::BorderEdgeSide(side, v) => apply_border_edge_side(layout, side, v),
            Self::BorderStyleMask(m) => layout.border_style_mask = m & 0x0F,
            Self::ZIndex(z) => layout.z_index = z,
            Self::HasZIndex(b) => layout.has_z_index = b,
            Self::DisplayExplicitFlex(b) => layout.explicit_flags.set_display_explicit_flex(b),
            Self::FlexDirectionExplicit(b) => layout.explicit_flags.set_flex_direction_explicit(b),
            Self::PaddingExplicit(b) => layout.explicit_flags.set_padding_explicit(b),
            Self::ScrollbarWidth(sw) => layout.scrollbar_width = sw,
            Self::Gap(v) => (layout.gap, layout.row_gap, layout.column_gap) = (v, None, None),
            Self::RowGap(v) => layout.row_gap = v,
            Self::ColumnGap(v) => layout.column_gap = v,
            Self::AspectRatio(v) => layout.aspect_ratio = v,
        }
    }
}

fn apply_opt_margin_dims(layout: &mut LayoutStyle, dims: Option<InsetEdges>) {
    match dims {
        Some(d) => layout.set_margin_all(d),
        None => layout.margin_dims = None,
    }
}

fn apply_opt_padding_dims(layout: &mut LayoutStyle, dims: Option<InsetEdges>) {
    match dims {
        Some(d) => layout.set_padding_all(d),
        None => layout.padding_dims = None,
    }
}

fn apply_border_edge_side(layout: &mut LayoutStyle, side: u8, v: f32) {
    let mut e = layout.raw_border_edges();
    match side & 3 {
        0 => e.top = v,
        1 => e.right = v,
        2 => e.bottom = v,
        _ => e.left = v,
    }
    layout.border_edges = Some(e);
}

/// Typography field mutation used by `@keyframes` and style transitions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextPatchOp {
    /// Sets `text.font_size`.
    FontSize(f32),
    /// Sets `text.font_weight`.
    FontWeight(u16),
    /// Sets `text.line_height`.
    LineHeight(LineHeight),
    /// Sets `text.font_family`.
    FontFamily(FontFamilyStack),
    /// Sets `text.text_align`.
    TextAlign(TextAlign),
    /// Sets `text.direction`.
    Direction(TextDirection),
    /// Sets `text.text_box_trim`.
    TextBoxTrim(TextBoxTrim),
    /// Sets `text.text_box_edge`.
    TextBoxEdge(TextBoxEdge),
    /// Sets `text.variations`.
    Variations(FontVariationList),
}

impl TextPatchOp {
    /// Applies this typography mutation to `text`.
    pub fn apply_to(self, text: &mut TextStyle) {
        match self {
            Self::FontSize(v) => text.font_size = v,
            Self::FontWeight(v) => text.font_weight = v,
            Self::LineHeight(v) => text.line_height = v,
            Self::FontFamily(v) => text.font_family = v,
            Self::TextAlign(v) => {
                text.text_align = v;
                text.text_align_origin = TextAlignOrigin::Explicit;
            }
            Self::Direction(v) => text.direction = v,
            Self::TextBoxTrim(v) => text.text_box_trim = v,
            Self::TextBoxEdge(v) => text.text_box_edge = v,
            Self::Variations(v) => text.variations = v,
        }
    }
}

mod paint_ops;
pub use self::paint_ops::PaintPatchOp;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Color;
    use crate::paint_style::{BoxShadow, PaintStyle};
    use crate::shadow_stack::ShadowStack;

    #[test]
    fn box_shadow_patch_keeps_shadow_stack_synchronized() {
        let s1 = BoxShadow {
            offset_y: 2.0,
            blur_radius: 4.0,
            color: Color::rgba(0, 0, 0, 100),
            ..BoxShadow::default()
        };
        let s2 = BoxShadow {
            offset_y: 6.0,
            blur_radius: 12.0,
            color: Color::rgba(0, 0, 0, 180),
            ..BoxShadow::default()
        };
        let mut paint = PaintStyle::default();
        PaintPatchOp::ShadowStack(ShadowStack::from_layers(&[s1, s2])).apply_to(&mut paint);
        assert_eq!(paint.shadow_stack.as_slice().len(), 2);

        PaintPatchOp::BoxShadow(None).apply_to(&mut paint);
        assert_eq!(paint.shadow_stack.as_slice(), &[s2]);
        assert_eq!(paint.box_shadow, Some(s2));
        assert_eq!(paint.secondary_shadow, None);

        PaintPatchOp::BoxShadow(None).apply_to(&mut paint);
        assert!(paint.shadow_stack.is_empty());
        assert_eq!(paint.box_shadow, None);
    }
}
