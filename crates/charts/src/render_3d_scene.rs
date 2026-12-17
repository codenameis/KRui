//! 4× MSAA Z-buffered 3D scene builders for `Surface3d`, `Bar3d`, and `Scatter3d`.

use crate::chart3d_data::{
    Bar3dData, Camera3d, Chart3dDataset, Chart3dSpec, Scatter3dData, Surface3dData,
};
use crate::raster3d::{RasterBuffer3d, TriShadeOpts, TriVert3d};
use crate::render_3d_pick::slice_bounds_f64;
use crate::shading3d::ShadeFlags;
use krui_ui_types::Size;

#[derive(Clone, Copy)]
struct Viewport3d<'a> {
    cam: &'a Camera3d,
    size: Size,
}

/// Rasterizes and resolves the active 3D scene into `buf` with 4× RGSS MSAA and Studio PBR shading.
pub(crate) fn rasterize_3d_scene(
    buf: &mut RasterBuffer3d,
    spec: &Chart3dSpec,
    dataset: &Chart3dDataset,
    bounds: (f64, f64),
    cam: &Camera3d,
    size: Size,
) {
    buf.prepare(size);
    let lut = spec.color_map.lut_256();
    let cam_pos = cam.camera_world_pos();
    match dataset {
        Chart3dDataset::Surface(s) => {
            rasterize_surface(buf, s, spec, bounds, cam, size, &lut, cam_pos);
        }
        Chart3dDataset::Bar3d(b) => {
            rasterize_bars(buf, b, spec, bounds, cam, size, &lut, cam_pos);
        }
        Chart3dDataset::Scatter3d(sc) => {
            rasterize_scatter(buf, sc, spec, bounds, Viewport3d { cam, size }, &lut);
        }
    }
    buf.resolve();
}

#[expect(
    clippy::too_many_arguments,
    reason = "Passes precomputed LUT and camera coordinates directly without heap wrapper"
)]
fn rasterize_surface(
    buf: &mut RasterBuffer3d,
    s: &Surface3dData,
    spec: &Chart3dSpec,
    (v_min, v_max): (f64, f64),
    cam: &Camera3d,
    size: Size,
    lut: &[[u8; 3]; 256],
    cam_pos: [f32; 3],
) {
    if s.nx < 2 || s.nz < 2 {
        return;
    }
    let span = (v_max - v_min).max(1e-9);
    let normals = compute_surface_normals(s, v_min, span);
    let ao_map = compute_surface_ao(s, v_min, span);

    let view = Viewport3d { cam, size };
    if spec.floor_projection.is_visible() {
        let floor_verts = project_surface_vertices(s, (v_min, span), &normals, &ao_map, view, true);
        let floor_opts = TriShadeOpts {
            lut,
            cam_pos,
            alpha: 0.38,
            roughness: 0.90,
            specular: 0.0,
            flags: ShadeFlags::default().with(ShadeFlags::CONTOURS, true),
            grid_cells: [(s.nx - 1) as f32, (s.nz - 1) as f32],
            pick_id: 0,
            flat_rgb: None,
        };
        emit_surface_grid_tris(buf, &floor_verts, s.nx, s.nz, &floor_opts, false);
    }

    let verts = project_surface_vertices(s, (v_min, span), &normals, &ao_map, view, false);
    let surf_flags = ShadeFlags::default()
        .with(ShadeFlags::CONTOURS, spec.contours.is_visible())
        .with(ShadeFlags::WIREFRAME, spec.wireframe.is_visible());
    let surf_opts = TriShadeOpts {
        lut,
        cam_pos,
        alpha: 1.0,
        roughness: 0.28,
        specular: 0.44,
        flags: surf_flags,
        grid_cells: [(s.nx - 1) as f32, (s.nz - 1) as f32],
        pick_id: 1,
        flat_rgb: None,
    };
    emit_surface_grid_tris(buf, &verts, s.nx, s.nz, &surf_opts, true);
}

fn emit_surface_grid_tris(
    buf: &mut RasterBuffer3d,
    verts: &[Option<TriVert3d>],
    nx: usize,
    nz: usize,
    base_opts: &TriShadeOpts<'_>,
    assign_pick_ids: bool,
) {
    for iz in 0..(nz - 1) {
        for ix in 0..(nx - 1) {
            let i00 = iz * nx + ix;
            let (Some(v00), Some(v10), Some(v11), Some(v01)) = (
                verts[i00],
                verts[i00 + 1],
                verts[i00 + nx + 1],
                verts[i00 + nx],
            ) else {
                continue;
            };
            let mut opts = *base_opts;
            if assign_pick_ids {
                opts.pick_id = (i00 + 1) as u32;
            }
            buf.draw_triangle([v00, v10, v11], &opts);
            buf.draw_triangle([v00, v11, v01], &opts);
        }
    }
}

