//! Box-model, Flexbox, and CSS Grid layout style types (`LayoutStyle`, `Dimension`, `Edges`, `InsetEdges`).

mod box_primitives;
mod style_methods;
use crate::grid::{GridAutoFlow, GridLinePair, GridTrackList};
pub use box_primitives::{CornerRadii, Dimension, Edges, InsetEdges, ScrollbarWidth};

/// CSS `display` layout mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DisplayMode {
    /// Flexbox container (`display: flex`).
    #[default]
    Flex,
    /// Inline-level Flexbox container (`display: inline-flex`).
    InlineFlex,
    /// CSS Grid container (`display: grid`).
    Grid,
    /// Inline-level CSS Grid container (`display: inline-grid`).
    InlineGrid,
    /// Block container (`display: block`).
    Block,
    /// Inline flow element (`display: inline`).
    Inline,
    /// Inline-block flow item (`display: inline-block`).
    InlineBlock,
    /// Box-less container whose children participate directly in its parent layout (`display: contents`).
    Contents,
    /// Excluded from layout and hit-testing (`display: none`).
    None,
}

impl DisplayMode {
    /// Returns `true` for Flexbox containers (`flex` or `inline-flex`).
    #[inline]
    pub const fn is_flex(self) -> bool {
        matches!(self, Self::Flex | Self::InlineFlex)
    }

    /// Returns `true` for CSS Grid containers (`grid` or `inline-grid`).
    #[inline]
    pub const fn is_grid(self) -> bool {
        matches!(self, Self::Grid | Self::InlineGrid)
    }

    /// Blockifies inline-level display modes per CSS Display 3 §2.7 / Flexbox §4 / Grid §6.1 / CSS 2.1 §9.7.
    #[inline]
    pub const fn blockified(self) -> Self {
        match self {
            Self::Inline | Self::InlineBlock => Self::Block,
            Self::InlineFlex => Self::Flex,
            Self::InlineGrid => Self::Grid,
            other => other,
        }
    }
}

/// CSS `flex-direction` main axis orientation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FlexDirection {
    /// Horizontal main axis (`flex-direction: row`).
    #[default]
    Row,
    /// Vertical main axis (`flex-direction: column`).
    Column,
}

/// CSS `justify-content` main-axis distribution.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum JustifyContent {
    /// Pack items toward main-axis start.
    #[default]
    FlexStart,
    /// Pack items around main-axis center.
    Center,
    /// Pack items toward main-axis end.
    FlexEnd,
    /// Distribute items evenly with outer items flush against edges.
    SpaceBetween,
    /// Distribute items with equal half-size space on outer ends.
    SpaceAround,
    /// Distribute items with equal space between every pair and outer ends.
    SpaceEvenly,
}

/// CSS `align-items` cross-axis alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AlignItems {
    /// Stretch items to fill cross-axis container size.
    #[default]
    Stretch,
    /// Align items at cross-axis start.
    FlexStart,
    /// Align items at cross-axis center.
    Center,
    /// Align items at cross-axis end.
    FlexEnd,
    /// Align items along their text baseline.
    Baseline,
}

/// CSS `box-sizing` sizing box model (`border-box` vs `content-box`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BoxSizing {
    /// Specified `width`/`height` includes padding and border (`border-box`).
    #[default]
    BorderBox,
    /// Specified `width`/`height` applies only to the content box (`content-box`).
    ContentBox,
}

/// CSS `position` scheme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PositionMode {
    /// Unpositioned normal-flow box (`position: static`).
    #[default]
    Static,
    /// Positioned normal-flow box (`position: relative`).
    Relative,
    /// Out-of-flow inset-positioned box (`position: absolute`).
    Absolute,
    /// Viewport-anchored out-of-flow box (`position: fixed`).
    Fixed,
    /// Scroll-clamped sticky flow box (`position: sticky`).
    Sticky,
}

impl PositionMode {
    /// Returns `true` when this node establishes a CSS positioned box (`position != static`).
    #[inline]
    pub const fn is_positioned(self) -> bool {
        !matches!(self, Self::Static)
    }

    /// Returns `true` when this box is removed from normal flow (`absolute` or `fixed`).
    #[inline]
    pub const fn is_out_of_flow(self) -> bool {
        matches!(self, Self::Absolute | Self::Fixed)
    }
}

