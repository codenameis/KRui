//! Surface cell, 3D bar prism, and scatter point picking/fallback hit resolvers.

use super::slice_bounds_f64;
use crate::chart3d_model::{
    Bar3dData, Camera3d, CameraProjector, Hit3d, Scatter3dData, Surface3dData,
};
use crate::tooltip::format_scalar_compact;
use krui_ui_types::Size;

pub(super) fn pick_surface_cell(
    s: &Surface3dData,
    anchor_idx: usize,
    (v_min, span): (f64, f64),
    cam: &Camera3d,
    size: Size,
    cursor: [f32; 2],
) -> Option<Hit3d> {
    let (nx_cnt, nz_cnt) = (s.nx(), s.nz());
    if nx_cnt < 2 || nz_cnt < 2 {
        return None;
    }
    let ax = (anchor_idx % nx_cnt).min(nx_cnt - 2);
    let az = (anchor_idx / nx_cnt).min(nz_cnt - 2);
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

pub(super) fn surface_vertex_hit(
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
    let (nx_cnt, nz_cnt) = (s.nx(), s.nz());
    if nx_cnt < 2 || nz_cnt < 2 || ix >= nx_cnt || iz >= nz_cnt {
        return None;
    }
    let &val = s.y_values().get(iz * nx_cnt + ix)?;
    if !val.is_finite() {
        return None;
    }
    let nx = (ix as f32 / (nx_cnt - 1) as f32) - 0.5;
    let nz = (iz as f32 / (nz_cnt - 1) as f32) - 0.5;
    let ny = ((val - v_min) / span).clamp(0.0, 1.0) as f32 * 0.85;
    let (screen_px, depth) = proj.project([nx, ny, nz])?;
    let x_text = s
        .x_labels()
        .get(ix)
        .cloned()
        .unwrap_or_else(|| format!("X{ix}"));
    let z_text = s
        .z_labels()
        .get(iz)
        .cloned()
        .unwrap_or_else(|| format!("Z{iz}"));
    let value_text = format_scalar_compact(val);
    Some(Hit3d {
        hit_key: (iz * nx_cnt + ix + 1) as u32,
        label: format!("{x_text} · {z_text}"),
        value_text,
        x_text,
        z_text,
        world_pos: [nx, ny, nz],
        screen_px,
        depth,
    })
}

pub(super) fn pick_bar_cell(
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
    let (rows, cols) = (b.rows(), b.cols());
    let r = idx / cols.max(1);
    let c = idx % cols.max(1);
    if r >= rows || c >= cols {
        return None;
    }
    let val = b.values().get(idx).copied()?;
    if !val.is_finite() {
        return None;
    }
    let nx = ((c as f32 + 0.5) / cols as f32) - 0.5;
    let nz = ((r as f32 + 0.5) / rows as f32) - 0.5;
    let ny = ((val - v_min) / span).clamp(0.03, 1.0) as f32 * 0.85;
    let (screen_px, depth) = proj.project([nx, ny, nz])?;
    let z_text = b
        .row_labels()
        .get(r)
        .cloned()
        .unwrap_or_else(|| format!("R{r}"));
    let x_text = b
        .col_labels()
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

#[derive(Clone, Copy)]
struct ScatterXzBounds {
    x0: f64,
    xs: f64,
    z0: f64,
    zs: f64,
}

impl ScatterXzBounds {
    fn from_scatter(sc: &Scatter3dData) -> Self {
        let (x0, x1) = slice_bounds_f64(sc.xs());
        let (z0, z1) = slice_bounds_f64(sc.zs());
        Self {
            x0,
            xs: (x1 - x0).max(1e-9),
            z0,
            zs: (z1 - z0).max(1e-9),
        }
    }
}

pub(super) fn pick_scatter_idx(
    sc: &Scatter3dData,
    idx: usize,
    (v_min, span): (f64, f64),
    cam: &Camera3d,
    size: Size,
) -> Option<Hit3d> {
    let bounds = ScatterXzBounds::from_scatter(sc);
    pick_scatter_idx_with_proj(
        sc,
        idx,
        (v_min, span),
        bounds,
        &CameraProjector::new(cam, size),
    )
}

fn pick_scatter_idx_with_proj(
    sc: &Scatter3dData,
    idx: usize,
    (v_min, span): (f64, f64),
    bounds: ScatterXzBounds,
    proj: &CameraProjector,
) -> Option<Hit3d> {
    if idx >= sc.len() {
        return None;
    }
    let (sx, sy, sz) = (sc.xs()[idx], sc.ys()[idx], sc.zs()[idx]);
    if !(sx.is_finite() && sy.is_finite() && sz.is_finite()) {
        return None;
    }
    let nx = ((sx - bounds.x0) / bounds.xs - 0.5) as f32;
    let nz = ((sz - bounds.z0) / bounds.zs - 0.5) as f32;
    let ny = ((sy - v_min) / span).clamp(0.0, 1.0) as f32 * 0.85;
    let (screen_px, depth) = proj.project([nx, ny, nz])?;
    let label = sc
        .labels()
        .get(idx)
        .cloned()
        .unwrap_or_else(|| format!("Pt #{idx}"));
    Some(Hit3d {
        hit_key: (idx + 1) as u32,
        label,
        value_text: format_scalar_compact(sc.ys()[idx]),
        x_text: format_scalar_compact(sc.xs()[idx]),
        z_text: format_scalar_compact(sc.zs()[idx]),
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
    if !dist2.is_finite() || !sort_depth.is_finite() || dist2 > max_r * max_r {
        return;
    }
    let replace = match best {
        None => true,
        Some((prev_d2, prev_depth, _)) => {
            let band = (dist2.sqrt() / 10.0).floor();
            let prev_band = (prev_d2.sqrt() / 10.0).floor();
            band < prev_band
                || (band == prev_band
                    && (sort_depth < *prev_depth
                        || (sort_depth == *prev_depth && dist2 < *prev_d2)))
        }
    };
    if replace {
        *best = Some((dist2, sort_depth, candidate));
    }
}

pub(super) fn pick_surface_fallback(
    s: &Surface3dData,
    (v_min, span): (f64, f64),
    cam: &Camera3d,
    size: Size,
    cursor: [f32; 2],
    best: &mut Option<(f32, f32, Hit3d)>,
) {
    let (nx_cnt, nz_cnt) = (s.nx(), s.nz());
    if nx_cnt < 2 || nz_cnt < 2 {
        return;
    }
    let proj = CameraProjector::new(cam, size);
    for iz in 0..nz_cnt {
        for ix in 0..nx_cnt {
            if let Some(hit) = surface_vertex_hit_with_proj(s, (ix, iz), (v_min, span), &proj) {
                let d2 =
                    (hit.screen_px[0] - cursor[0]).powi(2) + (hit.screen_px[1] - cursor[1]).powi(2);
                consider_hit(best, d2, 18.0, hit.depth, hit);
            }
        }
    }
}

pub(super) fn pick_bar_fallback(
    b: &Bar3dData,
    (v_min, span): (f64, f64),
    cam: &Camera3d,
    size: Size,
    cursor: [f32; 2],
    best: &mut Option<(f32, f32, Hit3d)>,
) {
    let proj = CameraProjector::new(cam, size);
    let hw = 0.34 / b.cols().max(1) as f32;
    for idx in 0..(b.rows() * b.cols()) {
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

pub(super) fn pick_scatter_fallback(
    sc: &Scatter3dData,
    (v_min, span): (f64, f64),
    cam: &Camera3d,
    size: Size,
    cursor: [f32; 2],
    best: &mut Option<(f32, f32, Hit3d)>,
) {
    let proj = CameraProjector::new(cam, size);
    let bounds = ScatterXzBounds::from_scatter(sc);
    let n = sc.len();
    for i in 0..n {
        if let Some(hit) = pick_scatter_idx_with_proj(sc, i, (v_min, span), bounds, &proj) {
            let d2 =
                (hit.screen_px[0] - cursor[0]).powi(2) + (hit.screen_px[1] - cursor[1]).powi(2);
            let sphere_r = (15.5 / hit.depth).clamp(5.0, 11.0);
            consider_hit(best, d2, sphere_r + 6.0, hit.depth, hit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(label: &str, depth: f32) -> Hit3d {
        Hit3d {
            hit_key: 1,
            label: label.to_string(),
            value_text: String::new(),
            x_text: String::new(),
            z_text: String::new(),
            world_pos: [0.0; 3],
            screen_px: [0.0; 2],
            depth,
        }
    }

    #[test]
    fn consider_hit_is_transitive_across_orders() {
        let items = [("A", 1.0_f32, 3.0_f32), ("B", 10.0, 2.0), ("C", 19.0, 1.0)];
        let mut best_fwd = None;
        for (lbl, d, depth) in items {
            consider_hit(&mut best_fwd, d * d, 30.0, depth, mk(lbl, depth));
        }
        let mut best_rev = None;
        for (lbl, d, depth) in items.into_iter().rev() {
            consider_hit(&mut best_rev, d * d, 30.0, depth, mk(lbl, depth));
        }
        assert_eq!(best_fwd.expect("fwd").2.label, "A");
        assert_eq!(best_rev.expect("rev").2.label, "A");
    }
}
