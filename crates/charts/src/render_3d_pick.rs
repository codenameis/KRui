//! Pixel-exact Z-buffer 3D picking & SciChart 3-wall XYZ crosshair projection overlay.

use crate::chart3d_model::{Camera3d, Chart3dDataset, Chart3dSpec, Hit3d};
use crate::raster3d::RasterBuffer3d;
use crate::scale::{Domain, nice_tick_step};
use crate::theme::ChartTheme;
use krui_style::Color;
use krui_ui_types::{
    BatchMarker, BatchSegment, CanvasContext2D, CanvasMarkerShape, Size, apply_color_alpha,
};

/// Renders 3D hover XYZ projection drop-lines onto active back walls + point halo ring.
pub fn render_3d_overlay_layer(
    ctx: &mut CanvasContext2D,
    hit: Option<&Hit3d>,
    cam: &Camera3d,
    size: Size,
    theme: &ChartTheme,
) {
    let Some(h) = hit else {
        return;
    };
    let accent = theme.series_color(0);
    let [wx, wy, wz] = h.world_pos;
    let (bx, bz) = cam.back_wall_signs();
    let projections = [[wx, 0.0, wz], [bx, wy, wz], [wx, wy, bz]];
    let mut segs = Vec::with_capacity(3);
    let mut wall_dots = Vec::with_capacity(3);
    let line_col = apply_color_alpha(accent, 0.78);
    for target in projections {
        if let Some((tp, _)) = cam.project(target, size) {
            segs.push(BatchSegment {
                x1: h.screen_px[0],
                y1: h.screen_px[1],
                x2: tp[0],
                y2: tp[1],
                color: line_col,
            });
            wall_dots.push(BatchMarker {
                x: tp[0],
                y: tp[1],
                radius: 3.5,
                fill: accent,
                stroke: theme.surface.background,
                stroke_width: 1.0,
            });
        }
    }
    crate::render_axes::stroke_dashed_segments(ctx, &segs, 1.25, &[6.0, 4.0]);

    wall_dots.push(BatchMarker {
        x: h.screen_px[0],
        y: h.screen_px[1],
        radius: 10.0,
        fill: apply_color_alpha(accent, 0.28),
        stroke: Color::TRANSPARENT,
        stroke_width: 0.0,
    });
    wall_dots.push(BatchMarker {
        x: h.screen_px[0],
        y: h.screen_px[1],
        radius: 4.5,
        fill: accent,
        stroke: theme.surface.background,
        stroke_width: 1.8,
    });
    ctx.draw_markers_batch(CanvasMarkerShape::Circle, wall_dots);
}

/// Exact pixel-level Z-buffered pick lookup against `raster` (`0` = empty space).
pub(crate) fn pick_3d_from_buffer_with_bounds(
    raster: &RasterBuffer3d,
    dataset: &Chart3dDataset,
    y_bounds: (f64, f64),
    cam: &Camera3d,
    size: Size,
    cursor_px: [f32; 2],
) -> Option<Hit3d> {
    let raw_id = raster.pick_at_logical(cursor_px);
    if raw_id == 0 {
        return None;
    }
    let idx = (raw_id - 1) as usize;
    let (v_min, v_max) = y_bounds;
    let span = (v_max - v_min).max(1e-9);
    match dataset {
        Chart3dDataset::Surface(s) => {
            pick_surface_cell(s, idx, (v_min, span), cam, size, cursor_px)
        }
        Chart3dDataset::Bar3d(b) => pick_bar_cell(b, idx, (v_min, span), cam, size),
        Chart3dDataset::Scatter3d(sc) => pick_scatter_idx(sc, idx, (v_min, span), cam, size),
    }
}

