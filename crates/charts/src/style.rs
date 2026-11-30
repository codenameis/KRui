//! Closed series styles, markers, event pins, and reference lines/zones.

use crate::ids::{
    AxisId, BarMode, CandleKind, CurveKind, LineDash, MarkerFill, MarkerShape, MarkerVisibility,
    PaneId, SeriesId, StrokeColor, VisibilityMode,
};
use krui_style::Color;

/// Point-marker styling attached to a [`LineStyle`], [`AreaStyle`], or [`RadarStyle`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointMarker {
    /// Geometric marker shape (`None` omits all markers).
    pub shape: MarkerShape,
    /// Marker radius in logical pixels.
    pub radius: f32,
    /// Interior fill behavior.
    pub fill: MarkerFill,
    /// Outline color (`None` = white/surface ring contrast).
    pub stroke: Option<Color>,
    /// Outline stroke thickness in logical pixels.
    pub stroke_width: f32,
    /// Density visibility rule (`Auto`, `Always`, `HoverOnly`, `ExtremaOnly`).
    pub visibility: MarkerVisibility,
}

impl Default for PointMarker {
    fn default() -> Self {
        Self {
            shape: MarkerShape::None,
            radius: 3.5,
            fill: MarkerFill::InheritSeries,
            stroke: None,
            stroke_width: 1.5,
            visibility: MarkerVisibility::Auto { min_gap_px: 20.0 },
        }
    }
}

/// Line series visual options.
#[derive(Clone, Debug, PartialEq)]
pub struct LineStyle {
    /// Stroke color (palette slot, solid, threshold-split, or gradient).
    pub color: StrokeColor,
    /// Stroke thickness in logical px.
    pub width: f32,
    /// Dash cadence.
    pub dash: LineDash,
    /// Interpolation curve style.
    pub curve: CurveKind,
    /// Point marker decoration.
    pub marker: PointMarker,
    /// LTTB downsampling threshold above which LOD merges points (`0` disables extra LTTB).
    pub lttb_threshold: usize,
}

impl Default for LineStyle {
    fn default() -> Self {
        Self {
            color: StrokeColor::default_palette(),
            width: 2.0,
            dash: LineDash::Solid,
            curve: CurveKind::Linear,
            marker: PointMarker::default(),
            lttb_threshold: 4_000,
        }
    }
}

/// Filled area-under-curve options.
#[derive(Clone, Debug, PartialEq)]
pub struct AreaStyle {
    /// Top stroke color.
    pub color: StrokeColor,
    /// Top stroke width.
    pub stroke_width: f32,
    /// Optional dash cadence.
    pub dash: LineDash,
    /// Interpolation curve kind.
    pub curve: CurveKind,
    /// Baseline Y value (`0.0` by default).
    pub baseline: f64,
    /// Vertical alpha opacity at the curve top (`0.0..=1.0`, fading down toward `baseline`).
    pub fill_alpha: f32,
    /// Optional markers along the top stroke.
    pub marker: PointMarker,
}

impl Default for AreaStyle {
    fn default() -> Self {
        Self {
            color: StrokeColor::default_palette(),
            stroke_width: 2.0,
            dash: LineDash::Solid,
            curve: CurveKind::Linear,
            baseline: 0.0,
            fill_alpha: 0.28,
            marker: PointMarker::default(),
        }
    }
}

/// Categorical or time-bucket bar series styling.
#[derive(Clone, Debug, PartialEq)]
pub struct BarStyle {
    /// Bar fill color (when `color_by_ohlc` is active, directional candle tokens override).
    pub color: StrokeColor,
    /// Bar width ratio relative to category/bucket slot (`0.1..=0.95`).
    pub width_ratio: f32,
    /// Grouping / stacking mode.
    pub mode: BarMode,
    /// Stack group ID for separating multiple independent stacks.
    pub stack_group: u8,
    /// Color bars by directional up/down if an `OhlcColumns` series backs a volume pane (`None` = uniform).
    pub volume_linked_ohlc: Option<SeriesId>,
}

impl Default for BarStyle {
    fn default() -> Self {
        Self {
            color: StrokeColor::default_palette(),
            width_ratio: 0.72,
            mode: BarMode::Single,
            stack_group: 0,
            volume_linked_ohlc: None,
        }
    }
}

/// Shaded `[lower, upper]` envelope band style (e.g., Bollinger Bands).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandStyle {
    /// Interior shaded ribbon color.
    pub fill: Color,
    /// Optional upper/lower stroke border color (`None` = no edge stroke).
    pub stroke: Option<Color>,
    /// Edge stroke thickness.
    pub stroke_width: f32,
}

/// Financial OHLC candlestick styling.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CandleStyleConfig {
    /// Solid, Hollow, or Heikin-Ashi body mode.
    pub kind: CandleKind,
    /// Body width fraction (`0.2..=0.9`) inside each time bucket.
    pub width_ratio: f32,
    /// Wick stroke width in logical px.
    pub wick_width: f32,
}

impl CandleStyleConfig {
    /// Standard trading candlestick defaults (`width_ratio = 0.7`, `wick_width = 1.25`).
    pub const fn standard(kind: CandleKind) -> Self {
        Self {
            kind,
            width_ratio: 0.7,
            wick_width: 1.25,
        }
    }
}

