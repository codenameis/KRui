//! Transparent Overlay Layer: 60/120fps crosshair, axis badges, and hovered Halo Ring (0 PushClip).

use crate::data::SeriesData;
use crate::pane::{ChartSpec, ComputedChartLayout};
use crate::render_axes::stroke_dashed_segments;
use crate::scale::Scale;
use crate::style::{PieStyle, SeriesStyle};
use crate::theme::ChartTheme;
use crate::tooltip::format_scalar_compact;
use crate::viewport::{HoverHit, InteractionState};
use krui_ui_types::{
    BatchMarker, BatchSegment, CanvasContext2D, CanvasMarkerShape, CanvasStrokePaint,
    CanvasTextAlign, apply_color_alpha,
};
use std::f32::consts::{FRAC_PI_2, TAU};

/// Draws the 60/120fps overlay canvas without allocating a software clip mask (`PushClip = 0`).
pub fn render_overlay_layer(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    dataset: &crate::data::ChartDataset,
    layout: &ComputedChartLayout,
    interaction: &InteractionState,
    theme: &ChartTheme,
) {
    let Some(cursor) = interaction.cursor_px else {
        return;
    };
    let Some(hit) = &interaction.active_hit else {
        return;
    };
    if is_non_cartesian_hover(spec, dataset, hit) {
        if let Some((SeriesStyle::Pie(ps), Some(SeriesData::Pie(slices)))) = spec
            .series
            .iter()
            .find(|s| s.id == hit.series)
            .map(|s| (&s.style, dataset.get(s.id)))
        {
            draw_pie_slice_highlight(ctx, ps, slices, hit, layout.canvas_size, theme);
            return;
        }
        draw_hovered_marker_halo(ctx, spec, hit, theme);
        return;
    }
    if let Some(pane) = layout.pane_at_px(cursor[0], cursor[1]) {
        draw_crosshair_lines(ctx, layout, pane, hit.anchor_px, cursor, theme);
        draw_crosshair_badges(
            ctx,
            spec,
            layout,
            pane,
            CrosshairAnchor { hit, cursor },
            theme,
        );
    }
    draw_hovered_marker_halo(ctx, spec, hit, theme);
}

fn is_non_cartesian_hover(
    spec: &ChartSpec,
    dataset: &crate::data::ChartDataset,
    hit: &HoverHit,
) -> bool {
    spec.series.iter().any(|s| {
        s.id == hit.series
            && matches!(
                (&s.style, dataset.get(s.id)),
                (SeriesStyle::Pie(_), Some(SeriesData::Pie(_)))
                    | (SeriesStyle::Radar(_), Some(SeriesData::Radar(_)))
            )
    })
}

fn draw_pie_slice_highlight(
    ctx: &mut CanvasContext2D,
    style: &PieStyle,
    slices: &[crate::data::PieSlice],
    hit: &HoverHit,
    size: krui_ui_types::Size,
    theme: &ChartTheme,
) {
    let total: f64 = slices
        .iter()
        .map(crate::data::PieSlice::finite_positive_value)
        .sum();
    if !(total.is_finite() && total > 1e-9) || hit.index >= slices.len() {
        return;
    }
    let cx = size.width * 0.5;
    let cy = size.height * 0.5;
    let outer_r = (size.width.min(size.height) * 0.40).max(24.0) + 3.0;
    let gap_rad = (style.pad_px / outer_r.max(1.0)).clamp(0.0, 0.04);
    let mut start = -FRAC_PI_2;
    for (idx, sl) in slices.iter().enumerate() {
        let sweep = ((sl.finite_positive_value() / total) as f32) * TAU;
        if idx == hit.index {
            let a0 = start + gap_rad * 0.5;
            let a1 = (start + sweep - gap_rad * 0.5).max(a0 + 0.01);
            let mut pts = Vec::with_capacity(21);
            for s in 0..=20 {
                let t = a0 + (a1 - a0) * (s as f32 / 20.0);
                pts.push([cx + outer_r * t.cos(), cy + outer_r * t.sin()]);
            }
            let col = sl.color.unwrap_or_else(|| theme.series_color(idx));
            ctx.stroke_polyline(pts, 2.5, CanvasStrokePaint::Solid(col));
            break;
        }
        start += sweep;
    }
}

