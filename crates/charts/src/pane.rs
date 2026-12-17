//! Multi-pane layout, shared X axis, per-pane dual Y axes, and sub-band geometry calculation.

use crate::data::{ChartDataset, SeriesData};
use crate::decimate::visible_index_range;
use crate::ids::{AxisId, AxisSide, ChartOrientation, MinimapMode, PaneId, ScaleKind};
use crate::scale::{Domain, PixelRange, Scale};
use crate::style::{EventMarker, ReferenceLine, ReferenceZone, SeriesSpec, SeriesStyle};
use crate::theme::ChartTheme;
use crate::viewport::{compute_full_x_domain, ViewportState};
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
    /// Registered series specs (referencing [`ChartDataset::series`]).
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

    /// Normalized `[0, 1]` fraction along the domain axis at `cursor`.
    pub fn domain_frac_at(&self, cursor: [f32; 2]) -> f32 {
        let span = self.x_range.span();
        if span.abs() <= 1e-5 {
            return 0.5;
        }
        ((self.domain_px_at(cursor) - self.x_range.start) / span).clamp(0.0, 1.0)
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

/// Computes full multi-pane layout and auto-fitted Y domains for visible X data.
pub fn compute_chart_layout(
    spec: &ChartSpec,
    dataset: &ChartDataset,
    x_domain: Domain,
    size: Size,
    _theme: &ChartTheme,
) -> ComputedChartLayout {
    let norm_x = Domain::normalized(x_domain.min, x_domain.max);
    let zoomed = match spec.minimap {
        MinimapMode::Hidden | MinimapMode::Always => false,
        MinimapMode::AutoWhenZoomed => {
            let full = compute_full_x_domain(&spec.series, dataset, &spec.x_categories);
            full.span() > 1e-9 && norm_x.span() < full.span() * 0.995
        }
    };
    compute_chart_layout_inner(spec, dataset, norm_x, zoomed, size)
}

pub(crate) fn compute_chart_layout_for_viewport(
    spec: &ChartSpec,
    dataset: &ChartDataset,
    vp: &ViewportState,
    size: Size,
) -> ComputedChartLayout {
    let norm_x = Domain::normalized(vp.x_domain.min, vp.x_domain.max);
    compute_chart_layout_inner(spec, dataset, norm_x, vp.is_zoomed(), size)
}

fn compute_chart_layout_inner(
    spec: &ChartSpec,
    dataset: &ChartDataset,
    norm_x: Domain,
    zoomed: bool,
    size: Size,
) -> ComputedChartLayout {
    let w = size.width.max(120.0);
    let h = size.height.max(100.0);
    let show_minimap =
        spec.minimap.is_visible(zoomed) && !spec.orientation.is_horizontal() && h >= 180.0;
    let (left_pad, right_pad, top_pad, mut bottom_pad) = compute_stage_margins(spec);
    if show_minimap {
        bottom_pad += 52.0;
    }
    let pane_gap = 8.0_f32;
    let plot_x = left_pad;
    let plot_w = (w - left_pad - right_pad).max(40.0);
    let avail_h = (h - top_pad - bottom_pad).max(40.0);
    let pane_count = spec.panes.len().max(1);
    let usable_h = (avail_h - pane_gap * (pane_count.saturating_sub(1) as f32)).max(30.0);
    let total_weight: f32 = spec
        .panes
        .iter()
        .map(|p| p.weight.max(0.1))
        .sum::<f32>()
        .max(0.1);
    let first_h = spec
        .panes
        .first()
        .map_or(usable_h, |p| usable_h * (p.weight.max(0.1) / total_weight))
        .max(20.0);
    let x_range = if spec.orientation.is_horizontal() {
        PixelRange {
            start: top_pad,
            end: top_pad + first_h,
        }
    } else {
        PixelRange {
            start: plot_x,
            end: plot_x + plot_w,
        }
    };
    let x_scale = Scale::Linear(norm_x);
    let panes_out = build_pane_rects_list(
        spec,
        dataset,
        norm_x,
        (plot_x, top_pad, plot_w, w),
        (usable_h, total_weight, pane_gap),
    );
    let minimap_rect = show_minimap.then_some(LayoutRect {
        x: plot_x,
        y: h - 50.0,
        width: plot_w,
        height: 44.0,
    });
    ComputedChartLayout {
        canvas_size: Size::new(w, h),
        orientation: spec.orientation,
        x_scale,
        x_range,
        x_domain: norm_x,
        minimap_rect,
        panes: panes_out,
    }
}

fn build_pane_rects_list(
    spec: &ChartSpec,
    dataset: &ChartDataset,
    norm_x: Domain,
    (plot_x, top_pad, plot_w, w): (f32, f32, f32, f32),
    (usable_h, total_weight, pane_gap): (f32, f32, f32),
) -> Vec<PaneRects> {
    let mut panes_out = Vec::with_capacity(spec.panes.len());
    let mut cur_y = top_pad;
    for pane in &spec.panes {
        let ph = usable_h * (pane.weight.max(0.1) / total_weight);
        let plot_rect = LayoutRect {
            x: plot_x,
            y: cur_y,
            width: plot_w,
            height: ph.max(20.0),
        };
        let outer_rect = LayoutRect {
            x: 0.0,
            y: cur_y,
            width: w,
            height: ph.max(20.0),
        };
        let axes = resolve_pane_axes(spec, dataset, pane, norm_x, plot_rect);
        panes_out.push(PaneRects {
            id: pane.id,
            title: pane.title.clone(),
            outer: outer_rect,
            plot: plot_rect,
            axes,
        });
        cur_y += ph + pane_gap;
    }
    panes_out
}

fn compute_stage_margins(spec: &ChartSpec) -> (f32, f32, f32, f32) {
    let horiz = spec.orientation.is_horizontal();
    let has_left = spec
        .panes
        .iter()
        .any(|p| p.y_axes.iter().any(|a| a.side == AxisSide::Left));
    let has_right = spec
        .panes
        .iter()
        .any(|p| p.y_axes.iter().any(|a| a.side == AxisSide::Right));
    let need_cat_left = !spec.y_categories.is_empty() || (horiz && !spec.x_categories.is_empty());
    let left_pad = if need_cat_left {
        86.0
    } else if has_left || horiz {
        56.0
    } else {
        14.0
    };
    let right_pad = if has_right && !horiz { 62.0 } else { 20.0 };
    (left_pad, right_pad, 12.0, if horiz { 28.0 } else { 26.0 })
}

fn resolve_pane_axes(
    spec: &ChartSpec,
    dataset: &ChartDataset,
    pane: &ChartPaneSpec,
    x_domain: Domain,
    plot_rect: LayoutRect,
) -> Vec<ResolvedAxisLayout> {
    pane.y_axes
        .iter()
        .map(|ax| {
            let r0 = ax.height_ratio[0].clamp(0.0, 0.95);
            let r1 = ax.height_ratio[1].clamp(r0 + 0.05, 1.0);
            let y_range = if spec.orientation.is_horizontal() {
                PixelRange {
                    start: plot_rect.x + plot_rect.width * r0,
                    end: plot_rect.x + plot_rect.width * r1,
                }
            } else {
                let bottom_y = plot_rect.y + plot_rect.height * (1.0 - r0);
                let top_y = plot_rect.y + plot_rect.height * (1.0 - r1);
                PixelRange {
                    start: bottom_y,
                    end: top_y,
                }
            };
            let domain = ax
                .fixed_domain
                .unwrap_or_else(|| compute_axis_y_domain(spec, dataset, pane.id, ax, x_domain));
            let scale = Scale::from_kind(ax.scale_kind, domain, ax.percent_anchor);
            ResolvedAxisLayout {
                id: ax.id,
                side: ax.side,
                scale_kind: ax.scale_kind,
                y_range,
                domain,
                scale,
            }
        })
        .collect()
}

fn compute_axis_y_domain(
    spec: &ChartSpec,
    dataset: &ChartDataset,
    pane_id: PaneId,
    ax: &YAxisSpec,
    x_domain: Domain,
) -> Domain {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut include_zero = false;
    let mut stacked_100 = false;
    for s in &spec.series {
        if s.pane != pane_id || s.y_axis != ax.id || !s.visibility.is_visible() {
            continue;
        }
        let Some(data) = dataset.get(s.id) else {
            continue;
        };
        if matches!(
            s.style,
            SeriesStyle::Bar(ref b) if b.mode == crate::ids::BarMode::Stacked100Pct
        ) {
            stacked_100 = true;
        }
        if matches!(s.style, SeriesStyle::Bar(_) | SeriesStyle::Area(_)) {
            include_zero = true;
        }
        accumulate_series_y_bounds(data, &s.style, x_domain, &mut lo, &mut hi);
    }
    if stacked_100 {
        return Domain::normalized(0.0, 100.0);
    }
    for rz in &spec.reference_zones {
        if rz.pane == pane_id && rz.y_axis == ax.id {
            if let Some(ymin) = rz.y_min {
                lo = lo.min(ymin);
                hi = hi.max(ymin);
            }
            if let Some(ymax) = rz.y_max {
                lo = lo.min(ymax);
                hi = hi.max(ymax);
            }
        }
    }
    if !lo.is_finite() || !hi.is_finite() {
        return Domain::normalized(0.0, 100.0);
    }
    if include_zero {
        lo = lo.min(0.0);
        hi = hi.max(0.0);
    }
    let dom = Domain::normalized(lo, hi).padded(0.06);
    if include_zero && lo >= 0.0 {
        Domain::normalized(0.0, dom.max)
    } else {
        dom
    }
}

fn accumulate_series_y_bounds(
    data: &SeriesData,
    style: &SeriesStyle,
    x_domain: Domain,
    lo: &mut f64,
    hi: &mut f64,
) {
    match data {
        SeriesData::Xy(col) => {
            let vis = visible_index_range(&col.x, x_domain.min, x_domain.max);
            if let Some((a, b)) = col.y_bounds_in(vis) {
                *lo = lo.min(a);
                *hi = hi.max(b);
            }
        }
        SeriesData::Ohlc(ohlc) => {
            let vis = visible_index_range(&ohlc.time, x_domain.min, x_domain.max);
            let bounds = match style {
                SeriesStyle::Bar(_) => ohlc.volume_bounds_in(vis),
                _ => ohlc.price_bounds_in(vis),
            };
            if let Some((a, b)) = bounds {
                *lo = lo.min(a);
                *hi = hi.max(b);
            }
        }
        SeriesData::Band(band) => {
            let vis = visible_index_range(&band.x, x_domain.min, x_domain.max);
            if let Some((a, b)) = band.y_bounds_in(vis) {
                *lo = lo.min(a);
                *hi = hi.max(b);
            }
        }
        SeriesData::Heatmap(g) => {
            *lo = lo.min(-0.5);
            *hi = hi.max((g.rows.max(1) as f64) - 0.5);
        }
        SeriesData::Pie(_) | SeriesData::Radar(_) => {}
    }
}
