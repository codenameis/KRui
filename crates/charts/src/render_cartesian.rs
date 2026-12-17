//! Cartesian `Line`, `Area`, `Band`, `Scatter`, and density-aware `PointMarker` rendering.

use crate::data::{BandColumns, SeriesData, XyColumns};
use crate::decimate::{
    decimate_xy_to_scratch, expand_monotone_cubic, expand_step_after, visible_index_range,
};
use crate::ids::{CurveKind, MarkerFill, MarkerShape, MarkerVisibility, StrokeColor};
use crate::pane::{
    ChartSpec, ComputedChartLayout, PaneRects, PlotRenderTarget, ResolvedAxisLayout,
};
use crate::render_axes::apply_line_dash;
use crate::scratch::RenderScratch;
use crate::style::{
    AreaStyle, BandStyle, LineStyle, PointMarker, ScatterStyle, SeriesSpec, SeriesStyle,
};
use crate::theme::ChartTheme;
use krui_style::Color;
use krui_ui_types::{
    apply_color_alpha, BatchMarker, CanvasContext2D, CanvasGradient, CanvasLineCap, CanvasLineJoin,
    CanvasStrokePaint,
};

/// Draws all visible `Line`, `Area`, `Band`, and `Scatter` series onto the Data Layer canvas.
pub fn render_cartesian_lines_and_bands(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    dataset: &crate::data::ChartDataset,
    layout: &ComputedChartLayout,
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
) {
    for s in &spec.series {
        if !s.visibility.is_visible() {
            continue;
        }
        let Some((pane, ax)) = layout.pane_axis(s.pane, s.y_axis) else {
            continue;
        };
        let Some(data) = dataset.get(s.id) else {
            continue;
        };
        match (&s.style, data) {
            (SeriesStyle::Band(style), SeriesData::Band(cols)) => {
                draw_band_series(ctx, cols, style, layout, (pane, ax), scratch);
            }
            (SeriesStyle::Area(style), SeriesData::Xy(cols)) => {
                draw_area_series(ctx, s, cols, style, layout, (pane, ax), theme, scratch);
            }
            (SeriesStyle::Line(style), SeriesData::Xy(cols)) => {
                draw_line_series(ctx, s, cols, style, layout, (pane, ax), theme, scratch);
            }
            (SeriesStyle::Scatter(style), SeriesData::Xy(cols)) => {
                draw_scatter_series(
                    ctx,
                    cols,
                    style,
                    PlotRenderTarget {
                        layout,
                        pane,
                        axis: ax,
                    },
                    theme,
                    scratch,
                );
            }
            _ => {}
        }
    }
}

