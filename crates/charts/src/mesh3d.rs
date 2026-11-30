//! Zero-allocation streaming 3D GPU mesh & wall builders with topology-cached index buffers.

use crate::chart3d_data::{Chart3dDataset, Chart3dKind, Chart3dSpec, Surface3dData};
use crate::mesh3d_primitives::{build_bars_into, build_scatter_into};
use crate::render_3d_pick::dataset_value_bounds;
use crate::shader3d_wgsl::{Chart3dGpuMesh, Chart3dGpuVertex};

/// Reusable host-side vertex/index scratch buffers avoiding per-frame allocations on 120Hz streams.
#[derive(Clone, Debug, Default)]
pub struct Chart3dMeshScratch {
    /// Backdrop, glass walls, grid, and axis cube frame vertices.
    pub wall_verts: Vec<Chart3dGpuVertex>,
    /// Triangle indices for [`Self::wall_verts`].
    pub wall_indices: Vec<u32>,
    /// Radial floor shadow vertices for `Bar3d` / `Scatter3d`.
    pub floor_verts: Vec<Chart3dGpuVertex>,
    /// Triangle indices for [`Self::floor_verts`].
    pub floor_indices: Vec<u32>,
    /// Opaque PBR vertices for active `Surface`, `Bar3d`, or `Scatter3d` geometry.
    pub opaque_verts: Vec<Chart3dGpuVertex>,
    /// Triangle indices for [`Self::opaque_verts`].
    pub opaque_indices: Vec<u32>,
    /// `true` when the active topology (`kind`, dims, `floor_projection`) changed and index buffers must be re-uploaded.
    pub indices_dirty: bool,
    heights_buf: Vec<f32>,
    last_topology: Option<(Chart3dKind, usize, usize, bool)>,
}

#[inline]
pub(crate) fn push_vert(out: &mut Vec<Chart3dGpuVertex>, v: Chart3dGpuVertex) -> u32 {
    let idx = out.len() as u32;
    out.push(v);
    idx
}

#[inline]
pub(crate) fn push_quad_verts(out: &mut Vec<Chart3dGpuVertex>, q: [Chart3dGpuVertex; 4]) -> u32 {
    let base = out.len() as u32;
    out.extend_from_slice(&q);
    base
}

