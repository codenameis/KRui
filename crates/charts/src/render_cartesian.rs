//! Cartesian `Line`, `Area`, `Band`, `Scatter`, and density-aware `PointMarker` rendering.

use crate::data::{SeriesData, XyColumns};
use crate::decimate::{
    decimate_xy_to_scratch, expand_monotone_cubic, expand_step_after, visible_index_range,
};
use crate::ids::{CurveKind, StrokeColor};
use crate::pane::{
    ChartSpec, ComputedChartLayout, PaneRects, PlotRenderTarget, ResolvedAxisLayout,
};
use crate::render_axes::apply_line_dash;
use crate::scratch::RenderScratch;
use crate::style::{AreaStyle, LineStyle, SeriesSpec, SeriesStyle};
use crate::theme::ChartTheme;
use krui_style::Color;
use krui_ui_types::{
    apply_color_alpha, CanvasContext2D, CanvasGradient, CanvasLineCap, CanvasLineJoin,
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
                draw_band_series(
                    ctx,
                    cols,
                    style,
                    PlotRenderTarget {
                        layout,
                        pane,
                        axis: ax,
                    },
                    scratch,
                );
            }
            (SeriesStyle::Area(style), SeriesData::Xy(cols)) => {
                draw_area_series(
                    ctx,
                    s,
                    cols,
                    style,
                    PlotRenderTarget {
                        layout,
                        pane,
                        axis: ax,
                    },
                    (theme, scratch),
                );
            }
            (SeriesStyle::Line(style), SeriesData::Xy(cols)) => {
                draw_line_series(
                    ctx,
                    s,
                    cols,
                    style,
                    PlotRenderTarget {
                        layout,
                        pane,
                        axis: ax,
                    },
                    (theme, scratch),
                );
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

fn draw_line_series(
    ctx: &mut CanvasContext2D,
    spec: &SeriesSpec,
    cols: &XyColumns,
    style: &LineStyle,
    target: PlotRenderTarget<'_>,
    (theme, scratch): (&ChartTheme, &mut RenderScratch),
) {
    let PlotRenderTarget {
        layout,
        pane,
        axis: ax,
    } = target;
    let vis = visible_index_range(cols.x(), layout.x_domain.min, layout.x_domain.max);
    if vis.is_empty() {
        return;
    }
    let x_range = layout.domain_range_for_pane(pane);
    decimate_xy_to_scratch(
        cols.x(),
        cols.y(),
        vis,
        (layout.x_scale, x_range),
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
    let RenderScratch {
        points,
        poly_runs,
        aux_points,
        ..
    } = scratch;
    for &(s_i, e_i) in poly_runs.iter() {
        let raw = &points[s_i..e_i];
        if raw.len() < 2 {
            continue;
        }
        let curve = if horiz {
            CurveKind::Linear
        } else {
            style.curve
        };
        let pts = build_curve_points(raw, curve, aux_points);
        ctx.stroke_polyline(pts, style.width.max(0.5), paint.clone());
    }
    ctx.set_line_dash(&[]);
    emit_line_point_markers(ctx, &style.marker, base_col, (pane, horiz), theme, scratch);
}

fn draw_area_series(
    ctx: &mut CanvasContext2D,
    spec: &SeriesSpec,
    cols: &XyColumns,
    style: &AreaStyle,
    target: PlotRenderTarget<'_>,
    (theme, scratch): (&ChartTheme, &mut RenderScratch),
) {
    let PlotRenderTarget {
        layout,
        pane,
        axis: ax,
    } = target;
    let vis = visible_index_range(cols.x(), layout.x_domain.min, layout.x_domain.max);
    if vis.is_empty() {
        return;
    }
    let x_range = layout.domain_range_for_pane(pane);
    decimate_xy_to_scratch(
        cols.x(),
        cols.y(),
        vis,
        (layout.x_scale, x_range),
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
    emit_line_point_markers(ctx, &style.marker, base_col, (pane, horiz), theme, scratch);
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

mod markers_and_bands;
use self::markers_and_bands::{draw_band_series, draw_scatter_series, emit_line_point_markers};
