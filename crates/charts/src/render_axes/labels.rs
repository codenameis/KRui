//! Axis tick labels, pane titles, reference line badges, and event marker rendering.

use super::apply_line_dash;
use crate::ids::{AxisSide, MarkerShape, PaneId, ScaleKind};
use crate::pane::{ChartSpec, ComputedChartLayout, PaneRects, ResolvedAxisLayout};
use crate::scale::{
    format_tick_value, format_tick_value_with_suffix, generate_ticks, nice_tick_step,
};
use crate::style::{EventMarker, ReferenceLine};
use crate::theme::ChartTheme;
use krui_ui_types::{BatchMarker, CanvasContext2D, CanvasStrokePaint, CanvasTextAlign};

pub(super) fn draw_x_tick_labels(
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
                    [px, label_y],
                    (theme.axis.font_size, 500),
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
                [px, label_y],
                (theme.axis.font_size, 500),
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
                    [px, label_y],
                    (theme.axis.font_size, 500),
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
            let txt = format_tick_value_with_suffix(xv, step, ax.scale_kind, ax.value_suffix);
            ctx.draw_text_styled(
                &txt,
                [px, label_y],
                (theme.axis.font_size, 500),
                theme.axis.label,
                CanvasTextAlign::Center,
            );
        }
    }
}

pub(super) fn draw_pane_labels(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    layout: &ComputedChartLayout,
    pane: &PaneRects,
    theme: &ChartTheme,
) {
    if !pane.title.is_empty() {
        ctx.draw_text_styled(
            &pane.title,
            [pane.plot.x + 8.0, pane.plot.y + 6.0],
            (theme.axis.font_size, 600),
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
    let x_range = layout.domain_range_for_pane(pane);
    if !spec.x_categories.is_empty() {
        let step = ((layout.x_domain.span() / 8.0).ceil() as usize).max(1);
        for (i, label) in spec.x_categories.iter().enumerate().step_by(step) {
            let py = layout.x_scale.to_px(i as f64, x_range);
            if py >= pane.plot.y + 4.0 && py <= pane.plot.y + pane.plot.height - 4.0 {
                ctx.draw_text_styled(
                    label,
                    [tx, py - theme.axis.font_size * 0.55],
                    (theme.axis.font_size, 500),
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
        let py = layout.x_scale.to_px(yv, x_range);
        if py >= pane.plot.y + 4.0 && py <= pane.plot.y + pane.plot.height - 8.0 {
            let txt = format_tick_value(yv, step, ScaleKind::Linear);
            ctx.draw_text_styled(
                &txt,
                [tx, py - theme.axis.font_size * 0.55],
                (theme.axis.font_size, 500),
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
                    [tx, py - theme.axis.font_size * 0.55],
                    (theme.axis.font_size, 500),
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
            let txt = format_tick_value_with_suffix(yv, step, ax.scale_kind, ax.value_suffix);
            ctx.draw_text_styled(
                &txt,
                [tx, py - theme.axis.font_size * 0.55],
                (theme.axis.font_size, 500),
                theme.axis.label,
                align,
            );
        }
    }
}

fn draw_reference_badge(
    ctx: &mut CanvasContext2D,
    rect: krui_style::LayoutRect,
    label: &str,
    (text_pos, align): ([f32; 2], CanvasTextAlign),
    (color, theme): (krui_style::Color, &ChartTheme),
) {
    let bg = krui_ui_types::apply_color_alpha(theme.surface.plot_background, 0.88);
    ctx.fill_round_rect(rect, 3.0, bg);
    ctx.draw_text_styled(label, text_pos, (9.5, 600), color, align);
}

pub(super) fn draw_reference_line(
    ctx: &mut CanvasContext2D,
    layout: &ComputedChartLayout,
    rl: &ReferenceLine,
    theme: &ChartTheme,
    used_label_ys: &mut Vec<(PaneId, f32)>,
) {
    let Some((pane, ax)) = layout.pane_axis(rl.pane, rl.y_axis) else {
        return;
    };
    if layout.orientation.is_horizontal() {
        let px = ax.scale.to_px(rl.value, ax.y_range);
        if !px.is_finite() || !(pane.plot.x..=pane.plot.x + pane.plot.width).contains(&px) {
            return;
        }
        apply_line_dash(ctx, rl.dash);
        ctx.stroke_polyline(
            vec![[px, pane.plot.y], [px, pane.plot.y + pane.plot.height]],
            rl.width.max(1.0),
            CanvasStrokePaint::Solid(rl.color),
        );
        ctx.set_line_dash(&[]);
        if !rl.label.is_empty() {
            let pw = (rl.label.chars().count() as f32 * 5.8 + 8.0).max(26.0);
            let bx = (px - pw * 0.5).clamp(pane.plot.x, pane.plot.x + pane.plot.width - pw);
            draw_reference_badge(
                ctx,
                krui_style::LayoutRect {
                    x: bx,
                    y: pane.plot.y + 2.0,
                    width: pw,
                    height: 13.0,
                },
                &rl.label,
                ([bx + pw * 0.5, pane.plot.y + 3.0], CanvasTextAlign::Center),
                (rl.color, theme),
            );
        }
        return;
    }
    let py = ax.scale.to_px(rl.value, ax.y_range);
    if !py.is_finite() || !(pane.plot.y..=pane.plot.y + pane.plot.height).contains(&py) {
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
            draw_reference_badge(
                ctx,
                krui_style::LayoutRect {
                    x: px,
                    y: label_y - 1.0,
                    width: pw,
                    height: 13.0,
                },
                &rl.label,
                (
                    [pane.plot.x + pane.plot.width - 5.0, label_y],
                    CanvasTextAlign::Right,
                ),
                (rl.color, theme),
            );
        }
    }
}

pub(super) fn draw_event_marker(
    ctx: &mut CanvasContext2D,
    layout: &ComputedChartLayout,
    em: &EventMarker,
    theme: &ChartTheme,
) {
    let Some((pane, ax)) = layout.pane_axis(em.pane, em.y_axis) else {
        return;
    };
    if !(em.x.is_finite() && em.y.is_finite())
        || !(layout.x_domain.min()..=layout.x_domain.max()).contains(&em.x)
    {
        return;
    }
    let dom_px = layout
        .x_scale
        .to_px(em.x, layout.domain_range_for_pane(pane));
    let val_px = ax.scale.to_px(em.y, ax.y_range);
    let (px, py) = if layout.orientation.is_horizontal() {
        (val_px, dom_px)
    } else {
        (dom_px, val_px)
    };
    if !(px.is_finite()
        && py.is_finite()
        && (pane.plot.x..=pane.plot.x + pane.plot.width).contains(&px)
        && (pane.plot.y..=pane.plot.y + pane.plot.height).contains(&py))
    {
        return;
    }
    let shape = em
        .shape
        .to_canvas_shape()
        .unwrap_or(MarkerShape::Diamond.to_canvas_shape().unwrap_or_default());
    let markers = vec![BatchMarker {
        x: px,
        y: py,
        radius: 5.5,
        fill: em.color,
        stroke: theme.surface.background,
        stroke_width: 1.5,
    }];
    ctx.draw_markers_batch(shape, markers);
    if !em.label.is_empty() {
        ctx.draw_text_styled(
            &em.label,
            [px, (py - 16.0).max(pane.plot.y + 2.0)],
            (10.0, 700),
            em.color,
            CanvasTextAlign::Center,
        );
    }
}