fn draw_crosshair_lines(
    ctx: &mut CanvasContext2D,
    layout: &ComputedChartLayout,
    active_pane: &crate::pane::PaneRects,
    anchor_px: [f32; 2],
    cursor: [f32; 2],
    theme: &ChartTheme,
) {
    let mut segs = Vec::with_capacity(layout.panes.len() + 1);
    let (v_x, h_y) = if layout.orientation.is_horizontal() {
        (cursor[0], anchor_px[1])
    } else {
        (anchor_px[0], cursor[1])
    };
    for pane in &layout.panes {
        if v_x >= pane.plot.x && v_x <= pane.plot.x + pane.plot.width {
            segs.push(BatchSegment {
                x1: v_x,
                y1: pane.plot.y,
                x2: v_x,
                y2: pane.plot.y + pane.plot.height,
                color: theme.interaction.crosshair,
            });
        }
    }
    if h_y >= active_pane.plot.y && h_y <= active_pane.plot.y + active_pane.plot.height {
        segs.push(BatchSegment {
            x1: active_pane.plot.x,
            y1: h_y,
            x2: active_pane.plot.x + active_pane.plot.width,
            y2: h_y,
            color: theme.interaction.crosshair,
        });
    }
    stroke_dashed_segments(ctx, &segs, 1.0, &[6.0, 4.0]);
}

#[derive(Clone, Copy)]
struct CrosshairAnchor<'a> {
    hit: &'a crate::viewport::HoverHit,
    cursor: [f32; 2],
}

fn clamp_safe(v: f32, lo: f32, hi: f32) -> f32 {
    let a = if lo.is_finite() { lo } else { 0.0 };
    let b = if hi.is_finite() { hi.max(a) } else { a };
    if v.is_finite() { v.clamp(a, b) } else { a }
}

fn draw_crosshair_badges(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    layout: &ComputedChartLayout,
    active_pane: &crate::pane::PaneRects,
    anchor: CrosshairAnchor<'_>,
    theme: &ChartTheme,
) {
    let CrosshairAnchor { hit, cursor } = anchor;
    if layout.orientation.is_horizontal() {
        draw_horizontal_crosshair_badges(ctx, spec, layout, active_pane, anchor, theme);
        return;
    }
    if let Some(bottom) = layout.panes.last() {
        let bx = clamp_safe(
            layout
                .x_scale
                .to_px(hit.x_value, layout.domain_range_for_pane(bottom)),
            bottom.plot.x + 28.0,
            bottom.plot.x + bottom.plot.width - 28.0,
        );
        let by = bottom.plot.y + bottom.plot.height + 2.0;
        let x_txt = format_domain_badge(spec, hit.x_value);
        draw_badge_pill(ctx, (bx - 32.0, by, 64.0), &x_txt, theme);
    }
    if let Some(ax) = active_pane.axes.first() {
        let val = ax.scale.from_px(cursor[1], ax.y_range);
        let y_txt = format_axis_badge(spec, ax.scale, ax.value_suffix, val);
        let by = clamp_safe(
            cursor[1] - 9.0,
            active_pane.plot.y,
            active_pane.plot.y + active_pane.plot.height - 18.0,
        );
        let bx = match ax.side {
            crate::ids::AxisSide::Left => (active_pane.plot.x - 76.0).max(2.0),
            crate::ids::AxisSide::Right => active_pane.plot.x + active_pane.plot.width + 2.0,
        };
        let bw = match ax.side {
            crate::ids::AxisSide::Left if !spec.y_categories.is_empty() => 74.0,
            _ => 56.0,
        };
        draw_badge_pill(ctx, (bx, by, bw), &y_txt, theme);
    }
}

