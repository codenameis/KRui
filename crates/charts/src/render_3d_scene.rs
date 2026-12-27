//! 4× MSAA Z-buffered 3D scene builders for `Surface3d`, `Bar3d`, and `Scatter3d`.

use crate::chart3d_model::{Camera3d, Chart3dDataset, Chart3dSpec, Surface3dData};
use crate::raster3d::{RasterBuffer3d, TriShadeOpts, TriVert3d};
use crate::shading3d::ShadeFlags;
use krui_ui_types::Size;

#[derive(Clone, Copy)]
pub(super) struct Viewport3d<'a> {
    pub(super) cam: &'a Camera3d,
    pub(super) size: Size,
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
            rasterize_surface(
                buf,
                s,
                spec,
                bounds,
                Viewport3d { cam, size },
                (&lut, cam_pos),
            );
        }
        Chart3dDataset::Bar3d(b) => {
            rasterize_bars(
                buf,
                b,
                spec,
                bounds,
                Viewport3d { cam, size },
                (&lut, cam_pos),
            );
        }
        Chart3dDataset::Scatter3d(sc) => {
            rasterize_scatter(buf, sc, spec, bounds, Viewport3d { cam, size }, &lut);
        }
    }
    buf.resolve();
}

fn rasterize_surface(
    buf: &mut RasterBuffer3d,
    s: &Surface3dData,
    spec: &Chart3dSpec,
    (v_min, v_max): (f64, f64),
    view: Viewport3d<'_>,
    (lut, cam_pos): (&[[u8; 3]; 256], [f32; 3]),
) {
    let (nx, nz) = (s.nx(), s.nz());
    if nx < 2 || nz < 2 {
        return;
    }
    let span = (v_max - v_min).max(1e-9);
    let normals = compute_surface_normals(s, v_min, span);
    let ao_map = compute_surface_ao(s, v_min, span);

    if spec.floor_projection.is_visible() {
        let floor_verts = project_surface_vertices(s, (v_min, span), &normals, &ao_map, view, true);
        let floor_opts = TriShadeOpts {
            lut,
            cam_pos,
            alpha: 0.38,
            roughness: 0.90,
            specular: 0.0,
            flags: ShadeFlags::default().with(ShadeFlags::CONTOURS, true),
            grid_cells: [(nx - 1) as f32, (nz - 1) as f32],
            pick_id: 0,
            flat_rgb: None,
        };
        emit_surface_grid_tris(buf, &floor_verts, nx, nz, &floor_opts, false);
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
        grid_cells: [(nx - 1) as f32, (nz - 1) as f32],
        pick_id: 1,
        flat_rgb: None,
    };
    emit_surface_grid_tris(buf, &verts, nx, nz, &surf_opts, true);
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
    let (nx, nz) = (s.nx(), s.nz());
    let mut out = Vec::with_capacity(nx * nz);
    let max_ix = (nx - 1) as f32;
    let max_iz = (nz - 1) as f32;
    for iz in 0..nz {
        let vz = iz as f32 / max_iz;
        let wz = vz - 0.5;
        for ix in 0..nx {
            let idx = iz * nx + ix;
            let vx = ix as f32 / max_ix;
            let wx = vx - 0.5;
            let Some(&val) = s.y_values().get(idx) else {
                out.push(None);
                continue;
            };
            if !val.is_finite() {
                out.push(None);
                continue;
            }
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
    let (nx, nz) = (s.nx(), s.nz());
    let dx_world = 1.0 / (nx - 1) as f32;
    let dz_world = 1.0 / (nz - 1) as f32;
    let mut normals = Vec::with_capacity(nx * nz);
    let sample_h = |ix: usize, iz: usize, fallback: f32| -> f32 {
        match s.y_values().get(iz * nx + ix).copied() {
            Some(v) if v.is_finite() => (((v - v_min) / span).clamp(0.0, 1.0) as f32) * 0.85,
            _ => fallback,
        }
    };
    for iz in 0..nz {
        let z0 = iz.saturating_sub(1);
        let z1 = (iz + 1).min(nz - 1);
        let dz = (z1 - z0).max(1) as f32 * dz_world;
        for ix in 0..nx {
            let x0 = ix.saturating_sub(1);
            let x1 = (ix + 1).min(nx - 1);
            let dx = (x1 - x0).max(1) as f32 * dx_world;
            let hc = sample_h(ix, iz, 0.0);
            let hx = sample_h(x1, iz, hc) - sample_h(x0, iz, hc);
            let hz = sample_h(ix, z1, hc) - sample_h(ix, z0, hc);
            let n = [-hx * dz, dx * dz, -hz * dx];
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
            normals.push([n[0] / len, n[1] / len, n[2] / len]);
        }
    }
    normals
}

fn compute_surface_ao(s: &Surface3dData, v_min: f64, span: f64) -> Vec<f32> {
    let (nx, nz) = (s.nx(), s.nz());
    let mut ao = Vec::with_capacity(nx * nz);
    let sample_t = |ix: usize, iz: usize, fallback: f32| -> f32 {
        match s.y_values().get(iz * nx + ix).copied() {
            Some(v) if v.is_finite() => ((v - v_min) / span).clamp(0.0, 1.0) as f32,
            _ => fallback,
        }
    };
    for iz in 0..nz {
        let z0 = iz.saturating_sub(1);
        let z1 = (iz + 1).min(nz - 1);
        for ix in 0..nx {
            let x0 = ix.saturating_sub(1);
            let x1 = (ix + 1).min(nx - 1);
            let hc = sample_t(ix, iz, 0.0);
            let h_avg = (sample_t(x0, iz, hc)
                + sample_t(x1, iz, hc)
                + sample_t(ix, z0, hc)
                + sample_t(ix, z1, hc))
                * 0.25;
            let valley = (h_avg - hc).max(0.0);
            let occ = (0.89 + 0.11 * hc - valley * 1.45).clamp(0.76, 1.0);
            ao.push(occ);
        }
    }
    ao
}

mod bars_and_scatter;
use self::bars_and_scatter::{rasterize_bars, rasterize_scatter};
