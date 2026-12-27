//! Band, scatter, and density-aware point marker rendering for cartesian charts.

use crate::data::{BandColumns, XyColumns};
use crate::decimate::visible_index_range_ordered;
use crate::ids::{MarkerFill, MarkerShape, MarkerVisibility};
use crate::pane::{PaneRects, PlotRenderTarget};
use crate::scratch::RenderScratch;
use crate::style::{BandStyle, PointMarker, ScatterStyle};
use crate::theme::ChartTheme;
use krui_style::Color;
use krui_ui_types::{BatchMarker, CanvasContext2D, CanvasStrokePaint};

pub(super) fn draw_band_series(
    ctx: &mut CanvasContext2D,
    cols: &BandColumns,
    style: &BandStyle,
    target: PlotRenderTarget<'_>,
    scratch: &mut RenderScratch,
) {
    let PlotRenderTarget {
        layout,
        pane,
        axis: ax,
    } = target;
    let vis = visible_index_range_ordered(
        cols.x(),
        cols.is_x_sorted_finite(),
        layout.x_domain.min(),
        layout.x_domain.max(),
    );
    if vis.len() < 2 {
        return;
    }
    scratch.points.clear();
    scratch.lower_points.clear();
    let x_range = layout.domain_range_for_pane(pane);
    let dom_span = if target.is_horizontal() {
        pane.plot.height
    } else {
        pane.plot.width
    };
    let step = (vis.len() / (dom_span.max(100.0) as usize)).max(1);
    for i in vis.step_by(step) {
        let (x, up, lo) = (cols.x()[i], cols.upper()[i], cols.lower()[i]);
        if x.is_finite() && up.is_finite() && lo.is_finite() {
            let dom_px = layout.x_scale.to_px(x, x_range);
            scratch
                .points
                .push(target.map_point(dom_px, ax.scale.to_px(up, ax.y_range)));
            scratch
                .lower_points
                .push(target.map_point(dom_px, ax.scale.to_px(lo, ax.y_range)));
        }
    }
    if scratch.points.len() < 2 {
        return;
    }
    ctx.begin_path();
    ctx.move_to(scratch.points[0][0], scratch.points[0][1]);
    for p in &scratch.points[1..] {
        ctx.line_to(p[0], p[1]);
    }
    for p in scratch.lower_points.iter().rev() {
        ctx.line_to(p[0], p[1]);
    }
    ctx.close_path();
    ctx.fill_path(style.fill);
    if let Some(stroke_col) = style.stroke {
        if style.stroke_width > 0.0 {
            ctx.stroke_polyline(
                scratch.points.clone(),
                style.stroke_width,
                CanvasStrokePaint::Solid(stroke_col),
            );
            ctx.stroke_polyline(
                scratch.lower_points.clone(),
                style.stroke_width,
                CanvasStrokePaint::Solid(stroke_col),
            );
        }
    }
}

pub(super) fn draw_scatter_series(
    ctx: &mut CanvasContext2D,
    cols: &XyColumns,
    style: &ScatterStyle,
    target: PlotRenderTarget<'_>,
    theme: &ChartTheme,
    _scratch: &mut RenderScratch,
) {
    let PlotRenderTarget {
        layout,
        pane,
        axis: ax,
    } = target;
    let Some(shape) = style.marker.shape.to_canvas_shape() else {
        return;
    };
    let x_range = layout.domain_range_for_pane(pane);
    let vis = visible_index_range_ordered(
        cols.x(),
        cols.is_x_sorted_finite(),
        layout.x_domain.min(),
        layout.x_domain.max(),
    );
    let mut markers = Vec::with_capacity(vis.len());
    let (fill, stroke) = resolve_marker_colors(&style.marker, style.color, theme);
    for i in vis {
        let (x, y) = (cols.x()[i], cols.y()[i]);
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        let dom_px = layout.x_scale.to_px(x, x_range);
        let val_px = ax.scale.to_px(y, ax.y_range);
        let (px, py) = if layout.orientation.is_horizontal() {
            (val_px, dom_px)
        } else {
            (dom_px, val_px)
        };
        if px >= pane.plot.x
            && px <= pane.plot.x + pane.plot.width
            && py >= pane.plot.y
            && py <= pane.plot.y + pane.plot.height
        {
            markers.push(BatchMarker {
                x: px,
                y: py,
                radius: style.marker.radius.max(2.0),
                fill,
                stroke,
                stroke_width: style.marker.stroke_width,
            });
        }
    }
    ctx.draw_markers_batch(shape, markers);
}

