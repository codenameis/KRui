//! `LayoutStyle` resolution methods and default values.

use super::{
    AlignItems, BoxSizing, Dimension, DisplayMode, Edges, FlexDirection, GridAutoFlow,
    GridLinePair, GridTrackList, InsetEdges, JustifyContent, LayoutExplicitFlags, LayoutStyle,
    OverflowMode, PositionMode, ScrollbarWidth,
};

impl LayoutStyle {
    /// Resolves `flex-direction` so explicit `display: flex | inline-flex` defaults to `Row`
    /// while preserving any explicit `flex-direction` regardless of CSS declaration/class order.
    #[inline]
    pub const fn effective_flex_direction(&self) -> FlexDirection {
        if self.explicit_flags.flex_direction_explicit() {
            self.flex_direction
        } else if self.explicit_flags.display_explicit_flex() && self.display.is_flex() {
            FlexDirection::Row
        } else {
            self.flex_direction
        }
    }

    /// Returns effective horizontal overflow mode (`overflow-x` overriding shorthand `overflow`).
    #[inline]
    pub const fn effective_overflow_x(&self) -> OverflowMode {
        match self.overflow_x {
            Some(v) => v,
            None => self.overflow,
        }
    }

    /// Returns effective vertical overflow mode (`overflow-y` overriding shorthand `overflow`).
    #[inline]
    pub const fn effective_overflow_y(&self) -> OverflowMode {
        match self.overflow_y {
            Some(v) => v,
            None => self.overflow,
        }
    }

    /// Returns `true` when computed `overflow-x` or `overflow-y` establishes a scroll container.
    #[inline]
    pub const fn is_scroll_container(&self) -> bool {
        matches!(self.effective_overflow_x(), OverflowMode::Scroll)
            || matches!(self.effective_overflow_y(), OverflowMode::Scroll)
    }

    /// Returns `true` when computed `overflow-x` or `overflow-y` clips descendants (`hidden` or `scroll`).
    #[inline]
    pub const fn clips_overflow(&self) -> bool {
        !matches!(self.effective_overflow_x(), OverflowMode::Visible)
            || !matches!(self.effective_overflow_y(), OverflowMode::Visible)
    }

    /// Returns authored unmasked per-side border widths (`border_edges` overriding uniform `border_width`).
    #[inline]
    pub const fn raw_border_edges(&self) -> Edges {
        match self.border_edges {
            Some(edges) => edges,
            None => Edges::all(self.border_width),
        }
    }

    /// Returns computed per-side border widths (`0` on any side whose `border-*-style` is `none`/`hidden`).
    #[inline]
    pub const fn effective_border_edges(&self) -> Edges {
        let raw = self.raw_border_edges();
        let m = self.border_style_mask;
        Edges {
            top: if (m & 1) != 0 { raw.top } else { 0.0 },
            right: if (m & 2) != 0 { raw.right } else { 0.0 },
            bottom: if (m & 4) != 0 { raw.bottom } else { 0.0 },
            left: if (m & 8) != 0 { raw.left } else { 0.0 },
        }
    }

    /// Returns effective vertical (`row-gap`) spacing in logical pixels.
    #[inline]
    pub const fn effective_row_gap(&self) -> f32 {
        match self.row_gap {
            Some(v) => v,
            None => self.gap,
        }
    }

    /// Returns effective horizontal (`column-gap`) spacing in logical pixels.
    #[inline]
    pub const fn effective_column_gap(&self) -> f32 {
        match self.column_gap {
            Some(v) => v,
            None => self.gap,
        }
    }

    /// Returns `true` when this box establishes a CSS Flex or CSS Grid formatting context
    /// whose in-flow children undergo blockification (CSS Flexbox §4, CSS Grid §6.1).
    #[inline]
    pub const fn is_flex_or_grid_container(&self) -> bool {
        matches!(
            self.display,
            DisplayMode::Grid | DisplayMode::InlineGrid | DisplayMode::InlineFlex
        ) || (matches!(self.display, DisplayMode::Flex)
            && self.explicit_flags.display_explicit_flex())
    }

    /// Blockifies `self.display` in place while preserving explicit flex container semantics
    /// when `inline-flex` becomes `flex`.
    #[inline]
    pub fn blockify_in_place(&mut self) {
        let next = self.display.blockified();
        if next != self.display {
            if self.display == DisplayMode::InlineFlex {
                self.explicit_flags.set_display_explicit_flex(true);
            }
            self.display = next;
        }
    }
}

impl Default for LayoutStyle {
    fn default() -> Self {
        Self {
            display: DisplayMode::Flex,
            position: PositionMode::Static,
            overflow: OverflowMode::Visible,
            overflow_x: None,
            overflow_y: None,
            flex_direction: FlexDirection::Column,
            flex_wrap: false,
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::Stretch,
            width: Dimension::Auto,
            height: Dimension::Auto,
            min_width: Dimension::Auto,
            min_height: Dimension::Auto,
            max_width: Dimension::Auto,
            max_height: Dimension::Auto,
            margin: Edges::ZERO,
            padding: Edges::ZERO,
            border_width: 0.0,
            border_edges: None,
            border_style_mask: 0,
            gap: 0.0,
            row_gap: None,
            column_gap: None,
            aspect_ratio: None,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Dimension::Auto,
            align_self: None,
            justify_items: None,
            justify_self: None,
            box_sizing: BoxSizing::BorderBox,
            margin_dims: None,
            padding_dims: None,
            inset: InsetEdges::AUTO,
            grid_columns: 0,
            grid_template_columns: GridTrackList::EMPTY,
            grid_template_rows: GridTrackList::EMPTY,
            grid_auto_flow: GridAutoFlow::Row,
            grid_column: GridLinePair::AUTO,
            grid_row: GridLinePair::AUTO,
            z_index: 0,
            has_z_index: false,
            explicit_flags: LayoutExplicitFlags::default(),
            scrollbar_width: ScrollbarWidth::Auto,
        }
    }
}