/// Resolves a [`StrokeColor`] to a renderer [`CanvasStrokePaint`].
pub fn resolve_stroke_paint(
    sc: &StrokeColor,
    palette_idx: usize,
    pane: &PaneRects,
    ax: &ResolvedAxisLayout,
    theme: &ChartTheme,
) -> (CanvasStrokePaint, Color) {
    match sc {
        StrokeColor::ThemePalette(idx) => {
            let c = theme.series_color(*idx);
            (CanvasStrokePaint::Solid(c), c)
        }
        StrokeColor::Solid(c) => (CanvasStrokePaint::Solid(*c), *c),
        StrokeColor::Gradient(g) => (
            CanvasStrokePaint::Gradient(g.clone()),
            theme.series_color(palette_idx),
        ),
        StrokeColor::Threshold {
            baseline,
            above,
            below,
        } => {
            let y_top = pane.plot.y;
            let y_bot = pane.plot.y + pane.plot.height.max(1.0);
            let y_split = ax.scale.to_px(*baseline, ax.y_range);
            let t = ((y_split - y_top) / (y_bot - y_top)).clamp(0.001, 0.998);
            let grad = CanvasGradient::linear(pane.plot.x, y_top, pane.plot.x, y_bot)
                .with_stop(0.0, *above)
                .with_stop(t, *above)
                .with_stop((t + 0.0005).min(0.9995), *below)
                .with_stop(1.0, *below);
            (CanvasStrokePaint::Gradient(grad), *above)
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal series renderer preserves zero-alloc scratch borrows"
)]
fn draw_line_series(
    ctx: &mut CanvasContext2D,
    spec: &SeriesSpec,
    cols: &XyColumns,
    style: &LineStyle,
    layout: &ComputedChartLayout,
    (pane, ax): (&PaneRects, &ResolvedAxisLayout),
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
) {
    let vis = visible_index_range(&cols.x, layout.x_domain.min, layout.x_domain.max);
    if vis.is_empty() {
        return;
    }
    decimate_xy_to_scratch(
        &cols.x,
        &cols.y,
        vis,
        (layout.x_scale, layout.x_range),
        (ax.scale, ax.y_range),
        scratch,
    );
    let horiz = layout.orientation.is_horizontal();
    if horiz {
        for p in &mut scratch.points {
            *p = [p[1], p[0]];
        }
    }
    let (paint, base_col) = resolve_stroke_paint(&style.color, spec.palette_index, pane, ax, theme);
    apply_line_dash(ctx, style.dash);
    ctx.set_line_cap(CanvasLineCap::Round);
    ctx.set_line_join(CanvasLineJoin::Round);
    let runs: Vec<(usize, usize)> = scratch.poly_runs.clone();
    for (s_i, e_i) in runs {
        let raw = &scratch.points[s_i..e_i];
        if raw.len() < 2 {
            continue;
        }
        let curve = if horiz {
            CurveKind::Linear
        } else {
            style.curve
        };
        let pts = build_curve_points(raw, curve, &mut scratch.aux_points);
        ctx.stroke_polyline(pts, style.width.max(0.5), paint.clone());
    }
    ctx.set_line_dash(&[]);
    emit_line_point_markers(ctx, &style.marker, base_col, pane, theme, scratch);
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal area renderer preserves zero-alloc scratch borrows"
)]
fn draw_area_series(
    ctx: &mut CanvasContext2D,
    spec: &SeriesSpec,
    cols: &XyColumns,
    style: &AreaStyle,
    layout: &ComputedChartLayout,
    (pane, ax): (&PaneRects, &ResolvedAxisLayout),
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
) {
    let vis = visible_index_range(&cols.x, layout.x_domain.min, layout.x_domain.max);
    if vis.is_empty() {
        return;
    }
    decimate_xy_to_scratch(
        &cols.x,
        &cols.y,
        vis,
        (layout.x_scale, layout.x_range),
        (ax.scale, ax.y_range),
        scratch,
    );
    let horiz = layout.orientation.is_horizontal();
    if horiz {
        for p in &mut scratch.points {
            *p = [p[1], p[0]];
        }
    }
    let (paint, base_col) = resolve_stroke_paint(&style.color, spec.palette_index, pane, ax, theme);
    let base_coord = if horiz {
        ax.scale
            .to_px(style.baseline, ax.y_range)
            .clamp(pane.plot.x, pane.plot.x + pane.plot.width)
    } else {
        ax.scale
            .to_px(style.baseline, ax.y_range)
            .clamp(pane.plot.y, pane.plot.y + pane.plot.height)
    };
    let runs: Vec<(usize, usize)> = scratch.poly_runs.clone();
    for (s_i, e_i) in runs {
        let raw = &scratch.points[s_i..e_i];
        if raw.len() < 2 {
            continue;
        }
        let curve = if horiz {
            CurveKind::Linear
        } else {
            style.curve
        };
        let pts = build_curve_points(raw, curve, &mut scratch.aux_points);
        fill_area_run(ctx, &pts, horiz, base_coord, base_col, style.fill_alpha);
        if style.stroke_width > 0.0 {
            apply_line_dash(ctx, style.dash);
            ctx.set_line_cap(CanvasLineCap::Round);
            ctx.set_line_join(CanvasLineJoin::Round);
            ctx.stroke_polyline(pts, style.stroke_width, paint.clone());
            ctx.set_line_dash(&[]);
        }
    }
    emit_line_point_markers(ctx, &style.marker, base_col, pane, theme, scratch);
}

fn fill_area_run(
    ctx: &mut CanvasContext2D,
    pts: &[[f32; 2]],
    horiz: bool,
    base_coord: f32,
    base_col: Color,
    fill_alpha: f32,
) {
    let top_col = apply_color_alpha(base_col, fill_alpha.clamp(0.02, 0.95));
    let bot_col = apply_color_alpha(base_col, 0.03);
    ctx.begin_path();
    if horiz {
        let max_x = pts.iter().map(|p| p[0]).fold(base_coord, f32::max);
        ctx.move_to(base_coord, pts[0][1]);
        for p in pts {
            ctx.line_to(p[0], p[1]);
        }
        if let Some(last) = pts.last() {
            ctx.line_to(base_coord, last[1]);
        }
        ctx.close_path();
        let grad = CanvasGradient::linear(max_x, 0.0, base_coord.min(max_x - 2.0), 0.0)
            .with_stop(0.0, top_col)
            .with_stop(1.0, bot_col);
        ctx.fill_path_gradient(grad);
    } else {
        let top_y = pts.iter().map(|p| p[1]).fold(base_coord, f32::min);
        ctx.move_to(pts[0][0], base_coord);
        for p in pts {
            ctx.line_to(p[0], p[1]);
        }
        if let Some(last) = pts.last() {
            ctx.line_to(last[0], base_coord);
        }
        ctx.close_path();
        let grad = CanvasGradient::linear(0.0, top_y, 0.0, base_coord.max(top_y + 2.0))
            .with_stop(0.0, top_col)
            .with_stop(1.0, bot_col);
        ctx.fill_path_gradient(grad);
    }
}

