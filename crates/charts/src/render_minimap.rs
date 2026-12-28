//! Overview minimap sparkline, range navigator handles, and scrollbar thumb for 2D charts.

use crate::data::{ChartDataset, SeriesData};
use crate::pane::ChartSpec;
use crate::theme::ChartTheme;
use crate::viewport::ViewportState;
use krui_style::{Color, LayoutRect};
use krui_ui_types::{
    CanvasContext2D, CanvasLineCap, CanvasLineJoin, CanvasStrokePaint, apply_color_alpha,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum MinimapHit {
    ResizeLeft,
    ResizeRight,
    InsideWindow,
    OutsideJump(f64),
}

pub(crate) fn point_in_minimap(cursor: [f32; 2], rect: LayoutRect) -> bool {
    cursor[0] >= rect.x
        && cursor[0] <= rect.x + rect.width
        && cursor[1] >= rect.y
        && cursor[1] <= rect.y + rect.height
}

pub(crate) fn minimap_window_px(vp: &ViewportState, rect: LayoutRect) -> (f32, f32) {
    let full_span = vp.full_x_domain.span().max(1e-9);
    let f0 = ((vp.x_domain.min() - vp.full_x_domain.min()) / full_span).clamp(0.0, 1.0) as f32;
    let f1 = ((vp.x_domain.max() - vp.full_x_domain.min()) / full_span).clamp(0.0, 1.0) as f32;
    let x0 = rect.x + f0 * rect.width;
    let x1 = rect.x + f1 * rect.width;
    let min_w = 18.0_f32.min(rect.width);
    if (x1 - x0) >= min_w {
        (x0, x1)
    } else {
        let cx = ((x0 + x1) * 0.5).clamp(rect.x + min_w * 0.5, rect.x + rect.width - min_w * 0.5);
        (cx - min_w * 0.5, cx + min_w * 0.5)
    }
}

pub(crate) fn hit_test_minimap(
    cursor: [f32; 2],
    vp: &ViewportState,
    rect: LayoutRect,
) -> Option<MinimapHit> {
    if !point_in_minimap(cursor, rect) || rect.width <= 1.0 {
        return None;
    }
    let (sel_x0, sel_x1) = minimap_window_px(vp, rect);
    let handle_r = 8.0_f32;
    if (cursor[0] - sel_x0).abs() <= handle_r {
        Some(MinimapHit::ResizeLeft)
    } else if (cursor[0] - sel_x1).abs() <= handle_r {
        Some(MinimapHit::ResizeRight)
    } else if cursor[0] >= sel_x0 && cursor[0] <= sel_x1 {
        Some(MinimapHit::InsideWindow)
    } else {
        let frac = ((cursor[0] - rect.x) / rect.width).clamp(0.0, 1.0) as f64;
        Some(MinimapHit::OutsideJump(frac))
    }
}

pub(crate) fn render_minimap_navigator(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    dataset: &ChartDataset,
    vp: &ViewportState,
    rect: LayoutRect,
    theme: &ChartTheme,
) {
    let accent = theme.series_color(0);
    let track_bg = apply_color_alpha(theme.surface.pane_border, 0.22);
    ctx.fill_rounded_rect(rect, 6.0, track_bg);
    draw_minimap_sparkline(ctx, spec, dataset, vp, rect, accent);

    let (sel_x0, sel_x1) = minimap_window_px(vp, rect);
    let curtain = apply_color_alpha(theme.surface.background, 0.56);
    let body_h = (rect.height - 9.0).max(16.0);
    if sel_x0 > rect.x + 0.5 {
        ctx.fill_rect(rect.x, rect.y, sel_x0 - rect.x, body_h, curtain);
    }
    if sel_x1 < rect.x + rect.width - 0.5 {
        ctx.fill_rect(
            sel_x1,
            rect.y,
            rect.x + rect.width - sel_x1,
            body_h,
            curtain,
        );
    }

    let sel_w = (sel_x1 - sel_x0).max(2.0);
    ctx.fill_rect(
        sel_x0,
        rect.y,
        sel_w,
        body_h,
        apply_color_alpha(accent, 0.08),
    );
    ctx.fill_rect(sel_x0, rect.y, sel_w, 2.0, accent);
    ctx.stroke_rect(
        LayoutRect {
            x: sel_x0,
            y: rect.y,
            width: sel_w,
            height: body_h,
        },
        1.0,
        apply_color_alpha(accent, 0.65),
    );
    draw_minimap_handles_and_scrollbar(ctx, rect, (sel_x0, sel_x1), theme, accent);
    ctx.stroke_rect(rect, 1.0, theme.surface.pane_border);
}

fn draw_minimap_handles_and_scrollbar(
    ctx: &mut CanvasContext2D,
    rect: LayoutRect,
    (sel_x0, sel_x1): (f32, f32),
    theme: &ChartTheme,
    accent: Color,
) {
    let body_h = (rect.height - 9.0).max(16.0);
    let grip_h = 18.0_f32.min(body_h - 4.0).max(8.0);
    let grip_y = rect.y + (body_h - grip_h) * 0.5;
    for hx in [sel_x0 - 3.0, sel_x1 - 3.0] {
        let clamped_x = hx.clamp(rect.x, rect.x + rect.width - 6.0);
        ctx.fill_rounded_rect(
            LayoutRect {
                x: clamped_x,
                y: grip_y,
                width: 6.0,
                height: grip_h,
            },
            3.0,
            accent,
        );
    }
    let rail_x = rect.x + 2.0;
    let rail_w = (rect.width - 4.0).max(4.0);
    let rail_y = rect.y + rect.height - 6.5;
    ctx.fill_rect(
        rect.x,
        rect.y + body_h,
        rect.width,
        1.0,
        apply_color_alpha(theme.surface.pane_border, 0.45),
    );
    ctx.fill_rounded_rect(
        LayoutRect {
            x: rail_x,
            y: rail_y,
            width: rail_w,
            height: 5.0,
        },
        2.5,
        apply_color_alpha(theme.axis.line, 0.25),
    );
    let thumb_w = (sel_x1 - sel_x0).max(18.0_f32.min(rail_w)).min(rail_w);
    let thumb_x = sel_x0.clamp(rail_x, (rail_x + rail_w - thumb_w).max(rail_x));
    ctx.fill_rounded_rect(
        LayoutRect {
            x: thumb_x,
            y: rail_y,
            width: thumb_w,
            height: 5.0,
        },
        2.5,
        accent,
    );
}

fn primary_minimap_xy<'a>(
    spec: &ChartSpec,
    dataset: &'a ChartDataset,
) -> Option<(&'a [f64], &'a [f64])> {
    for s in &spec.series {
        if !s.visibility.is_visible() {
            continue;
        }
        match dataset.get(s.id) {
            Some(SeriesData::Ohlc(o)) if o.len() >= 2 => return Some((o.time(), o.close())),
            Some(SeriesData::Xy(xy)) if xy.len() >= 2 => return Some((xy.x(), xy.y())),
            Some(SeriesData::Band(b)) if b.len() >= 2 => return Some((b.x(), b.upper())),
            _ => {}
        }
    }
    None
}

