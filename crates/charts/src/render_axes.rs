//! Data Layer background, gridlines, multi-pane axes, reference lines/zones, and event pins.

use crate::ids::{AxisSide, LineDash, MarkerShape, PaneId, ScaleKind};
use crate::pane::{ChartSpec, ComputedChartLayout, PaneRects, ResolvedAxisLayout};
use crate::scale::{format_tick_value, generate_ticks, nice_tick_step};
use crate::scratch::RenderScratch;
use crate::style::{EventMarker, ReferenceLine, ReferenceZone};
use crate::theme::ChartTheme;
use krui_ui_types::{
    BatchMarker, BatchRect, BatchSegment, CanvasContext2D, CanvasStrokePaint, CanvasTextAlign,
};

/// Draws chart stage surface, plot backgrounds, gridlines, axis ticks, and reference zones.
pub fn render_axes_and_zones(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    layout: &ComputedChartLayout,
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
    is_non_cartesian: bool,
) {
    let w = layout.canvas_size.width;
    let h = layout.canvas_size.height;
    ctx.fill_rect(0.0, 0.0, w, h, theme.surface.background);
    if is_non_cartesian {
        return;
    }

    scratch.rects.clear();
    scratch.segments.clear();

    for pane in &layout.panes {
        scratch.rects.push(BatchRect {
            x: pane.plot.x,
            y: pane.plot.y,
            w: pane.plot.width,
            h: pane.plot.height,
            color: theme.surface.plot_background,
        });
    }
    ctx.fill_rects_batch(std::mem::take(&mut scratch.rects));

    // Reference zones (behind gridlines & series)
    for rz in &spec.reference_zones {
        emit_reference_zone(layout, rz, scratch);
    }
    ctx.fill_rects_batch(std::mem::take(&mut scratch.rects));

    // Subtle interior gridlines + pane outlines
    let x_ticks = generate_ticks(layout.x_domain, ScaleKind::Linear, 6);
    for pane in &layout.panes {
        emit_pane_grid_and_borders(pane, layout, &x_ticks, theme, scratch);
    }
    ctx.set_line_dash(&[3.0, 3.0]);
    ctx.stroke_segments_batch(std::mem::take(&mut scratch.segments), 1.0);
    ctx.set_line_dash(&[]);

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
    scratch: &mut RenderScratch,
) {
    let mut used_label_ys: Vec<(PaneId, f32)> = Vec::new();
    for rl in &spec.reference_lines {
        draw_reference_line(ctx, layout, rl, theme, &mut used_label_ys);
    }
    for em in &spec.event_markers {
        draw_event_marker(ctx, layout, em, theme, scratch);
    }
}

