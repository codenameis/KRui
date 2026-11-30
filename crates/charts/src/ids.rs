//! Lightweight integer slot IDs and semantic domain enums for `krui-charts`.

use krui_style::Color;
use krui_ui_types::{CanvasGradient, CanvasMarkerShape};

/// Handle identifying a vertical sub-pane inside [`crate::ChartSpec`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneId(pub u32);

impl PaneId {
    /// Creates a `PaneId` from a zero-based pane index.
    pub const fn new(index: u32) -> Self {
        Self(index)
    }

    /// Returns the zero-based slice index.
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// Handle identifying a Y axis inside a chart pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AxisId(pub u32);

impl AxisId {
    /// Creates an `AxisId` from a zero-based axis index.
    pub const fn new(index: u32) -> Self {
        Self(index)
    }

    /// Returns the zero-based slice index.
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// Handle identifying a data series inside [`crate::ChartDataset`] and [`crate::ChartSpec`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SeriesId(pub u32);

impl SeriesId {
    /// Creates a `SeriesId` from a zero-based series index.
    pub const fn new(index: u32) -> Self {
        Self(index)
    }

    /// Returns the zero-based slice index.
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// Chart axis orientation (`Vertical` = domain on X / value on Y; `Horizontal` = X↔Y flipped).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ChartOrientation {
    /// Standard upright layout: domain along horizontal X, values along vertical Y.
    #[default]
    Vertical,
    /// Axis-flipped horizontal layout: domain along vertical Y, values along horizontal X.
    Horizontal,
}

impl ChartOrientation {
    /// Toggles between `Vertical` and `Horizontal`.
    pub const fn toggled(self) -> Self {
        match self {
            Self::Vertical => Self::Horizontal,
            Self::Horizontal => Self::Vertical,
        }
    }

    /// Returns `true` when domain and value axes are flipped horizontally.
    pub const fn is_horizontal(self) -> bool {
        matches!(self, Self::Horizontal)
    }
}

/// Which vertical border an Y axis attaches to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AxisSide {
    /// Left plot margin.
    #[default]
    Left,
    /// Right plot margin.
    Right,
}

/// Numeric scale mapping behavior for a chart axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScaleKind {
    /// Uniform linear projection.
    #[default]
    Linear,
    /// Base-10 logarithmic projection for strictly positive domains.
    Log,
    /// Anchor-relative percentage return projection.
    Percent,
}

/// Series or annotation visibility state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VisibilityMode {
    /// Included in auto-fit domain computation, hit testing, and rendering.
    #[default]
    Visible,
    /// Hidden from drawing and auto-fit without removing its slot.
    Hidden,
}

impl VisibilityMode {
    /// Returns `true` when visible.
    pub const fn is_visible(self) -> bool {
        matches!(self, Self::Visible)
    }

    /// Toggles between `Visible` and `Hidden`.
    pub const fn toggled(self) -> Self {
        match self {
            Self::Visible => Self::Hidden,
            Self::Hidden => Self::Visible,
        }
    }
}

/// Hover hit-testing strategy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TooltipTrigger {
    /// Matches all series sharing the nearest X column.
    #[default]
    AxisX,
    /// Matches the closest individual data point in 2D Euclidean pixel distance.
    NearestPoint,
    /// Matches hovered graphical items such as bars, slices, or heatmap cells.
    Item,
}

/// Chrome hover presentation layout mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TooltipMode {
    /// Floating card tracking the cursor inside the chart stage with edge flip.
    Floating,
    /// Fixed docked readout bar above the chart stage (`tabular-nums`).
    Docked,
    /// Displays both the docked summary bar and the floating cursor card.
    #[default]
    Both,
}

/// Market directional color convention for financial candlesticks and deltas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MarketConvention {
    /// Korea / Japan convention: rising close = red, falling close = blue.
    #[default]
    KrJp,
    /// US / Europe convention: rising close = green, falling close = red.
    UsEu,
}

/// Built-in semantic chart theme presets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemePresetKind {
    /// Clean daylight UI theme.
    #[default]
    Light,
    /// Neutral slate dark UI theme.
    Dark,
    /// Pro trading terminal dark theme using KR/JP red-up / blue-down colors.
    TradingDarkKr,
    /// Pro trading terminal dark theme using US/EU green-up / red-down colors.
    TradingDarkUs,
    /// High-clarity white paper print / report theme.
    MinimalPrint,
    /// WCAG AAA high-contrast accessibility theme.
    HighContrast,
}

/// Candlestick body and bar transformation style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CandleKind {
    /// Filled bullish and bearish candle bodies.
    #[default]
    Solid,
    /// Hollow bullish body (close > open) paired with solid bearish body.
    Hollow,
    /// Smoothed Heikin-Ashi candles computed cleanly in-scratch.
    HeikinAshi,
}