fn draw_minimap_sparkline(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    dataset: &ChartDataset,
    vp: &ViewportState,
    rect: LayoutRect,
    accent: Color,
) {
    let Some((xs, ys)) = primary_minimap_xy(spec, dataset) else {
        return;
    };
    let n = xs.len().min(ys.len());
    let mut y_min = f64::INFINITY;
    let mut y_max = f64::NEG_INFINITY;
    let stride = (n / 320).max(1);
    for i in (0..n).step_by(stride) {
        if ys[i].is_finite() {
            y_min = y_min.min(ys[i]);
            y_max = y_max.max(ys[i]);
        }
    }
    if !y_min.is_finite() || !y_max.is_finite() {
        return;
    }
    let x_lo = vp.full_x_domain.min();
    let x_span = vp.full_x_domain.span().max(1e-9);
    let y_span = (y_max - y_min).max(1e-9);
    let plot_x = rect.x + 2.0;
    let plot_w = (rect.width - 4.0).max(4.0);
    let plot_top = rect.y + 4.0;
    let plot_bot = rect.y + (rect.height - 9.0).max(16.0) - 2.0;
    let plot_h = (plot_bot - plot_top).max(4.0);

    let mut pts = Vec::with_capacity((n / stride).min(324) + 2);
    for i in (0..n).step_by(stride) {
        if !xs[i].is_finite() || !ys[i].is_finite() {
            continue;
        }
        let px = plot_x + (((xs[i] - x_lo) / x_span).clamp(0.0, 1.0) as f32) * plot_w;
        let py = plot_bot - (((ys[i] - y_min) / y_span).clamp(0.0, 1.0) as f32) * plot_h;
        pts.push([px, py]);
    }
    if n > 1 && xs[n - 1].is_finite() && ys[n - 1].is_finite() {
        let px = plot_x + (((xs[n - 1] - x_lo) / x_span).clamp(0.0, 1.0) as f32) * plot_w;
        let py = plot_bot - (((ys[n - 1] - y_min) / y_span).clamp(0.0, 1.0) as f32) * plot_h;
        pts.push([px, py]);
    }
    if pts.len() < 2 {
        return;
    }
    ctx.begin_path();
    ctx.move_to(pts[0][0], plot_bot);
    for p in &pts {
        ctx.line_to(p[0], p[1]);
    }
    if let Some(last) = pts.last() {
        ctx.line_to(last[0], plot_bot);
    }
    ctx.close_path();
    ctx.fill_path(apply_color_alpha(accent, 0.16));
    ctx.set_line_cap(CanvasLineCap::Round);
    ctx.set_line_join(CanvasLineJoin::Round);
    ctx.stroke_polyline(
        pts,
        1.25,
        CanvasStrokePaint::Solid(apply_color_alpha(accent, 0.82)),
    );
}