/// CSS `overflow` clipping and scroll mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum OverflowMode {
    /// Content overflows unclipped (`overflow: visible`).
    #[default]
    Visible,
    /// Content clipped to box bounds (`overflow: hidden`).
    Hidden,
    /// Scrollable overflow container (`overflow: scroll | auto`).
    Scroll,
}

/// CSS `content-visibility` layout and paint skipping mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ContentVisibility {
    /// Normal layout and painting (`content-visibility: visible`).
    #[default]
    Visible,
    /// Skips child layout and subtree shaping while offscreen (`content-visibility: auto`).
    Auto,
    /// Skips child layout and content painting regardless of viewport (`content-visibility: hidden`).
    Hidden,
}

/// Single axis sizing constraint for CSS `contain-intrinsic-size` / `width` / `height`.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum ContainIntrinsicAxis {
    /// No intrinsic placeholder dimension (`none`).
    #[default]
    None,
    /// Fixed fallback dimension in logical pixels (`<length>`).
    Length(f32),
    /// Remember last rendered dimension when available, else fallback to `<length>` (`auto <length>`).
    AutoLength(f32),
}

impl ContainIntrinsicAxis {
    /// Resolves fallback content dimension when `content-visibility` skips child layout.
    #[inline]
    #[must_use]
    pub fn resolve_skip_extent(self, remembered: Option<f32>) -> Option<f32> {
        match self {
            Self::None => None,
            Self::Length(px) => px.is_finite().then(|| px.max(0.0)),
            Self::AutoLength(px) => {
                let raw = remembered.filter(|v| v.is_finite()).unwrap_or(px);
                raw.is_finite().then(|| raw.max(0.0))
            }
        }
    }

    /// Returns `true` when `auto` size remembering is enabled on this axis.
    #[inline]
    #[must_use]
    pub const fn remembers_last_size(self) -> bool {
        matches!(self, Self::AutoLength(_))
    }
}

/// 2D CSS `contain-intrinsic-size` configuration applied when `content-visibility` skips children.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct ContainIntrinsicSize {
    pub width: ContainIntrinsicAxis,
    pub height: ContainIntrinsicAxis,
}

impl ContainIntrinsicSize {
    /// Resolves `(width, height)` fallback content extents given optional remembered size.
    #[inline]
    #[must_use]
    pub fn resolve_skip_size(self, remembered: Option<(f32, f32)>) -> (Option<f32>, Option<f32>) {
        (
            self.width.resolve_skip_extent(remembered.map(|r| r.0)),
            self.height.resolve_skip_extent(remembered.map(|r| r.1)),
        )
    }

    /// Returns `true` if either axis remembers last rendered dimensions (`auto <length>`).
    #[inline]
    #[must_use]
    pub const fn remembers_last_size(self) -> bool {
        self.width.remembers_last_size() || self.height.remembers_last_size()
    }
}

/// Compact 1-byte bitfield tracking explicit CSS declarations that override defaults.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayoutExplicitFlags(u8);

impl LayoutExplicitFlags {
    const DISPLAY_EXPLICIT_FLEX: u8 = 1 << 0;
    const FLEX_DIRECTION_EXPLICIT: u8 = 1 << 1;
    const PADDING_EXPLICIT: u8 = 1 << 2;

    #[inline]
    pub const fn display_explicit_flex(self) -> bool {
        (self.0 & Self::DISPLAY_EXPLICIT_FLEX) != 0
    }

    #[inline]
    pub const fn set_display_explicit_flex(&mut self, value: bool) {
        self.set_bit(Self::DISPLAY_EXPLICIT_FLEX, value);
    }

    #[inline]
    pub const fn flex_direction_explicit(self) -> bool {
        (self.0 & Self::FLEX_DIRECTION_EXPLICIT) != 0
    }

    #[inline]
    pub const fn set_flex_direction_explicit(&mut self, value: bool) {
        self.set_bit(Self::FLEX_DIRECTION_EXPLICIT, value);
    }

    #[inline]
    pub const fn padding_explicit(self) -> bool {
        (self.0 & Self::PADDING_EXPLICIT) != 0
    }

    #[inline]
    pub const fn set_padding_explicit(&mut self, value: bool) {
        self.set_bit(Self::PADDING_EXPLICIT, value);
    }

    #[inline]
    const fn set_bit(&mut self, bit: u8, value: bool) {
        if value {
            self.0 |= bit;
        } else {
            self.0 &= !bit;
        }
    }
}