fn project_surface_vertices(
    s: &Surface3dData,
    (v_min, span): (f64, f64),
    normals: &[[f32; 3]],
    ao_map: &[f32],
    view: Viewport3d<'_>,
    flatten_to_floor: bool,
) -> Vec<Option<TriVert3d>> {
    let Viewport3d { cam, size } = view;
    let mut out = Vec::with_capacity(s.nx * s.nz);
    let max_ix = (s.nx - 1) as f32;
    let max_iz = (s.nz - 1) as f32;
    for iz in 0..s.nz {
        let vz = iz as f32 / max_iz;
        let wz = vz - 0.5;
        for ix in 0..s.nx {
            let idx = iz * s.nx + ix;
            let vx = ix as f32 / max_ix;
            let wx = vx - 0.5;
            let val = s.y_values.get(idx).copied().unwrap_or(v_min);
            let t = ((val - v_min) / span).clamp(0.0, 1.0) as f32;
            let wy = if flatten_to_floor { 0.001 } else { t * 0.85 };
            let normal = if flatten_to_floor {
                [0.0, 1.0, 0.0]
            } else {
                normals.get(idx).copied().unwrap_or([0.0, 1.0, 0.0])
            };
            let ao = if flatten_to_floor {
                1.0
            } else {
                ao_map.get(idx).copied().unwrap_or(1.0)
            };
            let proj = cam
                .project([wx, wy, wz], size)
                .map(|(screen, depth)| TriVert3d {
                    screen,
                    depth,
                    world: [wx, wy, wz],
                    normal,
                    scalar: t,
                    uv: [vx, vz],
                    ao,
                });
            out.push(proj);
        }
    }
    out
}

fn compute_surface_normals(s: &Surface3dData, v_min: f64, span: f64) -> Vec<[f32; 3]> {
    let dx_world = 1.0 / (s.nx - 1) as f32;
    let dz_world = 1.0 / (s.nz - 1) as f32;
    let mut normals = Vec::with_capacity(s.nx * s.nz);
    let sample_h = |ix: usize, iz: usize| -> f32 {
        let v = s.y_values.get(iz * s.nx + ix).copied().unwrap_or(v_min);
        (((v - v_min) / span).clamp(0.0, 1.0) as f32) * 0.85
    };
    for iz in 0..s.nz {
        let z0 = iz.saturating_sub(1);
        let z1 = (iz + 1).min(s.nz - 1);
        let dz = (z1 - z0).max(1) as f32 * dz_world;
        for ix in 0..s.nx {
            let x0 = ix.saturating_sub(1);
            let x1 = (ix + 1).min(s.nx - 1);
            let dx = (x1 - x0).max(1) as f32 * dx_world;
            let hx = sample_h(x1, iz) - sample_h(x0, iz);
            let hz = sample_h(ix, z1) - sample_h(ix, z0);
            let n = [-hx * dz, dx * dz, -hz * dx];
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
            normals.push([n[0] / len, n[1] / len, n[2] / len]);
        }
    }
    normals
}

fn compute_surface_ao(s: &Surface3dData, v_min: f64, span: f64) -> Vec<f32> {
    let mut ao = Vec::with_capacity(s.nx * s.nz);
    let sample_t = |ix: usize, iz: usize| -> f32 {
        let v = s.y_values.get(iz * s.nx + ix).copied().unwrap_or(v_min);
        ((v - v_min) / span).clamp(0.0, 1.0) as f32
    };
    for iz in 0..s.nz {
        let z0 = iz.saturating_sub(1);
        let z1 = (iz + 1).min(s.nz - 1);
        for ix in 0..s.nx {
            let x0 = ix.saturating_sub(1);
            let x1 = (ix + 1).min(s.nx - 1);
            let hc = sample_t(ix, iz);
            let h_avg =
                (sample_t(x0, iz) + sample_t(x1, iz) + sample_t(ix, z0) + sample_t(ix, z1)) * 0.25;
            let valley = (h_avg - hc).max(0.0);
            let occ = (0.89 + 0.11 * hc - valley * 1.45).clamp(0.76, 1.0);
            ao.push(occ);
        }
    }
    ao
}

