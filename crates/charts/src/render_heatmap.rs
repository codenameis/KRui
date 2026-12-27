//! Categorical 2D heatmap rendering (`Vertical` and `Horizontal` X↔Y orientations).

use crate::data::HeatmapGrid;
use crate::pane::{ComputedChartLayout, PaneRects, PlotRenderTarget, ResolvedAxisLayout};
use crate::style::HeatmapStyle;
use crate::theme::ChartTheme;
use crate::tooltip::format_scalar_compact;
use krui_style::Color;
use krui_ui_types::{BatchRect, CanvasContext2D, CanvasTextAlign};

/// Draws a color-ramped `HeatmapGrid` with optional cell value labels.
pub(crate) fn draw_heatmap(
    ctx: &mut CanvasContext2D,
    grid: &HeatmapGrid,
    style: &HeatmapStyle,
    target: PlotRenderTarget<'_>,
    theme: &ChartTheme,
) {
    let PlotRenderTarget {
        layout,
        pane,
        axis: ax,
    } = target;
    let (rows, cols) = (grid.rows(), grid.cols());
    if rows == 0 || cols == 0 {
        return;
    }
    let (lo, hi) = heatmap_value_bounds(grid.values());
    let span = (hi - lo).max(1e-9);
    let horiz = layout.orientation.is_horizontal();
    let (cell_w, cell_h) = if horiz {
        (
            (pane.plot.width / rows as f32 - 2.0).max(4.0),
            (pane.plot.height / cols as f32 - 2.0).max(4.0),
        )
    } else {
        (
            (pane.plot.width / cols as f32 - 2.0).max(4.0),
            (pane.plot.height / rows as f32 - 2.0).max(4.0),
        )
    };

    let mut rects = Vec::with_capacity(rows.saturating_mul(cols));
    for r in 0..rows {
        for c in 0..cols {
            let Some(&val) = grid.values().get(r * cols + c) else {
                continue;
            };
            if !val.is_finite() {
                continue;
            }
            let raw_t = (val - lo) / span;
            if !raw_t.is_finite() {
                continue;
            }
            let t = raw_t.clamp(0.0, 1.0) as f32;
            let [cx, cy] = heatmap_cell_center(r, c, layout, pane, ax);
            rects.push(BatchRect {
                x: cx - cell_w * 0.5,
                y: cy - cell_h * 0.5,
                w: cell_w,
                h: cell_h,
                color: lerp3(style.low_color, style.mid_color, style.high_color, t),
            });
        }
    }
    ctx.fill_rects_batch(rects);
    draw_heatmap_cell_labels(
        ctx,
        grid,
        style,
        (layout, pane, ax),
        (cell_w, cell_h),
        theme,
    );
}

fn heatmap_cell_center(
    row: usize,
    col: usize,
    layout: &ComputedChartLayout,
    pane: &PaneRects,
    ax: &ResolvedAxisLayout,
) -> [f32; 2] {
    let x_range = layout.domain_range_for_pane(pane);
    if layout.orientation.is_horizontal() {
        [
            ax.scale.to_px(row as f64, ax.y_range),
            layout.x_scale.to_px(col as f64, x_range),
        ]
    } else {
        [
            layout.x_scale.to_px(col as f64, x_range),
            ax.scale.to_px(row as f64, ax.y_range),
        ]
    }
}

fn draw_heatmap_cell_labels(
    ctx: &mut CanvasContext2D,
    grid: &HeatmapGrid,
    style: &HeatmapStyle,
    (layout, pane, ax): (&ComputedChartLayout, &PaneRects, &ResolvedAxisLayout),
    (cell_w, cell_h): (f32, f32),
    theme: &ChartTheme,
) {
    if !style.show_values.is_visible() || cell_w < 26.0 || cell_h < 16.0 {
        return;
    }
    let (rows, cols) = (grid.rows(), grid.cols());
    for r in 0..rows {
        for c in 0..cols {
            let Some(&val) = grid.values().get(r * cols + c) else {
                continue;
            };
            if !val.is_finite() {
                continue;
            }
            let [cx, cy] = heatmap_cell_center(r, c, layout, pane, ax);
            let txt = format_scalar_compact(val);
            ctx.draw_text_styled(
                &txt,
                [cx, cy - 5.5],
                (10.0, 600),
                theme.surface.foreground,
                CanvasTextAlign::Center,
            );
        }
    }
}

fn heatmap_value_bounds(values: &[f64]) -> (f64, f64) {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for &v in values {
        if v.is_finite() {
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    if !lo.is_finite() || !hi.is_finite() {
        (0.0, 1.0)
    } else {
        (lo, hi)
    }
}

fn lerp3(a: Color, b: Color, c: Color, t: f32) -> Color {
    let (u, v, local) = if t < 0.5 {
        (a, b, t * 2.0)
    } else {
        (b, c, (t - 0.5) * 2.0)
    };
    let mix = |x: u8, y: u8| -> u8 { (x as f32 + (y as f32 - x as f32) * local).round() as u8 };
    Color {
        r: mix(u.r, v.r),
        g: mix(u.g, v.g),
        b: mix(u.b, v.b),
        a: mix(u.a, v.a),
    }
}
