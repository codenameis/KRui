//! Multi-pane layout, shared X axis, per-pane dual Y axes, and sub-band geometry calculation.

use crate::ids::{AxisId, AxisSide, ChartOrientation, MinimapMode, PaneId, ScaleKind};
use crate::scale::{Domain, PixelRange, Scale};
use crate::style::{EventMarker, ReferenceLine, ReferenceZone, SeriesSpec};
use krui_style::LayoutRect;
use krui_ui_types::Size;

/// Single Y axis definition belonging to one [`ChartPaneSpec`].
#[derive(Clone, Debug, PartialEq)]
pub struct YAxisSpec {
    /// Logical axis ID.
    pub id: AxisId,
    /// Left or right edge placement.
    pub side: AxisSide,
    /// Linear, Log10, or Percent scale projection.
    pub scale_kind: ScaleKind,
    /// Optional fixed `[min, max]` override (auto-fits visible data when `None`).
    pub fixed_domain: Option<Domain>,
    /// Normalized vertical sub-band inside the pane (`0.0 = bottom .. 1.0 = top`).
    pub height_ratio: [f32; 2],
    /// Optional short axis title.
    pub title: String,
    /// Anchor value used by [`ScaleKind::Percent`].
    pub percent_anchor: f64,
    /// Optional unit suffix appended to formatted tick and badge labels (e.g. `"%"`).
    pub value_suffix: &'static str,
}

impl Default for YAxisSpec {
    fn default() -> Self {
        Self {
            id: AxisId::new(0),
            side: AxisSide::Right,
            scale_kind: ScaleKind::Linear,
            fixed_domain: None,
            height_ratio: [0.0, 1.0],
            title: String::new(),
            percent_anchor: 1.0,
            value_suffix: "",
        }
    }
}

/// Vertical sub-pane inside a composite chart sharing a common X viewport and crosshair.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartPaneSpec {
    /// Pane identifier.
    pub id: PaneId,
    /// Optional pane corner label (e.g., `"OHLC + BB"`, `"RSI(14)"`).
    pub title: String,
    /// Relative vertical height weight across panes (e.g., `[0.72, 0.28]`).
    pub weight: f32,
    /// Axis list attached to this pane.
    pub y_axes: Vec<YAxisSpec>,
}

/// Top-level chart layout & composition specification.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartSpec {
    /// Chart header title (shown in UI/summary).
    pub title: String,
    /// Stacked vertical panes sharing X zoom/pan/crosshair.
    pub panes: Vec<ChartPaneSpec>,
    /// Registered series specs (referencing [`crate::ChartDataset::series`]).
    pub series: Vec<SeriesSpec>,
    /// Categorical X-axis labels when X uses discrete integer indices `0..N` (bar/heatmap/line).
    pub x_categories: Vec<String>,
    /// Categorical Y-axis labels for categorical 2D matrices (e.g. `Heatmap`).
    pub y_categories: Vec<String>,
    /// Plot axis orientation (`Vertical` default vs X↔Y `Horizontal`).
    pub orientation: ChartOrientation,
    /// Horizontal reference lines (e.g., Pivot R1/S1, RSI 70/30).
    pub reference_lines: Vec<ReferenceLine>,
    /// Shaded reference zones (e.g., RSI overbought band).
    pub reference_zones: Vec<ReferenceZone>,
    /// Discrete event/swing badges on top of plots.
    pub event_markers: Vec<EventMarker>,
    /// Tooltip trigger rule.
    pub tooltip_trigger: crate::ids::TooltipTrigger,
    /// Floating vs Docked chrome display mode.
    pub tooltip_mode: crate::ids::TooltipMode,
    /// Bottom overview minimap visibility mode (`Hidden`, `AutoWhenZoomed`, or `Always`).
    pub minimap: MinimapMode,
}

impl Default for ChartSpec {
    fn default() -> Self {
        Self {
            title: String::new(),
            panes: vec![ChartPaneSpec {
                id: PaneId::new(0),
                title: String::new(),
                weight: 1.0,
                y_axes: vec![YAxisSpec::default()],
            }],
            series: Vec::new(),
            x_categories: Vec::new(),
            y_categories: Vec::new(),
            orientation: ChartOrientation::Vertical,
            reference_lines: Vec::new(),
            reference_zones: Vec::new(),
            event_markers: Vec::new(),
            tooltip_trigger: crate::ids::TooltipTrigger::AxisX,
            tooltip_mode: crate::ids::TooltipMode::Both,
            minimap: MinimapMode::Hidden,
        }
    }
}

/// Resolved Y axis bounds and projection scale for a single rendered frame.
#[derive(Clone, Copy, Debug)]
pub struct ResolvedAxisLayout {
    /// Spec axis ID.
    pub id: AxisId,
    /// Axis edge side.
    pub side: AxisSide,
    /// Scale kind.
    pub scale_kind: ScaleKind,
    /// Optional custom tick/badge suffix (e.g. `"%"` for normalized linear axes).
    pub value_suffix: &'static str,
    /// Vertical pixel range inside the pane (`start = bottom`, `end = top`).
    pub y_range: PixelRange,
    /// Computed or fixed Y domain.
    pub domain: Domain,
    /// Ready-to-project scale transform.
    pub scale: Scale,
}