#[expect(
    clippy::too_many_arguments,
    reason = "Passes precomputed LUT and camera coordinates directly without heap wrapper"
)]
fn rasterize_bars(
    buf: &mut RasterBuffer3d,
    b: &Bar3dData,
    spec: &Chart3dSpec,
    (v_min, v_max): (f64, f64),
    cam: &Camera3d,
    size: Size,
    lut: &[[u8; 3]; 256],
    cam_pos: [f32; 3],
) {
    if b.rows == 0 || b.cols == 0 {
        return;
    }
    let span = (v_max - v_min).max(1e-9);
    let hw = 0.34 / b.cols.max(1) as f32;
    let hd = 0.34 / b.rows.max(1) as f32;

    if spec.floor_projection.is_visible() {
        for r in 0..b.rows {
            for c in 0..b.cols {
                let cx = ((c as f32 + 0.5) / b.cols as f32) - 0.5;
                let cz = ((r as f32 + 0.5) / b.rows as f32) - 0.5;
                emit_bar_floor_shadow(buf, (cx, cz, hw, hd), cam, size);
            }
        }
    }

    let flags = ShadeFlags::default()
        .with(ShadeFlags::BEVEL, true)
        .with(ShadeFlags::WIREFRAME, spec.wireframe.is_visible());
    for r in 0..b.rows {
        for c in 0..b.cols {
            let idx = r * b.cols + c;
            let val = b.values.get(idx).copied().unwrap_or(0.0);
            let t = ((val - v_min) / span).clamp(0.0, 1.0) as f32;
            let cx = ((c as f32 + 0.5) / b.cols as f32) - 0.5;
            let cz = ((r as f32 + 0.5) / b.rows as f32) - 0.5;
            let h = t.max(0.03) * 0.85;
            let opts = TriShadeOpts {
                lut,
                cam_pos,
                alpha: 1.0,
                roughness: 0.24,
                specular: 0.40,
                flags,
                grid_cells: [1.0, 1.0],
                pick_id: (idx + 1) as u32,
                flat_rgb: None,
            };
            emit_bar_prism_faces(buf, (cx, cz, hw, hd, h), t, &opts, cam, size);
        }
    }
}

fn emit_bar_floor_shadow(
    buf: &mut RasterBuffer3d,
    (cx, cz, hw, hd): (f32, f32, f32, f32),
    cam: &Camera3d,
    size: Size,
) {
    let (Some((pc, depth)), Some((px, _)), Some((pz, _))) = (
        cam.project([cx, 0.001, cz], size),
        cam.project([cx + hw * 1.38, 0.001, cz], size),
        cam.project([cx, 0.001, cz + hd * 1.38], size),
    ) else {
        return;
    };
    let rx = (px[0] - pc[0]).hypot(px[1] - pc[1]).max(7.0);
    let ry = (pz[0] - pc[0]).hypot(pz[1] - pc[1]).max(5.5);
    buf.draw_soft_floor_disc(pc, depth, [rx, ry], 0.30);
}

type PrismFace = ([[f32; 3]; 4], [f32; 3], [f32; 2]);

fn emit_bar_prism_faces(
    buf: &mut RasterBuffer3d,
    (cx, cz, hw, hd, h): (f32, f32, f32, f32, f32),
    t: f32,
    opts: &TriShadeOpts<'_>,
    cam: &Camera3d,
    size: Size,
) {
    let (x0, x1, z0, z1) = (cx - hw, cx + hw, cz - hd, cz + hd);
    let side_lo = (t * 0.78).clamp(0.0, 1.0);
    let faces: [PrismFace; 5] = [
        (
            [[x0, h, z0], [x1, h, z0], [x1, h, z1], [x0, h, z1]],
            [0.0, 1.0, 0.0],
            [t, t],
        ),
        (
            [[x1, 0.0, z0], [x1, h, z0], [x1, h, z1], [x1, 0.0, z1]],
            [1.0, 0.0, 0.0],
            [side_lo, t],
        ),
        (
            [[x0, 0.0, z1], [x0, h, z1], [x0, h, z0], [x0, 0.0, z0]],
            [-1.0, 0.0, 0.0],
            [side_lo, t],
        ),
        (
            [[x0, 0.0, z1], [x1, 0.0, z1], [x1, h, z1], [x0, h, z1]],
            [0.0, 0.0, 1.0],
            [side_lo, t],
        ),
        (
            [[x1, 0.0, z0], [x0, 0.0, z0], [x0, h, z0], [x1, h, z0]],
            [0.0, 0.0, -1.0],
            [side_lo, t],
        ),
    ];
    for (quad, n, scalars) in faces {
        let center = quad_center(&quad);
        let to_cam = [
            opts.cam_pos[0] - center[0],
            opts.cam_pos[1] - center[1],
            opts.cam_pos[2] - center[2],
        ];
        if to_cam[0] * n[0] + to_cam[1] * n[1] + to_cam[2] * n[2] > -0.04 {
            emit_world_quad(buf, quad, n, scalars, opts, Viewport3d { cam, size });
        }
    }
}