fn build_curve_points(
    raw: &[[f32; 2]],
    curve: CurveKind,
    aux: &mut Vec<[f32; 2]>,
) -> Vec<[f32; 2]> {
    match curve {
        CurveKind::Linear => raw.to_vec(),
        CurveKind::StepAfter => {
            expand_step_after(raw, aux);
            aux.clone()
        }
        CurveKind::MonotoneCubic => {
            expand_monotone_cubic(raw, aux);
            aux.clone()
        }
    }
}

fn draw_band_series(
    ctx: &mut CanvasContext2D,
    cols: &BandColumns,
    style: &BandStyle,
    layout: &ComputedChartLayout,
    (pane, ax): (&PaneRects, &ResolvedAxisLayout),
    scratch: &mut RenderScratch,
) {
    let vis = visible_index_range(&cols.x, layout.x_domain.min, layout.x_domain.max);
    if vis.len() < 2 {
        return;
    }
    scratch.points.clear();
    scratch.lower_points.clear();
    let step = (vis.len() / (pane.plot.width.max(100.0) as usize)).max(1);
    for i in vis.step_by(step) {
        let (x, up, lo) = (cols.x[i], cols.upper[i], cols.lower[i]);
        if x.is_finite() && up.is_finite() && lo.is_finite() {
            let px = layout.x_scale.to_px(x, layout.x_range);
            scratch.points.push([px, ax.scale.to_px(up, ax.y_range)]);
            scratch
                .lower_points
                .push([px, ax.scale.to_px(lo, ax.y_range)]);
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

fn draw_scatter_series(
    ctx: &mut CanvasContext2D,
    cols: &XyColumns,
    style: &ScatterStyle,
    target: PlotRenderTarget<'_>,
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
) {
    let PlotRenderTarget {
        layout,
        pane,
        axis: ax,
    } = target;
    let Some(shape) = style.marker.shape.to_canvas_shape() else {
        return;
    };
    let vis = visible_index_range(&cols.x, layout.x_domain.min, layout.x_domain.max);
    scratch.markers.clear();
    let (fill, stroke) = resolve_marker_colors(&style.marker, style.color, theme);
    for i in vis {
        let (x, y) = (cols.x[i], cols.y[i]);
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        let dom_px = layout.x_scale.to_px(x, layout.x_range);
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
            scratch.markers.push(BatchMarker {
                x: px,
                y: py,
                radius: style.marker.radius.max(2.0),
                fill,
                stroke,
                stroke_width: style.marker.stroke_width,
            });
        }
    }
    ctx.draw_markers_batch(shape, std::mem::take(&mut scratch.markers));
}

fn emit_line_point_markers(
    ctx: &mut CanvasContext2D,
    marker: &PointMarker,
    series_color: Color,
    pane: &PaneRects,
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
    scratch.markers.clear();
    let plot_left = pane.plot.x;
    let plot_right = pane.plot.x + pane.plot.width;
    let plot_top = pane.plot.y;
    let plot_bot = pane.plot.y + pane.plot.height;

    match marker.visibility {
        MarkerVisibility::Always => {
            for &p in &scratch.points {
                if p[0] >= plot_left && p[0] <= plot_right && p[1] >= plot_top && p[1] <= plot_bot {
                    scratch.markers.push(BatchMarker {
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
                    scratch.markers.push(BatchMarker {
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
            collect_extrema_markers(marker, (fill, stroke), pane, scratch);
        }
        MarkerVisibility::HoverOnly => {}
    }
    ctx.draw_markers_batch(canvas_shape, std::mem::take(&mut scratch.markers));
}

fn collect_extrema_markers(
    marker: &PointMarker,
    (fill, stroke): (Color, Color),
    pane: &PaneRects,
    scratch: &mut RenderScratch,
) {
    let pts = &scratch.points;
    if pts.len() < 3 {
        return;
    }
    let plot_left = pane.plot.x;
    let plot_right = pane.plot.x + pane.plot.width;
    let plot_top = pane.plot.y;
    let plot_bot = pane.plot.y + pane.plot.height;
    let mut last_x = f32::NEG_INFINITY;
    for i in 1..(pts.len() - 1) {
        let (y0, y1, y2) = (pts[i - 1][1], pts[i][1], pts[i + 1][1]);
        let is_ext = (y1 <= y0 && y1 < y2) || (y1 >= y0 && y1 > y2);
        let p = pts[i];
        if is_ext
            && (p[0] - last_x) >= 16.0
            && p[0] >= plot_left
            && p[0] <= plot_right
            && p[1] >= plot_top
            && p[1] <= plot_bot
        {
            last_x = p[0];
            scratch.markers.push(BatchMarker {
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