pub(super) fn emit_line_point_markers(
    ctx: &mut CanvasContext2D,
    marker: &PointMarker,
    series_color: Color,
    (pane, horiz): (&PaneRects, bool),
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
) {
    if marker.shape == MarkerShape::None || matches!(marker.visibility, MarkerVisibility::HoverOnly)
    {
        return;
    }
    let Some(canvas_shape) = marker.shape.to_canvas_shape() else {
        return;
    };
    let (fill, stroke) = resolve_marker_colors(marker, series_color, theme);
    let mut markers = Vec::new();
    let plot_left = pane.plot.x;
    let plot_right = pane.plot.x + pane.plot.width;
    let plot_top = pane.plot.y;
    let plot_bot = pane.plot.y + pane.plot.height;

    match marker.visibility {
        MarkerVisibility::Always => {
            for &p in &scratch.points {
                if p[0] >= plot_left && p[0] <= plot_right && p[1] >= plot_top && p[1] <= plot_bot {
                    markers.push(BatchMarker {
                        x: p[0],
                        y: p[1],
                        radius: marker.radius.max(2.0),
                        fill,
                        stroke,
                        stroke_width: marker.stroke_width,
                    });
                }
            }
        }
        MarkerVisibility::Auto { min_gap_px } => {
            let gap = min_gap_px.max(4.0);
            let mut last_p = [f32::NEG_INFINITY, f32::NEG_INFINITY];
            for &p in &scratch.points {
                if (p[0] - last_p[0]).hypot(p[1] - last_p[1]) >= gap
                    && p[0] >= plot_left
                    && p[0] <= plot_right
                    && p[1] >= plot_top
                    && p[1] <= plot_bot
                {
                    last_p = p;
                    markers.push(BatchMarker {
                        x: p[0],
                        y: p[1],
                        radius: marker.radius.max(2.0),
                        fill,
                        stroke,
                        stroke_width: marker.stroke_width,
                    });
                }
            }
        }
        MarkerVisibility::ExtremaOnly => {
            collect_extrema_markers(
                marker,
                (fill, stroke),
                (pane, horiz),
                &scratch.points,
                &mut markers,
            );
        }
        MarkerVisibility::HoverOnly => {}
    }
    ctx.draw_markers_batch(canvas_shape, markers);
}

fn collect_extrema_markers(
    marker: &PointMarker,
    (fill, stroke): (Color, Color),
    (pane, horiz): (&PaneRects, bool),
    pts: &[[f32; 2]],
    markers: &mut Vec<BatchMarker>,
) {
    if pts.len() < 3 {
        return;
    }
    let plot_left = pane.plot.x;
    let plot_right = pane.plot.x + pane.plot.width;
    let plot_top = pane.plot.y;
    let plot_bot = pane.plot.y + pane.plot.height;
    let val_of = |p: [f32; 2]| if horiz { p[0] } else { p[1] };
    let dom_of = |p: [f32; 2]| if horiz { p[1] } else { p[0] };
    let mut last_dom = f32::NEG_INFINITY;
    for i in 1..(pts.len() - 1) {
        let (v0, v1, v2) = (val_of(pts[i - 1]), val_of(pts[i]), val_of(pts[i + 1]));
        let is_ext = (v1 <= v0 && v1 < v2) || (v1 >= v0 && v1 > v2);
        let p = pts[i];
        let dom = dom_of(p);
        if is_ext
            && (dom - last_dom).abs() >= 16.0
            && p[0] >= plot_left
            && p[0] <= plot_right
            && p[1] >= plot_top
            && p[1] <= plot_bot
        {
            last_dom = dom;
            markers.push(BatchMarker {
                x: p[0],
                y: p[1],
                radius: marker.radius.max(2.5),
                fill,
                stroke,
                stroke_width: marker.stroke_width,
            });
        }
    }
}

/// Resolves marker interior & outline colors from [`MarkerFill`] and surface background.
pub fn resolve_marker_colors(
    marker: &PointMarker,
    series_color: Color,
    theme: &ChartTheme,
) -> (Color, Color) {
    let fill = match marker.fill {
        MarkerFill::Solid(c) => c,
        MarkerFill::InheritSeries => series_color,
        MarkerFill::Hollow => theme.surface.plot_background,
    };
    let stroke = marker.stroke.unwrap_or(match marker.fill {
        MarkerFill::Hollow => series_color,
        _ => theme.surface.background,
    });
    (fill, stroke)
}