fn emit_world_quad(
    buf: &mut RasterBuffer3d,
    q: [[f32; 3]; 4],
    normal: [f32; 3],
    [s_lo, s_hi]: [f32; 2],
    opts: &TriShadeOpts<'_>,
    view: Viewport3d<'_>,
) {
    let Viewport3d { cam, size } = view;
    let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let mut tv = Vec::with_capacity(4);
    for i in 0..4 {
        let Some((screen, depth)) = cam.project(q[i], size) else {
            return;
        };
        let is_top = q[i][1] > 1e-4;
        tv.push(TriVert3d {
            screen,
            depth,
            world: q[i],
            normal,
            scalar: if is_top { s_hi } else { s_lo },
            uv: uv[i],
            ao: if is_top { 1.0 } else { 0.74 },
        });
    }
    buf.draw_triangle([tv[0], tv[1], tv[2]], opts);
    buf.draw_triangle([tv[0], tv[2], tv[3]], opts);
}

#[inline]
fn quad_center(q: &[[f32; 3]; 4]) -> [f32; 3] {
    [
        (q[0][0] + q[1][0] + q[2][0] + q[3][0]) * 0.25,
        (q[0][1] + q[1][1] + q[2][1] + q[3][1]) * 0.25,
        (q[0][2] + q[1][2] + q[2][2] + q[3][2]) * 0.25,
    ]
}

struct ScatterProjected {
    idx: usize,
    fl_px: [f32; 2],
    fl_depth: f32,
    pt_px: [f32; 2],
    pt_depth: f32,
    radius: f32,
    rgb: [u8; 3],
}

fn rasterize_scatter(
    buf: &mut RasterBuffer3d,
    sc: &Scatter3dData,
    spec: &Chart3dSpec,
    (v_min, v_max): (f64, f64),
    view: Viewport3d<'_>,
    lut: &[[u8; 3]; 256],
) {
    let Viewport3d { cam, size } = view;
    let (x0, x1) = slice_bounds_f64(&sc.xs);
    let (z0, z1) = slice_bounds_f64(&sc.zs);
    let (xs, zs, span) = (
        (x1 - x0).max(1e-9),
        (z1 - z0).max(1e-9),
        (v_max - v_min).max(1e-9),
    );
    let n = sc.xs.len().min(sc.ys.len()).min(sc.zs.len());
    let mut items = Vec::with_capacity(n);
    for i in 0..n {
        let nx = ((sc.xs[i] - x0) / xs - 0.5) as f32;
        let nz = ((sc.zs[i] - z0) / zs - 0.5) as f32;
        let t = ((sc.ys[i] - v_min) / span).clamp(0.0, 1.0) as f32;
        let rgb = lut[(t * 255.0).round() as usize];
        let (Some((fl_px, fl_depth)), Some((pt_px, pt_depth))) = (
            cam.project([nx, 0.001, nz], size),
            cam.project([nx, t * 0.85, nz], size),
        ) else {
            continue;
        };
        items.push(ScatterProjected {
            idx: i,
            fl_px,
            fl_depth,
            pt_px,
            pt_depth,
            radius: (15.5 / pt_depth).clamp(4.8, 9.6),
            rgb,
        });
    }
    items.sort_by(|a, b| b.pt_depth.total_cmp(&a.pt_depth));

    if spec.floor_projection.is_visible() {
        for item in &items {
            buf.draw_soft_floor_disc(
                item.fl_px,
                item.fl_depth,
                [(item.radius * 0.92).max(4.0), (item.radius * 0.56).max(2.6)],
                0.28,
            );
        }
    }
    for item in &items {
        buf.draw_segment_depth(
            item.fl_px,
            item.fl_depth + 0.008,
            item.pt_px,
            item.pt_depth + 0.008,
            [148, 175, 212, 128],
        );
        buf.draw_sphere_impostor(
            item.pt_px,
            item.pt_depth,
            item.radius,
            item.rgb,
            (item.idx + 1) as u32,
        );
    }
}
