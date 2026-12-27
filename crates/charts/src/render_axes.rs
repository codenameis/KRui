//! Data Layer background, gridlines, multi-pane axes, reference lines/zones, and event pins.

use crate::ids::{LineDash, PaneId, ScaleKind};
use crate::pane::{ChartSpec, ComputedChartLayout, PaneRects};
use crate::scale::generate_ticks;
use crate::style::ReferenceZone;
use crate::theme::ChartTheme;
use krui_ui_types::{BatchRect, BatchSegment, CanvasContext2D};

/// Draws chart stage surface, plot backgrounds, gridlines, axis ticks, and reference zones.
pub fn render_axes_and_zones(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    layout: &ComputedChartLayout,
    theme: &ChartTheme,
    is_non_cartesian: bool,
) {
    let w = layout.canvas_size.width;
    let h = layout.canvas_size.height;
    ctx.fill_rect(0.0, 0.0, w, h, theme.surface.background);
    if is_non_cartesian {
        return;
    }

    let mut bg_rects = Vec::with_capacity(layout.panes.len());
    for pane in &layout.panes {
        bg_rects.push(BatchRect {
            x: pane.plot.x,
            y: pane.plot.y,
            w: pane.plot.width,
            h: pane.plot.height,
            color: theme.surface.plot_background,
        });
    }
    ctx.fill_rects_batch(bg_rects);

    // Reference zones (behind gridlines & series)
    let mut zone_rects = Vec::with_capacity(spec.reference_zones.len());
    for rz in &spec.reference_zones {
        emit_reference_zone(layout, rz, &mut zone_rects);
    }
    ctx.fill_rects_batch(zone_rects);

    // Subtle interior gridlines + pane outlines
    let x_ticks = generate_ticks(layout.x_domain, ScaleKind::Linear, 6);
    let mut grid_segs = Vec::new();
    for pane in &layout.panes {
        emit_pane_grid_and_borders(pane, layout, &x_ticks, theme, &mut grid_segs);
    }
    stroke_dashed_segments(ctx, &grid_segs, 1.0, &[3.0, 3.0]);

    // Numeric & category labels
    draw_x_tick_labels(ctx, spec, layout, &x_ticks, theme);
    for pane in &layout.panes {
        draw_pane_labels(ctx, spec, layout, pane, theme);
    }
}

/// Renders foreground `ReferenceLine`s and `EventMarker` pins over plotted data series.
pub fn render_foreground_annotations(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    layout: &ComputedChartLayout,
    theme: &ChartTheme,
) {
    let mut used_label_ys: Vec<(PaneId, f32)> = Vec::new();
    for rl in &spec.reference_lines {
        draw_reference_line(ctx, layout, rl, theme, &mut used_label_ys);
    }
    for em in &spec.event_markers {
        draw_event_marker(ctx, layout, em, theme);
    }
}

fn emit_reference_zone(
    layout: &ComputedChartLayout,
    rz: &ReferenceZone,
    rects: &mut Vec<BatchRect>,
) {
    let Some((pane, ax)) = layout.pane_axis(rz.pane, rz.y_axis) else {
        return;
    };
    let p0 = rz
        .y_max
        .map_or(ax.y_range.end, |v| ax.scale.to_px(v, ax.y_range));
    let p1 = rz
        .y_min
        .map_or(ax.y_range.start, |v| ax.scale.to_px(v, ax.y_range));
    if layout.orientation.is_horizontal() {
        let x0 = p0.min(p1).clamp(pane.plot.x, pane.plot.x + pane.plot.width);
        let x1 = p0.max(p1).clamp(pane.plot.x, pane.plot.x + pane.plot.width);
        if x1 > x0 + 0.5 {
            rects.push(BatchRect {
                x: x0,
                y: pane.plot.y,
                w: x1 - x0,
                h: pane.plot.height,
                color: rz.fill,
            });
        }
        return;
    }
    let y0 = p0
        .min(p1)
        .clamp(pane.plot.y, pane.plot.y + pane.plot.height);
    let y1 = p0
        .max(p1)
        .clamp(pane.plot.y, pane.plot.y + pane.plot.height);
    if y1 > y0 + 0.5 {
        rects.push(BatchRect {
            x: pane.plot.x,
            y: y0,
            w: pane.plot.width,
            h: y1 - y0,
            color: rz.fill,
        });
    }
}