/// Layout-triggering style properties mapped directly to Taffy's layout tree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutStyle {
    /// Box `display` mode.
    pub display: DisplayMode,
    /// Box `position` mode.
    pub position: PositionMode,
    /// Box `overflow` mode (shorthand fallback for horizontal and vertical axes).
    pub overflow: OverflowMode,
    /// Optional explicit horizontal overflow (`overflow-x`).
    pub overflow_x: Option<OverflowMode>,
    /// Optional explicit vertical overflow (`overflow-y`).
    pub overflow_y: Option<OverflowMode>,
    /// Flexbox main axis.
    pub flex_direction: FlexDirection,
    /// Whether flex items wrap onto multiple lines (`flex-wrap: wrap`).
    pub flex_wrap: bool,
    /// Flexbox main-axis alignment.
    pub justify_content: JustifyContent,
    /// Flexbox cross-axis alignment.
    pub align_items: AlignItems,
    /// Preferred width.
    pub width: Dimension,
    /// Preferred height.
    pub height: Dimension,
    /// Minimum width constraint.
    pub min_width: Dimension,
    /// Minimum height constraint.
    pub min_height: Dimension,
    /// Maximum width constraint.
    pub max_width: Dimension,
    /// Maximum height constraint.
    pub max_height: Dimension,
    /// Outer margin edges.
    pub margin: Edges,
    /// Inner padding edges.
    pub padding: Edges,
    /// Uniform border thickness in logical pixels (authored value before `border_style_mask`).
    pub border_width: f32,
    /// Optional per-side border thicknesses (`top`, `right`, `bottom`, `left`).
    pub border_edges: Option<Edges>,
    /// Per-side W3C `border-*-style` active mask (`bit 0=top, 1=right, 2=bottom, 3=left`; initial `0` = `none`).
    pub border_style_mask: u8,
    /// Uniform row/column gap in logical pixels.
    pub gap: f32,
    /// Optional explicit vertical gap (`row-gap`).
    pub row_gap: Option<f32>,
    /// Optional explicit horizontal gap (`column-gap`).
    pub column_gap: Option<f32>,
    /// Optional box `aspect-ratio` (`width / height`).
    pub aspect_ratio: Option<f32>,
    /// Flex grow factor.
    pub flex_grow: f32,
    /// Flex shrink factor.
    pub flex_shrink: f32,
    /// Initial main size of a flex item (`flex-basis`).
    pub flex_basis: Dimension,
    /// Cross-axis self alignment override (`align-self`).
    pub align_self: Option<AlignItems>,
    /// Default inline-axis alignment for Grid children (`justify-items`).
    pub justify_items: Option<AlignItems>,
    /// Inline-axis self alignment override for Grid items (`justify-self`).
    pub justify_self: Option<AlignItems>,
    /// CSS `box-sizing` model (`BorderBox` or `ContentBox`).
    pub box_sizing: BoxSizing,
    /// Optional non-pixel margin edges (`auto` or `%`); `None` when pure px in `margin`.
    pub margin_dims: Option<InsetEdges>,
    /// Optional non-pixel padding edges (`%`); `None` when pure px in `padding`.
    pub padding_dims: Option<InsetEdges>,
    /// Out-of-flow inset offsets.
    pub inset: InsetEdges,
    /// Fallback column count for `repeat(N, 1fr)` when `grid_template_columns` is empty.
    pub grid_columns: u16,
    /// Explicit CSS Grid column tracks (`grid-template-columns`).
    pub grid_template_columns: GridTrackList,
    /// Explicit CSS Grid row tracks (`grid-template-rows`).
    pub grid_template_rows: GridTrackList,
    /// Auto-placement flow mode (`grid-auto-flow`).
    pub grid_auto_flow: GridAutoFlow,
    /// Explicit Grid column line/span placement (`grid-column`).
    pub grid_column: GridLinePair,
    /// Explicit Grid row line/span placement (`grid-row`).
    pub grid_row: GridLinePair,
    /// Stacking order index for sibling overlap resolution (`z-index`).
    pub z_index: i32,
    /// Whether an integer `z-index` (rather than `auto`) was explicitly declared.
    pub has_z_index: bool,
    /// Compact explicit-declaration flags (`display: flex`, `flex-direction`, `padding`).
    pub explicit_flags: LayoutExplicitFlags,
    /// CSS Scrollbars Level 1 `scrollbar-width` (`auto | thin | none`).
    pub scrollbar_width: ScrollbarWidth,
}
