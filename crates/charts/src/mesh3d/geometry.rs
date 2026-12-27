//! Reusable 3D GPU mesh scratch buffers and low-level vertex/index emission primitives.

use crate::chart3d_model::Chart3dKind;
use crate::shader3d_wgsl::Chart3dGpuVertex;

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
    pub(crate) heights_buf: Vec<f32>,
    pub(crate) last_topology: Option<(Chart3dKind, usize, usize, bool)>,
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

#[derive(Clone, Copy)]
pub(crate) struct FloorShadowQuad {
    pub(crate) center: [f32; 2],
    pub(crate) radii: [f32; 2],
    pub(crate) alpha: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct MeshBuildFlags {
    pub(crate) emit_floor_shadows: bool,
    pub(crate) rebuild_indices: bool,
}

pub(crate) fn emit_floor_shadow_verts(
    scratch: &mut Chart3dMeshScratch,
    quad: FloorShadowQuad,
    build_indices: bool,
) {
    let FloorShadowQuad {
        center: [cx, cz],
        radii: [rx, rz],
        alpha,
    } = quad;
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