/// Grouping and stacking behavior for categorical or X-aligned bar series.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BarMode {
    /// Standalone single bar series.
    #[default]
    Single,
    /// Side-by-side grouped cluster per category / X bucket.
    Grouped,
    /// Vertically stacked positive/negative cumulative bars.
    Stacked,
    /// Normalized 0%..100% cumulative stacked bars.
    Stacked100Pct,
}

/// Interpolation curve shape for line and area series.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CurveKind {
    /// Piecewise straight segments.
    #[default]
    Linear,
    /// Horizontal-then-vertical step transitions.
    StepAfter,
    /// Fritsch-Carlson monotone cubic interpolation preventing overshoot.
    MonotoneCubic,
}

/// Stroke dash cadence for line series and reference lines.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum LineDash {
    /// Continuous unbroken line.
    #[default]
    Solid,
    /// Standard `[6, 4]` dashed stroke.
    Dashed,
    /// Compact `[2, 3]` dotted stroke.
    Dotted,
    /// Explicit `[dash_len, gap_len]` pattern.
    Custom([f32; 2]),
}

/// Stroke paint color specification for lines.
#[derive(Clone, Debug, PartialEq)]
pub enum StrokeColor {
    /// Selects `idx % theme.palette.len()` from the active `ChartTheme`.
    ThemePalette(usize),
    /// Fixed explicit RGBA color.
    Solid(Color),
    /// Single-pass baseline-split stroke color (`>= baseline` vs `< baseline`).
    Threshold {
        /// Horizontal reference baseline value.
        baseline: f64,
        /// Color above or at `baseline`.
        above: Color,
        /// Color below `baseline`.
        below: Color,
    },
    /// Explicit gradient stroke.
    Gradient(CanvasGradient),
}

impl Default for StrokeColor {
    fn default() -> Self {
        Self::default_palette()
    }
}

impl StrokeColor {
    /// Defaults to palette index 0.
    pub const fn default_palette() -> Self {
        Self::ThemePalette(0)
    }
}

/// Point marker shape for line, scatter, and radar vertices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MarkerShape {
    /// Suppress point markers.
    #[default]
    None,
    /// Filled / outlined circle.
    Circle,
    /// Axis-aligned square.
    Square,
    /// Rotated 45-degree diamond.
    Diamond,
    /// Upward triangle.
    TriangleUp,
    /// Downward triangle.
    TriangleDown,
    /// Diagonal X cross.
    Cross,
    /// Axis-aligned + plus.
    Plus,
    /// Hollow circular ring.
    Ring,
}

impl MarkerShape {
    /// Maps into renderer batch marker shape (`None` returns `None`).
    pub const fn to_canvas_shape(self) -> Option<CanvasMarkerShape> {
        match self {
            Self::None => None,
            Self::Circle => Some(CanvasMarkerShape::Circle),
            Self::Square => Some(CanvasMarkerShape::Square),
            Self::Diamond => Some(CanvasMarkerShape::Diamond),
            Self::TriangleUp => Some(CanvasMarkerShape::TriangleUp),
            Self::TriangleDown => Some(CanvasMarkerShape::TriangleDown),
            Self::Cross => Some(CanvasMarkerShape::Cross),
            Self::Plus => Some(CanvasMarkerShape::Plus),
            Self::Ring => Some(CanvasMarkerShape::Ring),
        }
    }
}

/// Interior fill mode for point markers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkerFill {
    /// Explicit RGBA interior color.
    Solid(Color),
    /// Matches the parent series color.
    #[default]
    InheritSeries,
    /// Hollow interior matching chart background color.
    Hollow,
}

/// Point marker density / visibility policy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarkerVisibility {
    /// Automatically draws markers only when adjacent plotted points exceed `min_gap_px`.
    Auto {
        /// Minimum horizontal pixel gap before displaying dense point markers (default ~20px).
        min_gap_px: f32,
    },
    /// Draws markers at every visible point.
    Always,
    /// Draws enlarged halo marker only for the hovered index/point.
    HoverOnly,
    /// Highlights local min/max extrema points automatically.
    ExtremaOnly,
}

impl Default for MarkerVisibility {
    fn default() -> Self {
        Self::Auto { min_gap_px: 20.0 }
    }
}

/// Visibility policy for the interactive 2D overview minimap & range navigator strip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MinimapMode {
    /// Never shows an overview minimap.
    #[default]
    Hidden,
    /// Shows the overview minimap automatically whenever the X domain is zoomed in.
    AutoWhenZoomed,
    /// Always shows the overview minimap below the X axis.
    Always,
}

impl MinimapMode {
    /// Converts a UI option code (`0=Hidden`, `1=AutoWhenZoomed`, `2=Always`) into [`Self`].
    pub const fn from_code(code: i32) -> Self {
        match code {
            1 => Self::AutoWhenZoomed,
            2 => Self::Always,
            _ => Self::Hidden,
        }
    }

    /// Returns `true` when the minimap strip should reserve layout space and render.
    pub const fn is_visible(self, zoomed: bool) -> bool {
        match self {
            Self::Hidden => false,
            Self::AutoWhenZoomed => zoomed,
            Self::Always => true,
        }
    }
}