#[inline]
pub(crate) fn push_quad_indices(indices: &mut Vec<u32>, base: u32) {
    indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// Rebuilds studio backdrop and camera-facing glass back walls/grid ribbons into `scratch`.
pub fn rebuild_chart3d_walls_into(scratch: &mut Chart3dMeshScratch, (bx, bz): (f32, f32)) {
    scratch.wall_verts.clear();
    scratch.wall_indices.clear();
    let bg_pts = [[-1.0_f32, -1.0, 0.0], [3.0, -1.0, 0.0], [-1.0, 3.0, 0.0]];
    for pos in bg_pts {
        let idx = push_vert(
            &mut scratch.wall_verts,
            Chart3dGpuVertex {
                pos,
                normal: [0.0, 0.0, 1.0],
                params: [0.0, 0.0, 1.0, -4.0],
            },
        );
        scratch.wall_indices.push(idx);
    }
    let planes: [([[f32; 3]; 4], f32); 3] = [
        (
            [
                [-0.5, 0.0, -0.5],
                [0.5, 0.0, -0.5],
                [0.5, 0.0, 0.5],
                [-0.5, 0.0, 0.5],
            ],
            0.075,
        ),
        (
            [
                [bx, 0.0, -0.5],
                [bx, 0.85, -0.5],
                [bx, 0.85, 0.5],
                [bx, 0.0, 0.5],
            ],
            0.048,
        ),
        (
            [
                [-0.5, 0.0, bz],
                [0.5, 0.0, bz],
                [0.5, 0.85, bz],
                [-0.5, 0.85, bz],
            ],
            0.058,
        ),
    ];
    for (corners, alpha) in planes {
        let q = corners.map(|pos| Chart3dGpuVertex {
            pos,
            normal: [0.0, 1.0, 0.0],
            params: [0.0, 0.0, alpha, -1.0],
        });
        let base = push_quad_verts(&mut scratch.wall_verts, q);
        push_quad_indices(&mut scratch.wall_indices, base);
    }
    emit_wall_grid_ribbons(scratch, (bx, bz));
}

fn emit_wall_grid_ribbons(scratch: &mut Chart3dMeshScratch, (bx, bz): (f32, f32)) {
    for i in 1..4 {
        let t = -0.5 + (i as f32) * 0.25;
        let hy = (i as f32) * 0.25 * 0.85;
        emit_ribbon(
            scratch,
            [t, 0.001, -0.5],
            [t, 0.001, 0.5],
            [0.0016, 0.0, 0.0],
            0.24,
        );
        emit_ribbon(
            scratch,
            [-0.5, 0.001, t],
            [0.5, 0.001, t],
            [0.0, 0.0, 0.0016],
            0.24,
        );
        emit_ribbon(
            scratch,
            [bx, 0.0, t],
            [bx, 0.85, t],
            [0.0, 0.0, 0.0016],
            0.24,
        );
        emit_ribbon(
            scratch,
            [bx, hy, -0.5],
            [bx, hy, 0.5],
            [0.0, 0.0016, 0.0],
            0.24,
        );
        emit_ribbon(
            scratch,
            [t, 0.0, bz],
            [t, 0.85, bz],
            [0.0016, 0.0, 0.0],
            0.24,
        );
        emit_ribbon(
            scratch,
            [-0.5, hy, bz],
            [0.5, hy, bz],
            [0.0, 0.0016, 0.0],
            0.24,
        );
    }
    let frame = [
        ([-0.5, 0.0, -bz], [0.5, 0.0, -bz], [0.0, 0.0, 0.0022]),
        ([-bx, 0.0, -0.5], [-bx, 0.0, 0.5], [0.0022, 0.0, 0.0]),
        ([-0.5, 0.0, bz], [0.5, 0.0, bz], [0.0, 0.0022, 0.0]),
        ([bx, 0.0, -0.5], [bx, 0.0, 0.5], [0.0, 0.0022, 0.0]),
        ([-0.5, 0.85, bz], [0.5, 0.85, bz], [0.0, 0.0022, 0.0]),
        ([bx, 0.85, -0.5], [bx, 0.85, 0.5], [0.0, 0.0022, 0.0]),
        ([bx, 0.0, bz], [bx, 0.85, bz], [0.0022, 0.0, 0.0]),
        ([bx, 0.0, -bz], [bx, 0.85, -bz], [0.0, 0.0, 0.0022]),
        ([-bx, 0.0, bz], [-bx, 0.85, bz], [0.0022, 0.0, 0.0]),
    ];
    for (a, b, perp) in frame {
        emit_ribbon(scratch, a, b, perp, 0.62);
    }
}

fn emit_ribbon(
    scratch: &mut Chart3dMeshScratch,
    a: [f32; 3],
    b: [f32; 3],
    p: [f32; 3],
    alpha: f32,
) {
    let corners = [
        [a[0] - p[0], a[1] - p[1], a[2] - p[2]],
        [a[0] + p[0], a[1] + p[1], a[2] + p[2]],
        [b[0] + p[0], b[1] + p[1], b[2] + p[2]],
        [b[0] - p[0], b[1] - p[1], b[2] - p[2]],
    ];
    let q = corners.map(|pos| Chart3dGpuVertex {
        pos,
        normal: [0.0, 1.0, 0.0],
        params: [0.0, 0.0, alpha, -1.0],
    });
    let base = push_quad_verts(&mut scratch.wall_verts, q);
    push_quad_indices(&mut scratch.wall_indices, base);
}

pub(crate) fn emit_floor_shadow_verts(
    scratch: &mut Chart3dMeshScratch,
    cx: f32,
    cz: f32,
    rx: f32,
    rz: f32,
    alpha: f32,
    build_indices: bool,
) {
    let corners = [
        ([cx - rx, 0.002, cz - rz], [0.0_f32, 0.0]),
        ([cx + rx, 0.002, cz - rz], [1.0, 0.0]),
        ([cx + rx, 0.002, cz + rz], [1.0, 1.0]),
        ([cx - rx, 0.002, cz + rz], [0.0, 1.0]),
    ];
    let q = corners.map(|(pos, uv)| Chart3dGpuVertex {
        pos,
        normal: [0.0, 1.0, 0.0],
        params: [uv[0], uv[1], alpha, -2.0],
    });
    let base = push_quad_verts(&mut scratch.floor_verts, q);
    if build_indices {
        push_quad_indices(&mut scratch.floor_indices, base);
    }
}

/// Rebuilds only data-series vertices (and indices iff topology changed) into `scratch`.
pub fn rebuild_chart3d_data_into(
    scratch: &mut Chart3dMeshScratch,
    spec: &Chart3dSpec,
    dataset: &Chart3dDataset,
    y_bounds: (f64, f64),
) {
    let floor = spec.floor_projection.is_visible();
    let topo_key = match dataset {
        Chart3dDataset::Surface(s) => (Chart3dKind::Surface, s.nx, s.nz, floor),
        Chart3dDataset::Bar3d(b) => (Chart3dKind::Bar3d, b.rows, b.cols, floor),
        Chart3dDataset::Scatter3d(sc) => (
            Chart3dKind::Scatter3d,
            sc.xs.len().min(sc.ys.len()).min(sc.zs.len()),
            0,
            floor,
        ),
    };
    let rebuild_idx = scratch.last_topology != Some(topo_key);
    scratch.last_topology = Some(topo_key);
    scratch.indices_dirty = rebuild_idx;
    scratch.opaque_verts.clear();
    scratch.floor_verts.clear();
    if rebuild_idx {
        scratch.opaque_indices.clear();
        scratch.floor_indices.clear();
    }

    match dataset {
        Chart3dDataset::Surface(s) => build_surface_into(scratch, s, y_bounds, rebuild_idx),
        Chart3dDataset::Bar3d(b) => build_bars_into(scratch, b, y_bounds, floor, rebuild_idx),
        Chart3dDataset::Scatter3d(sc) => {
            build_scatter_into(scratch, sc, y_bounds, floor, rebuild_idx);
        }
    }
}

fn build_surface_into(
    scratch: &mut Chart3dMeshScratch,
    s: &Surface3dData,
    (v_min, v_max): (f64, f64),
    rebuild_idx: bool,
) {
    if s.nx < 2 || s.nz < 2 {
        return;
    }
    let span = (v_max - v_min).max(1e-9);
    let total = s.nx * s.nz;
    scratch.heights_buf.resize(total, 0.0);
    for (i, h) in scratch.heights_buf.iter_mut().enumerate() {
        let val = s.y_values.get(i).copied().unwrap_or(v_min);
        *h = ((val - v_min) / span).clamp(0.0, 1.0) as f32;
    }

    let (nx, nz) = (s.nx, s.nz);
    let (cw, ch) = ((nx - 1) as f32, (nz - 1) as f32);
    let (dx_w, dz_w) = (1.0 / cw, 1.0 / ch);
    scratch.opaque_verts.reserve(total);
    let heights = &scratch.heights_buf;
    for iz in 0..nz {
        let vz = iz as f32 / ch;
        let wz = vz - 0.5;
        let (z0, z1) = (iz.saturating_sub(1), (iz + 1).min(nz - 1));
        let dz = (z1 - z0).max(1) as f32 * dz_w;
        for ix in 0..nx {
            let idx = iz * nx + ix;
            let vx = ix as f32 / cw;
            let (x0, x1) = (ix.saturating_sub(1), (ix + 1).min(nx - 1));
            let dx = (x1 - x0).max(1) as f32 * dx_w;
            let t = heights[idx];
            let hx = (heights[iz * nx + x1] - heights[iz * nx + x0]) * 0.85;
            let hz = (heights[z1 * nx + ix] - heights[z0 * nx + ix]) * 0.85;
            let (ny_raw, nx_raw, nz_raw) = (dx * dz, -hx * dz, -hz * dx);
            let len = (nx_raw * nx_raw + ny_raw * ny_raw + nz_raw * nz_raw)
                .sqrt()
                .max(1e-6);
            let h_avg = (heights[iz * nx + x0]
                + heights[iz * nx + x1]
                + heights[z0 * nx + ix]
                + heights[z1 * nx + ix])
                * 0.25;
            let ao = (0.89 + 0.11 * t - (h_avg - t).max(0.0) * 1.45).clamp(0.76, 1.0);
            scratch.opaque_verts.push(Chart3dGpuVertex {
                pos: [vx - 0.5, t * 0.85, wz],
                normal: [nx_raw / len, ny_raw / len, nz_raw / len],
                params: [vx * cw, vz * ch, t, ao],
            });
        }
    }
    if rebuild_idx {
        scratch.opaque_indices.reserve((nx - 1) * (nz - 1) * 6);
        let nx_u = nx as u32;
        for iz in 0..(nz - 1) {
            for ix in 0..(nx - 1) {
                let i00 = (iz * nx + ix) as u32;
                scratch.opaque_indices.extend_from_slice(&[
                    i00,
                    i00 + 1,
                    i00 + nx_u + 1,
                    i00,
                    i00 + nx_u + 1,
                    i00 + nx_u,
                ]);
            }
        }
    }
}

/// Convenience snapshot builder returning owned byte/index buffers for offline/test inspection.
pub fn build_chart3d_gpu_mesh(
    spec: &Chart3dSpec,
    dataset: &Chart3dDataset,
    back_signs: (f32, f32),
    _is_dark: bool,
) -> Chart3dGpuMesh {
    let mut scratch = Chart3dMeshScratch::default();
    rebuild_chart3d_walls_into(&mut scratch, back_signs);
    let bounds = spec
        .y_domain
        .unwrap_or_else(|| dataset_value_bounds(dataset));
    rebuild_chart3d_data_into(&mut scratch, spec, dataset, bounds);
    let mut alpha_verts = bytemuck::cast_slice(&scratch.wall_verts).to_vec();
    let mut alpha_indices = scratch.wall_indices;
    if !scratch.floor_verts.is_empty() && !scratch.floor_indices.is_empty() {
        let base = (alpha_verts.len() / std::mem::size_of::<Chart3dGpuVertex>()) as u32;
        alpha_verts.extend_from_slice(bytemuck::cast_slice(&scratch.floor_verts));
        alpha_indices.extend(scratch.floor_indices.into_iter().map(|i| base + i));
    }
    Chart3dGpuMesh {
        opaque_verts: bytemuck::cast_slice(&scratch.opaque_verts).to_vec(),
        opaque_indices: scratch.opaque_indices,
        alpha_verts,
        alpha_indices,
    }
}