fn emit_pane_grid_and_borders(
    pane: &PaneRects,
    layout: &ComputedChartLayout,
    x_ticks: &[f64],
    theme: &ChartTheme,
    segments: &mut Vec<BatchSegment>,
) {
    let p = pane.plot;
    let horiz = layout.orientation.is_horizontal();
    let x_range = layout.domain_range_for_pane(pane);
    if let Some(primary) = pane.axes.first() {
        let y_ticks = generate_ticks(primary.domain, primary.scale_kind, 5);
        for &yv in &y_ticks {
            let coord = primary.scale.to_px(yv, primary.y_range);
            if horiz && coord >= p.x + 2.0 && coord <= p.x + p.width - 2.0 {
                segments.push(BatchSegment {
                    x1: coord,
                    y1: p.y,
                    x2: coord,
                    y2: p.y + p.height,
                    color: theme.axis.grid,
                });
            } else if !horiz && coord >= p.y + 2.0 && coord <= p.y + p.height - 2.0 {
                segments.push(BatchSegment {
                    x1: p.x,
                    y1: coord,
                    x2: p.x + p.width,
                    y2: coord,
                    color: theme.axis.grid,
                });
            }
        }
    }
    for &xv in x_ticks {
        let coord = layout.x_scale.to_px(xv, x_range);
        if horiz && coord >= p.y + 2.0 && coord <= p.y + p.height - 2.0 {
            segments.push(BatchSegment {
                x1: p.x,
                y1: coord,
                x2: p.x + p.width,
                y2: coord,
                color: theme.axis.grid,
            });
        } else if !horiz && coord >= p.x + 2.0 && coord <= p.x + p.width - 2.0 {
            segments.push(BatchSegment {
                x1: coord,
                y1: p.y,
                x2: coord,
                y2: p.y + p.height,
                color: theme.axis.grid,
            });
        }
    }
    // Crisp pane border lines
    segments.push(BatchSegment {
        x1: p.x,
        y1: p.y + p.height,
        x2: p.x + p.width,
        y2: p.y + p.height,
        color: theme.surface.pane_border,
    });
}

mod labels;
use self::labels::{draw_event_marker, draw_pane_labels, draw_reference_line, draw_x_tick_labels};

/// Applies a chart [`LineDash`] onto [`CanvasContext2D`].
pub fn apply_line_dash(ctx: &mut CanvasContext2D, dash: LineDash) {
    match dash {
        LineDash::Solid => ctx.set_line_dash(&[]),
        LineDash::Dashed => ctx.set_line_dash(&[6.0, 4.0]),
        LineDash::Dotted => ctx.set_line_dash(&[2.0, 3.0]),
        LineDash::Custom(pat) => ctx.set_line_dash(&pat),
    }
}

/// Strokes dashed segments as individual polylines because `StrokeSegmentsBatch` ignores dashes.
pub(crate) fn stroke_dashed_segments(
    ctx: &mut CanvasContext2D,
    segs: &[BatchSegment],
    width: f32,
    pat: &[f32],
) {
    if segs.is_empty() {
        return;
    }
    ctx.set_line_dash(pat);
    for s in segs {
        ctx.stroke_polyline(
            vec![[s.x1, s.y1], [s.x2, s.y2]],
            width,
            krui_ui_types::CanvasStrokePaint::Solid(s.color),
        );
    }
    ctx.set_line_dash(&[]);
}