fn emit_reference_zone(
    layout: &ComputedChartLayout,
    rz: &ReferenceZone,
    scratch: &mut RenderScratch,
) {
    let Some((pane, ax)) = layout.pane_axis(rz.pane, rz.y_axis) else {
        return;
    };
    let top_v = rz
        .y_max
        .map_or(ax.y_range.end, |v| ax.scale.to_px(v, ax.y_range));
    let bot_v = rz
        .y_min
        .map_or(ax.y_range.start, |v| ax.scale.to_px(v, ax.y_range));
    let y0 = top_v
        .min(bot_v)
        .clamp(pane.plot.y, pane.plot.y + pane.plot.height);
    let y1 = top_v
        .max(bot_v)
        .clamp(pane.plot.y, pane.plot.y + pane.plot.height);
    if y1 > y0 + 0.5 {
        scratch.rects.push(BatchRect {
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
    scratch: &mut RenderScratch,
) {
    let p = pane.plot;
    let horiz = layout.orientation.is_horizontal();
    if let Some(primary) = pane.axes.first() {
        let y_ticks = generate_ticks(primary.domain, primary.scale_kind, 5);
        for &yv in &y_ticks {
            let coord = primary.scale.to_px(yv, primary.y_range);
            if horiz && coord >= p.x + 2.0 && coord <= p.x + p.width - 2.0 {
                scratch.segments.push(BatchSegment {
                    x1: coord,
                    y1: p.y,
                    x2: coord,
                    y2: p.y + p.height,
                    color: theme.axis.grid,
                });
            } else if !horiz && coord >= p.y + 2.0 && coord <= p.y + p.height - 2.0 {
                scratch.segments.push(BatchSegment {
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
        let coord = layout.x_scale.to_px(xv, layout.x_range);
        if horiz && coord >= p.y + 2.0 && coord <= p.y + p.height - 2.0 {
            scratch.segments.push(BatchSegment {
                x1: p.x,
                y1: coord,
                x2: p.x + p.width,
                y2: coord,
                color: theme.axis.grid,
            });
        } else if !horiz && coord >= p.x + 2.0 && coord <= p.x + p.width - 2.0 {
            scratch.segments.push(BatchSegment {
                x1: coord,
                y1: p.y,
                x2: coord,
                y2: p.y + p.height,
                color: theme.axis.grid,
            });
        }
    }
    // Crisp pane border lines
    scratch.segments.push(BatchSegment {
        x1: p.x,
        y1: p.y + p.height,
        x2: p.x + p.width,
        y2: p.y + p.height,
        color: theme.surface.pane_border,
    });
}

fn draw_x_tick_labels(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    layout: &ComputedChartLayout,
    x_ticks: &[f64],
    theme: &ChartTheme,
) {
    let Some(bottom_pane) = layout.panes.last() else {
        return;
    };
    if layout.orientation.is_horizontal() {
        draw_horizontal_bottom_ticks(ctx, spec, bottom_pane, theme);
        return;
    }
    let label_y = bottom_pane.plot.y + bottom_pane.plot.height + 6.0;
    if !spec.x_categories.is_empty() {
        let vis_span = layout.x_domain.span().max(1.0);
        let step = ((vis_span / 8.0).ceil() as usize).max(1);
        for (i, label) in spec.x_categories.iter().enumerate() {
            if i % step != 0 {
                continue;
            }
            let px = layout.x_scale.to_px(i as f64, layout.x_range);
            if px >= bottom_pane.plot.x && px <= bottom_pane.plot.x + bottom_pane.plot.width {
                ctx.draw_text_styled(
                    label,
                    px,
                    label_y,
                    theme.axis.font_size,
                    500,
                    theme.axis.label,
                    CanvasTextAlign::Center,
                );
            }
        }
        return;
    }
    let step = nice_tick_step(layout.x_domain, 6);
    for &xv in x_ticks {
        let px = layout.x_scale.to_px(xv, layout.x_range);
        if px >= bottom_pane.plot.x + 12.0
            && px <= bottom_pane.plot.x + bottom_pane.plot.width - 12.0
        {
            let txt = format_tick_value(xv, step, ScaleKind::Linear);
            ctx.draw_text_styled(
                &txt,
                px,
                label_y,
                theme.axis.font_size,
                500,
                theme.axis.label,
                CanvasTextAlign::Center,
            );
        }
    }
}

fn draw_horizontal_bottom_ticks(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    pane: &PaneRects,
    theme: &ChartTheme,
) {
    let Some(ax) = pane.axes.first() else {
        return;
    };
    let label_y = pane.plot.y + pane.plot.height + 6.0;
    if !spec.y_categories.is_empty() {
        let step = ((spec.y_categories.len() as f32 / 8.0).ceil() as usize).max(1);
        for (i, label) in spec.y_categories.iter().enumerate().step_by(step) {
            let px = ax.scale.to_px(i as f64, ax.y_range);
            if px >= pane.plot.x && px <= pane.plot.x + pane.plot.width {
                ctx.draw_text_styled(
                    label,
                    px,
                    label_y,
                    theme.axis.font_size,
                    500,
                    theme.axis.label,
                    CanvasTextAlign::Center,
                );
            }
        }
        return;
    }
    let ticks = generate_ticks(ax.domain, ax.scale_kind, 5);
    let step = nice_tick_step(ax.domain, 5);
    for &xv in &ticks {
        let px = ax.scale.to_px(xv, ax.y_range);
        if px >= pane.plot.x + 12.0 && px <= pane.plot.x + pane.plot.width - 12.0 {
            let txt = format_tick_value(xv, step, ax.scale_kind);
            ctx.draw_text_styled(
                &txt,
                px,
                label_y,
                theme.axis.font_size,
                500,
                theme.axis.label,
                CanvasTextAlign::Center,
            );
        }
    }
}

fn draw_pane_labels(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    layout: &ComputedChartLayout,
    pane: &PaneRects,
    theme: &ChartTheme,
) {
    if !pane.title.is_empty() {
        ctx.draw_text_styled(
            &pane.title,
            pane.plot.x + 8.0,
            pane.plot.y + 6.0,
            theme.axis.font_size,
            600,
            theme.surface.muted_foreground,
            CanvasTextAlign::Left,
        );
    }
    if layout.orientation.is_horizontal() {
        draw_horizontal_y_labels(ctx, spec, layout, pane, theme);
        return;
    }
    for ax in &pane.axes {
        draw_y_axis_labels(ctx, spec, pane, ax, theme);
    }
}

fn draw_horizontal_y_labels(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    layout: &ComputedChartLayout,
    pane: &PaneRects,
    theme: &ChartTheme,
) {
    let tx = pane.plot.x - 6.0;
    if !spec.x_categories.is_empty() {
        let step = ((layout.x_domain.span() / 8.0).ceil() as usize).max(1);
        for (i, label) in spec.x_categories.iter().enumerate().step_by(step) {
            let py = layout.x_scale.to_px(i as f64, layout.x_range);
            if py >= pane.plot.y + 4.0 && py <= pane.plot.y + pane.plot.height - 4.0 {
                ctx.draw_text_styled(
                    label,
                    tx,
                    py - theme.axis.font_size * 0.55,
                    theme.axis.font_size,
                    500,
                    theme.axis.label,
                    CanvasTextAlign::Right,
                );
            }
        }
        return;
    }
    let ticks = generate_ticks(layout.x_domain, ScaleKind::Linear, 5);
    let step = nice_tick_step(layout.x_domain, 5);
    for &yv in &ticks {
        let py = layout.x_scale.to_px(yv, layout.x_range);
        if py >= pane.plot.y + 4.0 && py <= pane.plot.y + pane.plot.height - 8.0 {
            let txt = format_tick_value(yv, step, ScaleKind::Linear);
            ctx.draw_text_styled(
                &txt,
                tx,
                py - theme.axis.font_size * 0.55,
                theme.axis.font_size,
                500,
                theme.axis.label,
                CanvasTextAlign::Right,
            );
        }
    }
}

fn draw_y_axis_labels(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    pane: &PaneRects,
    ax: &ResolvedAxisLayout,
    theme: &ChartTheme,
) {
    let (tx, align) = match ax.side {
        AxisSide::Left => (pane.plot.x - 6.0, CanvasTextAlign::Right),
        AxisSide::Right => (pane.plot.x + pane.plot.width + 6.0, CanvasTextAlign::Left),
    };
    if !spec.y_categories.is_empty() {
        let step = ((spec.y_categories.len() as f32 / 8.0).ceil() as usize).max(1);
        for (i, label) in spec.y_categories.iter().enumerate().step_by(step) {
            let py = ax.scale.to_px(i as f64, ax.y_range);
            if py >= pane.plot.y + 4.0 && py <= pane.plot.y + pane.plot.height - 4.0 {
                ctx.draw_text_styled(
                    label,
                    tx,
                    py - theme.axis.font_size * 0.55,
                    theme.axis.font_size,
                    500,
                    theme.axis.label,
                    align,
                );
            }
        }
        return;
    }
    let ticks = generate_ticks(ax.domain, ax.scale_kind, 5);
    let step = nice_tick_step(ax.domain, 5);
    for &yv in &ticks {
        let py = ax.scale.to_px(yv, ax.y_range);
        if py >= pane.plot.y + 4.0 && py <= pane.plot.y + pane.plot.height - 8.0 {
            let txt = format_tick_value(yv, step, ax.scale_kind);
            ctx.draw_text_styled(
                &txt,
                tx,
                py - theme.axis.font_size * 0.55,
                theme.axis.font_size,
                500,
                theme.axis.label,
                align,
            );
        }
    }
}

fn draw_reference_line(
    ctx: &mut CanvasContext2D,
    layout: &ComputedChartLayout,
    rl: &ReferenceLine,
    theme: &ChartTheme,
    used_label_ys: &mut Vec<(PaneId, f32)>,
) {
    let Some((pane, ax)) = layout.pane_axis(rl.pane, rl.y_axis) else {
        return;
    };
    let py = ax.scale.to_px(rl.value, ax.y_range);
    if py < pane.plot.y || py > pane.plot.y + pane.plot.height {
        return;
    }
    apply_line_dash(ctx, rl.dash);
    ctx.stroke_polyline(
        vec![[pane.plot.x, py], [pane.plot.x + pane.plot.width, py]],
        rl.width.max(1.0),
        CanvasStrokePaint::Solid(rl.color),
    );
    ctx.set_line_dash(&[]);
    if !rl.label.is_empty() {
        let place_below = py > pane.plot.y + pane.plot.height * 0.65
            && py + 15.0 <= pane.plot.y + pane.plot.height;
        let max_y = (pane.plot.y + pane.plot.height - 13.0).max(pane.plot.y + 3.0);
        let label_y = if place_below {
            (py + 2.0).min(max_y)
        } else {
            (py - 12.0).clamp(pane.plot.y + 3.0, max_y)
        };
        let overlaps = used_label_ys
            .iter()
            .any(|&(pid, prev_y)| pid == rl.pane && (prev_y - label_y).abs() < 15.5);
        if !overlaps {
            used_label_ys.push((rl.pane, label_y));
            let pw = (rl.label.chars().count() as f32 * 5.8 + 8.0).max(26.0);
            let px = pane.plot.x + pane.plot.width - pw - 2.0;
            let bg = krui_ui_types::apply_color_alpha(theme.surface.plot_background, 0.88);
            ctx.fill_round_rect(px, label_y - 1.0, pw, 13.0, 3.0, bg);
            ctx.draw_text_styled(
                &rl.label,
                pane.plot.x + pane.plot.width - 5.0,
                label_y,
                9.5,
                600,
                rl.color,
                CanvasTextAlign::Right,
            );
        }
    }
}

fn draw_event_marker(
    ctx: &mut CanvasContext2D,
    layout: &ComputedChartLayout,
    em: &EventMarker,
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
) {
    let Some((pane, ax)) = layout.pane_axis(em.pane, em.y_axis) else {
        return;
    };
    if em.x < layout.x_domain.min || em.x > layout.x_domain.max {
        return;
    }
    let px = layout.x_scale.to_px(em.x, layout.x_range);
    let py = ax.scale.to_px(em.y, ax.y_range);
    if py < pane.plot.y || py > pane.plot.y + pane.plot.height {
        return;
    }
    let shape = em
        .shape
        .to_canvas_shape()
        .unwrap_or(MarkerShape::Diamond.to_canvas_shape().unwrap_or_default());
    scratch.markers.clear();
    scratch.markers.push(BatchMarker {
        x: px,
        y: py,
        radius: 5.5,
        fill: em.color,
        stroke: theme.surface.background,
        stroke_width: 1.5,
    });
    ctx.draw_markers_batch(shape, std::mem::take(&mut scratch.markers));
    if !em.label.is_empty() {
        ctx.draw_text_styled(
            &em.label,
            px,
            (py - 16.0).max(pane.plot.y + 2.0),
            10.0,
            700,
            em.color,
            CanvasTextAlign::Center,
        );
    }
}

/// Applies a chart [`LineDash`] onto [`CanvasContext2D`].
pub fn apply_line_dash(ctx: &mut CanvasContext2D, dash: LineDash) {
    match dash {
        LineDash::Solid => ctx.set_line_dash(&[]),
        LineDash::Dashed => ctx.set_line_dash(&[6.0, 4.0]),
        LineDash::Dotted => ctx.set_line_dash(&[2.0, 3.0]),
        LineDash::Custom(pat) => ctx.set_line_dash(&pat),
    }
}