/// Scatter plot styling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScatterStyle {
    /// Base marker shape, radius, and stroke.
    pub marker: PointMarker,
    /// Palette or explicit fill color.
    pub color: Color,
}

/// 2D matrix heatmap styling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeatmapStyle {
    /// Low-end ramp color.
    pub low_color: Color,
    /// Midpoint ramp color.
    pub mid_color: Color,
    /// High-end ramp color.
    pub high_color: Color,
    /// Optional value label visibility inside cells.
    pub show_values: VisibilityMode,
}

/// Pie / Donut chart styling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PieStyle {
    /// Inner cutout ratio (`0.0` = full Pie, `0.55` = Donut).
    pub inner_radius_ratio: f32,
    /// Slice outline gap color (uses plot background if `None`).
    pub border_color: Option<Color>,
    /// Angular padding gap in logical px between wedges.
    pub pad_px: f32,
    /// Optional center summary label in donut hole.
    pub show_center_total: VisibilityMode,
}

impl Default for PieStyle {
    fn default() -> Self {
        Self {
            inner_radius_ratio: 0.56,
            border_color: None,
            pad_px: 1.5,
            show_center_total: VisibilityMode::Visible,
        }
    }
}

/// Radar / Spider series styling.
#[derive(Clone, Debug, PartialEq)]
pub struct RadarStyle {
    /// Polygon outline & fill color.
    pub color: StrokeColor,
    /// Stroke thickness.
    pub width: f32,
    /// Polygon interior fill opacity (`0.0..=1.0`).
    pub fill_alpha: f32,
    /// Vertex markers.
    pub marker: PointMarker,
}

/// Closed polymorphic style variant dispatching each [`SeriesSpec`].
#[derive(Clone, Debug, PartialEq)]
pub enum SeriesStyle {
    /// Continuous or dashed polyline.
    Line(LineStyle),
    /// Filled curve area.
    Area(AreaStyle),
    /// Grouped / stacked / volume bars.
    Bar(BarStyle),
    /// Financial candlesticks (OHLCV volume uses a companion `Bar` or built-in volume pane).
    Candle(CandleStyleConfig),
    /// Shaded upper/lower envelope band.
    Band(BandStyle),
    /// Discrete 2D point cloud.
    Scatter(ScatterStyle),
    /// Categorical grid heatmap.
    Heatmap(HeatmapStyle),
    /// Radial pie/donut chart.
    Pie(PieStyle),
    /// Multi-axis radar polygon.
    Radar(RadarStyle),
}

/// Series metadata attaching data [`SeriesId`] to a target pane, Y axis, and visual style.
#[derive(Clone, Debug, PartialEq)]
pub struct SeriesSpec {
    /// Series data index inside [`crate::ChartDataset`].
    pub id: SeriesId,
    /// Legend & tooltip display title.
    pub name: String,
    /// Owning pane inside [`crate::ChartSpec`].
    pub pane: PaneId,
    /// Bound Y axis inside `pane`.
    pub y_axis: AxisId,
    /// Visibility flag controlled by legend click toggles.
    pub visibility: VisibilityMode,
    /// Palette slot index fallback when [`StrokeColor::ThemePalette`] is not overridden.
    pub palette_index: usize,
    /// Closed series visual configuration.
    pub style: SeriesStyle,
}

/// Horizontal or vertical reference threshold line rendered on a pane.
#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceLine {
    /// Target pane.
    pub pane: PaneId,
    /// Bound Y axis (for horizontal lines).
    pub y_axis: AxisId,
    /// Anchor value in Y domain coordinates.
    pub value: f64,
    /// Short badge label (e.g., `"R1 74,200"`, `"RSI 70"`).
    pub label: String,
    /// Line stroke color.
    pub color: Color,
    /// Stroke thickness in logical px.
    pub width: f32,
    /// Dash pattern.
    pub dash: LineDash,
}

/// Highlighted shaded region (`[y_min..y_max]` or `[x_min..x_max]`) behind plotted series.
#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceZone {
    /// Target pane.
    pub pane: PaneId,
    /// Bound Y axis.
    pub y_axis: AxisId,
    /// Lower data bound (`None` = extend to pane bottom).
    pub y_min: Option<f64>,
    /// Upper data bound (`None` = extend to pane top).
    pub y_max: Option<f64>,
    /// Translucent background fill color.
    pub fill: Color,
    /// Optional descriptive label.
    pub label: String,
}

/// Discrete event pin / earnings / swing pivot badge attached at `(x, y)` on a pane.
#[derive(Clone, Debug, PartialEq)]
pub struct EventMarker {
    /// Target pane.
    pub pane: PaneId,
    /// Bound Y axis.
    pub y_axis: AxisId,
    /// X coordinate on shared viewport domain.
    pub x: f64,
    /// Y coordinate in axis domain.
    pub y: f64,
    /// Pin badge short text (e.g. `"H"`, `"L"`, `"DIV"`).
    pub label: String,
    /// Marker geometric shape.
    pub shape: MarkerShape,
    /// Badge fill color.
    pub color: Color,
}