/// Analytical nearest-sample pick evaluated against explicit `(v_min, v_max)` bounds.
pub(crate) fn pick_3d_point_with_bounds(
    dataset: &Chart3dDataset,
    y_bounds: (f64, f64),
    camera: &Camera3d,
    size: Size,
    cursor_px: [f32; 2],
) -> Option<Hit3d> {
    let (v_min, v_max) = y_bounds;
    let span = (v_max - v_min).max(1e-9);
    let mut best: Option<(f32, f32, Hit3d)> = None;
    match dataset {
        Chart3dDataset::Surface(s) => {
            pick_surface_fallback(s, (v_min, span), camera, size, cursor_px, &mut best);
        }
        Chart3dDataset::Bar3d(b) => {
            pick_bar_fallback(b, (v_min, span), camera, size, cursor_px, &mut best);
        }
        Chart3dDataset::Scatter3d(sc) => {
            pick_scatter_fallback(sc, (v_min, span), camera, size, cursor_px, &mut best);
        }
    }
    best.map(|(_, _, h)| h)
}

/// Resolves stable Y bounds (explicit `spec.y_domain` or snapped nice tick bounds).
pub(crate) fn resolve_chart3d_y_bounds(spec: &Chart3dSpec, ds: &Chart3dDataset) -> (f64, f64) {
    if let Some((lo, hi)) = spec.y_domain {
        let d = Domain::normalized(lo, hi);
        return (d.min(), d.max());
    }
    let (raw_lo, raw_hi) = dataset_value_bounds(ds);
    let dom = Domain::normalized(raw_lo, raw_hi);
    let step = nice_tick_step(dom, 5);
    if !step.is_finite() || step <= 0.0 {
        return (dom.min(), dom.max());
    }
    let lo = (raw_lo / step).floor() * step;
    let hi = (raw_hi / step).ceil() * step;
    if !lo.is_finite() || !hi.is_finite() {
        return (dom.min(), dom.max());
    }
    if (hi - lo).abs() <= 1e-12 {
        let hi_next = lo + step;
        if hi_next.is_finite() {
            (lo, hi_next)
        } else {
            (dom.min(), dom.max())
        }
    } else {
        (lo, hi)
    }
}

pub(crate) fn hit_3d_by_key(
    ds: &Chart3dDataset,
    hit_key: u32,
    y_bounds: (f64, f64),
    cam: &Camera3d,
    size: Size,
) -> Option<Hit3d> {
    let idx = hit_key.checked_sub(1)? as usize;
    let span = (y_bounds.1 - y_bounds.0).max(1e-9);
    match ds {
        Chart3dDataset::Surface(s) if s.nx() > 0 => surface_vertex_hit(
            s,
            (idx % s.nx(), idx / s.nx()),
            (y_bounds.0, span),
            cam,
            size,
        ),
        Chart3dDataset::Bar3d(b) => pick_bar_cell(b, idx, (y_bounds.0, span), cam, size),
        Chart3dDataset::Scatter3d(sc) => pick_scatter_idx(sc, idx, (y_bounds.0, span), cam, size),
        _ => None,
    }
}

pub(crate) fn dataset_value_bounds(ds: &Chart3dDataset) -> (f64, f64) {
    let slice: &[f64] = match ds {
        Chart3dDataset::Surface(s) => s.y_values(),
        Chart3dDataset::Bar3d(b) => b.values(),
        Chart3dDataset::Scatter3d(sc) => sc.ys(),
    };
    slice_bounds_f64(slice)
}

pub(crate) fn slice_bounds_f64(vals: &[f64]) -> (f64, f64) {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for &v in vals {
        if v.is_finite() {
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    if !lo.is_finite() || !hi.is_finite() {
        (0.0, 1.0)
    } else if (hi - lo).abs() <= 1e-12 {
        (lo - 0.5, hi + 0.5)
    } else {
        (lo, hi)
    }
}

mod hit_resolve;
use self::hit_resolve::{
    pick_bar_cell, pick_bar_fallback, pick_scatter_fallback, pick_scatter_idx, pick_surface_cell,
    pick_surface_fallback, surface_vertex_hit,
};