/// Computed screen rectangle and axes for a single [`ChartPaneSpec`].
#[derive(Clone, Debug)]
pub struct PaneRects {
    /// Pane ID.
    pub id: PaneId,
    /// Pane title.
    pub title: String,
    /// Full outer box including Y gutters.
    pub outer: LayoutRect,
    /// Clipped interior plot area where series draw.
    pub plot: LayoutRect,
    /// Resolved axes attached to this pane.
    pub axes: Vec<ResolvedAxisLayout>,
}

/// Complete frame layout geometry derived from `ChartSpec`, `ChartDataset`, `x_domain`, and `size`.
#[derive(Clone, Debug)]
pub struct ComputedChartLayout {
    /// Canvas logical size.
    pub canvas_size: Size,
    /// Resolved orientation (`Vertical` or X↔Y `Horizontal`).
    pub orientation: ChartOrientation,
    /// Shared X (or vertical category in `Horizontal`) projection across all cartesian panes.
    pub x_scale: Scale,
    /// Shared domain range in logical pixels (`plot_left..plot_right` or `plot_top..plot_bottom`).
    pub x_range: PixelRange,
    /// Shared X domain.
    pub x_domain: Domain,
    /// Optional interactive overview minimap rectangle positioned below the X axis.
    pub minimap_rect: Option<LayoutRect>,
    /// Per-pane geometry and axis scales.
    pub panes: Vec<PaneRects>,
}

impl ComputedChartLayout {
    /// Returns cursor coordinate along the domain axis (`cursor[0]` in `Vertical`, `cursor[1]` in `Horizontal`).
    pub fn domain_px_at(&self, cursor: [f32; 2]) -> f32 {
        if self.orientation.is_horizontal() {
            cursor[1]
        } else {
            cursor[0]
        }
    }

    /// Normalized `[0, 1]` fraction along the domain axis inside `pane` at `cursor`.
    pub fn domain_frac_for_pane(&self, pane: &PaneRects, cursor: [f32; 2]) -> f32 {
        let range = self.domain_range_for_pane(pane);
        let span = range.span();
        if span.abs() <= 1e-5 {
            return 0.5;
        }
        ((self.domain_px_at(cursor) - range.start) / span).clamp(0.0, 1.0)
    }

    /// Normalized `[0, 1]` fraction along the domain axis at `cursor`.
    pub fn domain_frac_at(&self, cursor: [f32; 2]) -> f32 {
        if let Some(pane) = self.pane_at_px(cursor[0], cursor[1]) {
            return self.domain_frac_for_pane(pane, cursor);
        }
        let span = self.x_range.span();
        if span.abs() <= 1e-5 {
            return 0.5;
        }
        ((self.domain_px_at(cursor) - self.x_range.start) / span).clamp(0.0, 1.0)
    }

    /// Returns the domain pixel range for `pane` (per-pane Y span in `Horizontal` mode).
    pub fn domain_range_for_pane(&self, pane: &PaneRects) -> PixelRange {
        if self.orientation.is_horizontal() {
            PixelRange {
                start: pane.plot.y,
                end: pane.plot.y + pane.plot.height,
            }
        } else {
            self.x_range
        }
    }

    /// Finds resolved geometry for `pane_id`.
    pub fn pane(&self, pane_id: PaneId) -> Option<&PaneRects> {
        self.panes.iter().find(|p| p.id == pane_id)
    }

    /// Finds `(PaneRects, ResolvedAxisLayout)` for `(pane_id, axis_id)`.
    pub fn pane_axis(
        &self,
        pane_id: PaneId,
        axis_id: AxisId,
    ) -> Option<(&PaneRects, &ResolvedAxisLayout)> {
        let pane = self.pane(pane_id)?;
        let ax = pane.axes.iter().find(|a| a.id == axis_id)?;
        Some((pane, ax))
    }

    /// Returns the pane hit by cursor `y`, if inside any plot area.
    pub fn pane_at_px(&self, x: f32, y: f32) -> Option<&PaneRects> {
        self.panes.iter().find(|p| {
            x >= p.plot.x
                && x <= p.plot.x + p.plot.width
                && y >= p.plot.y
                && y <= p.plot.y + p.plot.height
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) struct PlotRenderTarget<'a> {
    pub(crate) layout: &'a ComputedChartLayout,
    pub(crate) pane: &'a PaneRects,
    pub(crate) axis: &'a ResolvedAxisLayout,
}

impl PlotRenderTarget<'_> {
    pub(crate) fn is_horizontal(&self) -> bool {
        self.layout.orientation.is_horizontal()
    }

    pub(crate) fn map_point(&self, dom_px: f32, val_px: f32) -> [f32; 2] {
        if self.is_horizontal() {
            [val_px, dom_px]
        } else {
            [dom_px, val_px]
        }
    }

    pub(crate) fn value_bounds(&self) -> (f32, f32) {
        if self.is_horizontal() {
            (self.pane.plot.x, self.pane.plot.x + self.pane.plot.width)
        } else {
            (self.pane.plot.y, self.pane.plot.y + self.pane.plot.height)
        }
    }
}

mod layout;
pub use self::layout::compute_chart_layout;
pub(crate) use self::layout::compute_chart_layout_for_viewport;