fn draw_horizontal_crosshair_badges(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    layout: &ComputedChartLayout,
    active_pane: &crate::pane::PaneRects,
    anchor: CrosshairAnchor<'_>,
    theme: &ChartTheme,
) {
    let CrosshairAnchor { hit, cursor } = anchor;
    let dom_txt = format_domain_badge(spec, hit.x_value);
    let by = clamp_safe(
        hit.anchor_px[1] - 9.0,
        active_pane.plot.y,
        active_pane.plot.y + active_pane.plot.height - 18.0,
    );
    let bw = (active_pane.plot.x - 4.0).clamp(52.0, 82.0);
    draw_badge_pill(
        ctx,
        ((active_pane.plot.x - bw - 2.0).max(2.0), by, bw),
        &dom_txt,
        theme,
    );

    if let (Some(bottom), Some(ax)) = (layout.panes.last(), active_pane.axes.first()) {
        let val = ax.scale.from_px(cursor[0], ax.y_range);
        let x_txt = format_axis_badge(spec, ax.scale, ax.value_suffix, val);
        let bx = clamp_safe(
            cursor[0],
            bottom.plot.x + 30.0,
            bottom.plot.x + bottom.plot.width - 30.0,
        );
        draw_badge_pill(
            ctx,
            (bx - 32.0, bottom.plot.y + bottom.plot.height + 2.0, 64.0),
            &x_txt,
            theme,
        );
    }
}

fn format_domain_badge(spec: &ChartSpec, x_value: f64) -> String {
    if !x_value.is_finite() {
        return "—".to_string();
    }
    let idx = x_value.round() as isize;
    if idx >= 0
        && let Some(cat) = spec.x_categories.get(idx as usize)
    {
        return cat.clone();
    }
    format_scalar_compact(x_value)
}

fn format_axis_badge(spec: &ChartSpec, scale: Scale, suffix: &str, val: f64) -> String {
    if !val.is_finite() {
        return "—".to_string();
    }
    if !spec.y_categories.is_empty() {
        let idx = val.round() as isize;
        if idx >= 0
            && let Some(cat) = spec.y_categories.get(idx as usize)
        {
            return cat.clone();
        }
    }
    if let Scale::Percent { anchor, .. } = scale {
        let pct = (val / anchor - 1.0) * 100.0;
        return if pct.is_finite() {
            format!("{pct:+.1}%")
        } else {
            "—".to_string()
        };
    }
    if suffix == "%" {
        format!("{val:.1}%")
    } else {
        format_scalar_compact(val)
    }
}

fn draw_badge_pill(
    ctx: &mut CanvasContext2D,
    (bx, by, bw): (f32, f32, f32),
    text: &str,
    theme: &ChartTheme,
) {
    ctx.fill_round_rect(
        krui_style::LayoutRect {
            x: bx,
            y: by,
            width: bw,
            height: 18.0,
        },
        4.0,
        theme.interaction.badge_bg,
    );
    ctx.draw_text_styled(
        text,
        [bx + bw * 0.5, by + 3.0],
        (10.5, 600),
        theme.interaction.badge_fg,
        CanvasTextAlign::Center,
    );
}

fn draw_hovered_marker_halo(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    hit: &crate::viewport::HoverHit,
    theme: &ChartTheme,
) {
    let Some(series) = spec.series.iter().find(|s| s.id == hit.series) else {
        return;
    };
    let (shape, col) = match &series.style {
        SeriesStyle::Line(l) => (
            l.marker
                .shape
                .to_canvas_shape()
                .unwrap_or(CanvasMarkerShape::Circle),
            crate::tooltip::resolve_series_legend_color(series, theme),
        ),
        SeriesStyle::Area(_)
        | SeriesStyle::Scatter(_)
        | SeriesStyle::Radar(_)
        | SeriesStyle::Bar(_) => (
            CanvasMarkerShape::Circle,
            crate::tooltip::resolve_series_legend_color(series, theme),
        ),
        _ => return,
    };
    let halo = apply_color_alpha(col, theme.interaction.halo_alpha.clamp(0.15, 0.4));
    ctx.draw_markers_batch(
        CanvasMarkerShape::Circle,
        vec![BatchMarker {
            x: hit.anchor_px[0],
            y: hit.anchor_px[1],
            radius: 10.5,
            fill: halo,
            stroke: krui_style::Color::TRANSPARENT,
            stroke_width: 0.0,
        }],
    );
    ctx.draw_markers_batch(
        shape,
        vec![BatchMarker {
            x: hit.anchor_px[0],
            y: hit.anchor_px[1],
            radius: 5.0,
            fill: col,
            stroke: theme.surface.background,
            stroke_width: 2.0,
        }],
    );
}
