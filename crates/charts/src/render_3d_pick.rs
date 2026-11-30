//! Pixel-exact Z-buffer 3D picking & SciChart 3-wall XYZ crosshair projection overlay.

use crate::chart3d_data::{
    Bar3dData, Camera3d, CameraProjector, Chart3dDataset, Chart3dSpec, Hit3d, Scatter3dData,
    Surface3dData,
};
use crate::raster3d::RasterBuffer3d;
use crate::render_axes::apply_line_dash;
use crate::scale::{nice_tick_step, Domain};
use crate::theme::ChartTheme;
use crate::tooltip::format_scalar_compact;
use krui_style::Color;
use krui_ui_types::{
    apply_color_alpha, BatchMarker, BatchSegment, CanvasContext2D, CanvasMarkerShape, Size,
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
    apply_line_dash(ctx, crate::ids::LineDash::Dashed);
    ctx.stroke_segments_batch(segs, 1.25);
    ctx.set_line_dash(&[]);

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

/// Analytical nearest-sample fallback when no rendered raster buffer is available.
pub fn pick_3d_point(
    dataset: &Chart3dDataset,
    camera: &Camera3d,
    size: Size,
    cursor_px: [f32; 2],
) -> Option<Hit3d> {
    pick_3d_point_with_bounds(
        dataset,
        dataset_value_bounds(dataset),
        camera,
        size,
        cursor_px,
    )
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
        return (d.min, d.max);
    }
    let (raw_lo, raw_hi) = dataset_value_bounds(ds);
    let dom = Domain::normalized(raw_lo, raw_hi);
    let step = nice_tick_step(dom, 5);
    if !step.is_finite() || step <= 0.0 {
        return (dom.min, dom.max);
    }
    let lo = (raw_lo / step).floor() * step;
    let hi = (raw_hi / step).ceil() * step;
    if (hi - lo).abs() <= 1e-12 {
        (lo, lo + step)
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
        Chart3dDataset::Surface(s) if s.nx > 0 => {
            surface_vertex_hit(s, (idx % s.nx, idx / s.nx), (y_bounds.0, span), cam, size)
        }
        Chart3dDataset::Bar3d(b) => pick_bar_cell(b, idx, (y_bounds.0, span), cam, size),
        Chart3dDataset::Scatter3d(sc) => pick_scatter_idx(sc, idx, (y_bounds.0, span), cam, size),
        _ => None,
    }
}

