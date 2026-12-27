//! Cartesian `Line`, `Area`, `Band`, `Scatter`, and density-aware `PointMarker` rendering.

use crate::data::{SeriesData, XyColumns};
use crate::decimate::{
    decimate_xy_to_scratch, expand_monotone_cubic, expand_step_after, visible_index_range_ordered,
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

pub(crate) fn resolve_stroke_paint_oriented(
    sc: &StrokeColor,
    palette_idx: usize,
    pane: &PaneRects,
    ax: &ResolvedAxisLayout,
    theme: &ChartTheme,
    is_horizontal: bool,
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
            if !baseline.is_finite() {
                return (CanvasStrokePaint::Solid(*above), *above);
            }
            let grad = if is_horizontal {
                let x_left = pane.plot.x;
                let x_right = pane.plot.x + pane.plot.width.max(1.0);
                let x_split = ax.scale.to_px(*baseline, ax.y_range);
                let raw_t = (x_split - x_left) / (x_right - x_left);
                if !raw_t.is_finite() {
                    return (CanvasStrokePaint::Solid(*above), *above);
                }
                let t = raw_t.clamp(0.001, 0.998);
                CanvasGradient::linear(x_left, pane.plot.y, x_right, pane.plot.y)
                    .with_stop(0.0, *below)
                    .with_stop(t, *below)
                    .with_stop((t + 0.0005).min(0.9995), *above)
                    .with_stop(1.0, *above)
            } else {
                let y_top = pane.plot.y;
                let y_bot = pane.plot.y + pane.plot.height.max(1.0);
                let y_split = ax.scale.to_px(*baseline, ax.y_range);
                let raw_t = (y_split - y_top) / (y_bot - y_top);
                if !raw_t.is_finite() {
                    return (CanvasStrokePaint::Solid(*above), *above);
                }
                let t = raw_t.clamp(0.001, 0.998);
                CanvasGradient::linear(pane.plot.x, y_top, pane.plot.x, y_bot)
                    .with_stop(0.0, *above)
                    .with_stop(t, *above)
                    .with_stop((t + 0.0005).min(0.9995), *below)
                    .with_stop(1.0, *below)
            };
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
    let vis = visible_index_range_ordered(
        cols.x(),
        cols.is_x_sorted_finite(),
        layout.x_domain.min(),
        layout.x_domain.max(),
    );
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
    let (paint, base_col) =
        resolve_stroke_paint_oriented(&style.color, spec.palette_index, pane, ax, theme, horiz);
    apply_line_dash(ctx, style.dash);
    ctx.set_line_cap(CanvasLineCap::Round);
    ctx.set_line_join(CanvasLineJoin::Round);
    let RenderScratch {
        points,
        poly_runs,
        aux_points,
        ..
    } = scratch;
    let mut lttb_buf = Vec::new();
    for &(s_i, e_i) in poly_runs.iter() {
        let raw = &points[s_i..e_i];
        if raw.len() < 2 {
            continue;
        }
        let sampled = if style.lttb_threshold > 0 && raw.len() > style.lttb_threshold {
            crate::decimate::decimate_lttb(raw, style.lttb_threshold.max(3), &mut lttb_buf);
            lttb_buf.as_slice()
        } else {
            raw
        };
        let mut pts = build_curve_points(sampled, style.curve, aux_points);
        if horiz {
            for p in &mut pts {
                *p = [p[1], p[0]];
            }
        }
        ctx.stroke_polyline(pts, style.width.max(0.5), paint.clone());
    }
    if horiz {
        for p in &mut points[..] {
            *p = [p[1], p[0]];
        }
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
    let vis = visible_index_range_ordered(
        cols.x(),
        cols.is_x_sorted_finite(),
        layout.x_domain.min(),
        layout.x_domain.max(),
    );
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
    let (paint, base_col) =
        resolve_stroke_paint_oriented(&style.color, spec.palette_index, pane, ax, theme, horiz);
    let safe_base = if style.baseline.is_finite() {
        style.baseline
    } else {
        0.0
    };
    let raw_base_px = ax.scale.to_px(safe_base, ax.y_range);
    let base_px = if raw_base_px.is_finite() {
        raw_base_px
    } else {
        ax.y_range.end
    };
    let base_coord = if horiz {
        base_px.clamp(pane.plot.x, pane.plot.x + pane.plot.width)
    } else {
        base_px.clamp(pane.plot.y, pane.plot.y + pane.plot.height)
    };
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
        let expanded = build_curve_points_ref(raw, style.curve, aux_points);
        let pts_owned;
        let pts = if horiz {
            pts_owned = expanded.iter().map(|p| [p[1], p[0]]).collect::<Vec<_>>();
            pts_owned.as_slice()
        } else {
            expanded
        };
        fill_area_run(ctx, pts, horiz, base_coord, base_col, style.fill_alpha);
        if style.stroke_width > 0.0 {
            apply_line_dash(ctx, style.dash);
            ctx.set_line_cap(CanvasLineCap::Round);
            ctx.set_line_join(CanvasLineJoin::Round);
            ctx.stroke_polyline(pts.to_vec(), style.stroke_width, paint.clone());
            ctx.set_line_dash(&[]);
        }
    }
    if horiz {
        for p in &mut points[..] {
            *p = [p[1], p[0]];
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
        let lo = pts.iter().map(|p| p[0]).fold(base_coord, f32::min);
        let hi = pts.iter().map(|p| p[0]).fold(base_coord, f32::max);
        let far = if (hi - base_coord).abs() >= (base_coord - lo).abs() {
            hi.max(base_coord + 2.0)
        } else {
            lo.min(base_coord - 2.0)
        };
        ctx.move_to(base_coord, pts[0][1]);
        for p in pts {
            ctx.line_to(p[0], p[1]);
        }
        if let Some(last) = pts.last() {
            ctx.line_to(base_coord, last[1]);
        }
        ctx.close_path();
        let grad = CanvasGradient::linear(far, 0.0, base_coord, 0.0)
            .with_stop(0.0, top_col)
            .with_stop(1.0, bot_col);
        ctx.fill_path_gradient(grad);
    } else {
        let lo = pts.iter().map(|p| p[1]).fold(base_coord, f32::min);
        let hi = pts.iter().map(|p| p[1]).fold(base_coord, f32::max);
        let far = if (base_coord - lo).abs() >= (hi - base_coord).abs() {
            lo.min(base_coord - 2.0)
        } else {
            hi.max(base_coord + 2.0)
        };
        ctx.move_to(pts[0][0], base_coord);
        for p in pts {
            ctx.line_to(p[0], p[1]);
        }
        if let Some(last) = pts.last() {
            ctx.line_to(last[0], base_coord);
        }
        ctx.close_path();
        let grad = CanvasGradient::linear(0.0, far, 0.0, base_coord)
            .with_stop(0.0, top_col)
            .with_stop(1.0, bot_col);
        ctx.fill_path_gradient(grad);
    }
}

fn build_curve_points_ref<'a>(
    raw: &'a [[f32; 2]],
    curve: CurveKind,
    aux: &'a mut Vec<[f32; 2]>,
) -> &'a [[f32; 2]] {
    match curve {
        CurveKind::Linear => raw,
        CurveKind::StepAfter => {
            expand_step_after(raw, aux);
            aux.as_slice()
        }
        CurveKind::MonotoneCubic => {
            expand_monotone_cubic(raw, aux);
            aux.as_slice()
        }
    }
}

fn build_curve_points(
    raw: &[[f32; 2]],
    curve: CurveKind,
    aux: &mut Vec<[f32; 2]>,
) -> Vec<[f32; 2]> {
    build_curve_points_ref(raw, curve, aux).to_vec()
}

mod markers_and_bands;
use self::markers_and_bands::{draw_band_series, draw_scatter_series, emit_line_point_markers};