pub(crate) fn dataset_value_bounds(ds: &Chart3dDataset) -> (f64, f64) {
    let slice: &[f64] = match ds {
        Chart3dDataset::Surface(s) => &s.y_values,
        Chart3dDataset::Bar3d(b) => &b.values,
        Chart3dDataset::Scatter3d(sc) => &sc.ys,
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

fn pick_surface_cell(
    s: &Surface3dData,
    anchor_idx: usize,
    (v_min, span): (f64, f64),
    cam: &Camera3d,
    size: Size,
    cursor: [f32; 2],
) -> Option<Hit3d> {
    if s.nx < 2 || s.nz < 2 {
        return None;
    }
    let ax = (anchor_idx % s.nx).min(s.nx - 2);
    let az = (anchor_idx / s.nx).min(s.nz - 2);
    let mut best: Option<(f32, Hit3d)> = None;
    for dz in 0..=1 {
        for dx in 0..=1 {
            let (ix, iz) = (ax + dx, az + dz);
            if let Some(hit) = surface_vertex_hit(s, (ix, iz), (v_min, span), cam, size) {
                let d2 =
                    (hit.screen_px[0] - cursor[0]).powi(2) + (hit.screen_px[1] - cursor[1]).powi(2);
                if best.as_ref().is_none_or(|(bd, _)| d2 < *bd) {
                    best = Some((d2, hit));
                }
            }
        }
    }
    best.map(|(_, h)| h)
}

fn surface_vertex_hit(
    s: &Surface3dData,
    (ix, iz): (usize, usize),
    (v_min, span): (f64, f64),
    cam: &Camera3d,
    size: Size,
) -> Option<Hit3d> {
    surface_vertex_hit_with_proj(s, (ix, iz), (v_min, span), &CameraProjector::new(cam, size))
}

fn surface_vertex_hit_with_proj(
    s: &Surface3dData,
    (ix, iz): (usize, usize),
    (v_min, span): (f64, f64),
    proj: &CameraProjector,
) -> Option<Hit3d> {
    let val = s.y_values.get(iz * s.nx + ix).copied().unwrap_or(v_min);
    let nx = (ix as f32 / (s.nx - 1) as f32) - 0.5;
    let nz = (iz as f32 / (s.nz - 1) as f32) - 0.5;
    let ny = ((val - v_min) / span).clamp(0.0, 1.0) as f32 * 0.85;
    let (screen_px, depth) = proj.project([nx, ny, nz])?;
    let x_text = s
        .x_labels
        .get(ix)
        .cloned()
        .unwrap_or_else(|| format!("X{ix}"));
    let z_text = s
        .z_labels
        .get(iz)
        .cloned()
        .unwrap_or_else(|| format!("Z{iz}"));
    let value_text = format_scalar_compact(val);
    Some(Hit3d {
        hit_key: (iz * s.nx + ix + 1) as u32,
        label: format!("{x_text} · {z_text}"),
        value_text,
        x_text,
        z_text,
        world_pos: [nx, ny, nz],
        screen_px,
        depth,
    })
}

fn pick_bar_cell(
    b: &Bar3dData,
    idx: usize,
    (v_min, span): (f64, f64),
    cam: &Camera3d,
    size: Size,
) -> Option<Hit3d> {
    pick_bar_cell_with_proj(b, idx, (v_min, span), &CameraProjector::new(cam, size))
}

fn pick_bar_cell_with_proj(
    b: &Bar3dData,
    idx: usize,
    (v_min, span): (f64, f64),
    proj: &CameraProjector,
) -> Option<Hit3d> {
    let r = idx / b.cols.max(1);
    let c = idx % b.cols.max(1);
    if r >= b.rows || c >= b.cols {
        return None;
    }
    let val = b.values.get(idx).copied().unwrap_or(0.0);
    let nx = ((c as f32 + 0.5) / b.cols as f32) - 0.5;
    let nz = ((r as f32 + 0.5) / b.rows as f32) - 0.5;
    let ny = ((val - v_min) / span).clamp(0.03, 1.0) as f32 * 0.85;
    let (screen_px, depth) = proj.project([nx, ny, nz])?;
    let z_text = b
        .row_labels
        .get(r)
        .cloned()
        .unwrap_or_else(|| format!("R{r}"));
    let x_text = b
        .col_labels
        .get(c)
        .cloned()
        .unwrap_or_else(|| format!("C{c}"));
    Some(Hit3d {
        hit_key: (idx + 1) as u32,
        label: format!("{z_text} · {x_text}"),
        value_text: format_scalar_compact(val),
        x_text,
        z_text,
        world_pos: [nx, ny, nz],
        screen_px,
        depth,
    })
}

fn pick_scatter_idx(
    sc: &Scatter3dData,
    idx: usize,
    (v_min, span): (f64, f64),
    cam: &Camera3d,
    size: Size,
) -> Option<Hit3d> {
    pick_scatter_idx_with_proj(sc, idx, (v_min, span), &CameraProjector::new(cam, size))
}

fn pick_scatter_idx_with_proj(
    sc: &Scatter3dData,
    idx: usize,
    (v_min, span): (f64, f64),
    proj: &CameraProjector,
) -> Option<Hit3d> {
    if idx >= sc.xs.len().min(sc.ys.len()).min(sc.zs.len()) {
        return None;
    }
    let (x0, x1) = slice_bounds_f64(&sc.xs);
    let (z0, z1) = slice_bounds_f64(&sc.zs);
    let (xs, zs) = ((x1 - x0).max(1e-9), (z1 - z0).max(1e-9));
    let nx = ((sc.xs[idx] - x0) / xs - 0.5) as f32;
    let nz = ((sc.zs[idx] - z0) / zs - 0.5) as f32;
    let ny = ((sc.ys[idx] - v_min) / span).clamp(0.0, 1.0) as f32 * 0.85;
    let (screen_px, depth) = proj.project([nx, ny, nz])?;
    let label = sc
        .labels
        .get(idx)
        .cloned()
        .unwrap_or_else(|| format!("Pt #{idx}"));
    Some(Hit3d {
        hit_key: (idx + 1) as u32,
        label,
        value_text: format_scalar_compact(sc.ys[idx]),
        x_text: format_scalar_compact(sc.xs[idx]),
        z_text: format_scalar_compact(sc.zs[idx]),
        world_pos: [nx, ny, nz],
        screen_px,
        depth,
    })
}

fn consider_hit(
    best: &mut Option<(f32, f32, Hit3d)>,
    dist2: f32,
    max_r: f32,
    sort_depth: f32,
    candidate: Hit3d,
) {
    if dist2 > max_r * max_r {
        return;
    }
    let replace = match best {
        None => true,
        Some((prev_d2, prev_depth, _)) => {
            if (dist2.sqrt() - prev_d2.sqrt()).abs() <= 10.0 {
                sort_depth < *prev_depth
            } else {
                dist2 < *prev_d2
            }
        }
    };
    if replace {
        *best = Some((dist2, sort_depth, candidate));
    }
}

fn pick_surface_fallback(
    s: &Surface3dData,
    (v_min, span): (f64, f64),
    cam: &Camera3d,
    size: Size,
    cursor: [f32; 2],
    best: &mut Option<(f32, f32, Hit3d)>,
) {
    if s.nx < 2 || s.nz < 2 {
        return;
    }
    let proj = CameraProjector::new(cam, size);
    for iz in 0..s.nz {
        for ix in 0..s.nx {
            if let Some(hit) = surface_vertex_hit_with_proj(s, (ix, iz), (v_min, span), &proj) {
                let d2 =
                    (hit.screen_px[0] - cursor[0]).powi(2) + (hit.screen_px[1] - cursor[1]).powi(2);
                consider_hit(best, d2, 18.0, hit.depth, hit);
            }
        }
    }
}

fn pick_bar_fallback(
    b: &Bar3dData,
    (v_min, span): (f64, f64),
    cam: &Camera3d,
    size: Size,
    cursor: [f32; 2],
    best: &mut Option<(f32, f32, Hit3d)>,
) {
    let proj = CameraProjector::new(cam, size);
    let hw = 0.34 / b.cols.max(1) as f32;
    for idx in 0..(b.rows * b.cols) {
        let Some(hit) = pick_bar_cell_with_proj(b, idx, (v_min, span), &proj) else {
            continue;
        };
        let [nx, ny, nz] = hit.world_pos;
        let Some((p_bot, d_bot)) = proj.project([nx, 0.0, nz]) else {
            continue;
        };
        let bar_r = proj
            .project([nx + hw, ny * 0.5, nz])
            .zip(proj.project([nx, ny * 0.5, nz]))
            .map_or(20.0, |(a, mid)| {
                (a.0[0] - mid.0[0]).hypot(a.0[1] - mid.0[1])
            })
            .clamp(12.0, 44.0);
        let (dx, dy) = (hit.screen_px[0] - p_bot[0], hit.screen_px[1] - p_bot[1]);
        let len2 = (dx * dx + dy * dy).max(1e-4);
        let t =
            (((cursor[0] - p_bot[0]) * dx + (cursor[1] - p_bot[1]) * dy) / len2).clamp(0.0, 1.0);
        let cx = p_bot[0] + dx * t;
        let cy = p_bot[1] + dy * t;
        let d2 = (cursor[0] - cx).powi(2) + (cursor[1] - cy).powi(2);
        let seg_depth = d_bot + (hit.depth - d_bot) * t;
        consider_hit(best, d2, bar_r, seg_depth, hit);
    }
}

fn pick_scatter_fallback(
    sc: &Scatter3dData,
    (v_min, span): (f64, f64),
    cam: &Camera3d,
    size: Size,
    cursor: [f32; 2],
    best: &mut Option<(f32, f32, Hit3d)>,
) {
    let proj = CameraProjector::new(cam, size);
    let n = sc.xs.len().min(sc.ys.len()).min(sc.zs.len());
    for i in 0..n {
        if let Some(hit) = pick_scatter_idx_with_proj(sc, i, (v_min, span), &proj) {
            let d2 =
                (hit.screen_px[0] - cursor[0]).powi(2) + (hit.screen_px[1] - cursor[1]).powi(2);
            let sphere_r = (15.5 / hit.depth).clamp(5.0, 11.0);
            consider_hit(best, d2, sphere_r + 6.0, hit.depth, hit);
        }
    }
}
