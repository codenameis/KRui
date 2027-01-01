//! Zero-allocation 3D GPU primitive builders for chamfered `Bar3d` columns and subdivided `Scatter3d` icospheres.

use crate::chart3d_model::{Bar3dData, Scatter3dData};
use crate::mesh3d_geometry::{
    Chart3dMeshScratch, FloorShadowQuad, MeshBuildFlags, emit_floor_shadow_verts,
    push_quad_indices, push_quad_verts, push_vert,
};
use crate::render_3d_pick::slice_bounds_f64;
use crate::shader3d_wgsl::Chart3dGpuVertex;
use std::collections::HashMap;
use std::sync::OnceLock;

static ICOSPHERE_TEMPLATE: OnceLock<(Vec<[f32; 3]>, Vec<u32>)> = OnceLock::new();

pub(crate) fn build_bars_into(
    scratch: &mut Chart3dMeshScratch,
    b: &Bar3dData,
    (v_min, v_max): (f64, f64),
    flags: MeshBuildFlags,
) {
    let (rows, cols) = (b.rows(), b.cols());
    if rows == 0 || cols == 0 {
        return;
    }
    let span = (v_max - v_min).max(1e-9);
    let hw = 0.34 / cols.max(1) as f32;
    let hd = 0.34 / rows.max(1) as f32;
    let cham = hw.min(hd) * 0.14;

    for r in 0..rows {
        for c in 0..cols {
            let val = b.values().get(r * cols + c).copied().unwrap_or(0.0);
            let t = if val.is_finite() {
                ((val - v_min) / span).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            let cx = ((c as f32 + 0.5) / cols as f32) - 0.5;
            let cz = ((r as f32 + 0.5) / rows as f32) - 0.5;
            if flags.emit_floor_shadows {
                emit_floor_shadow_verts(
                    scratch,
                    FloorShadowQuad {
                        center: [cx, cz],
                        radii: [hw * 1.48, hd * 1.48],
                        alpha: 0.34,
                    },
                    flags.rebuild_indices,
                );
            }
            let h = t.max(0.03) * 0.85;
            emit_chamfered_bar(scratch, (cx, cz, hw, hd, h, cham), t, flags.rebuild_indices);
        }
    }
}

fn emit_chamfered_bar(
    scratch: &mut Chart3dMeshScratch,
    (cx, cz, hw, hd, h, cham): (f32, f32, f32, f32, f32, f32),
    t: f32,
    rebuild_idx: bool,
) {
    let hc = (h - cham * 0.72).max(h * 0.65);
    let (ox0, ox1, oz0, oz1) = (cx - hw, cx + hw, cz - hd, cz + hd);
    let (ix0, ix1, iz0, iz1) = (ox0 + cham, ox1 - cham, oz0 + cham, oz1 - cham);
    let top_q = [[ix0, h, iz0], [ix1, h, iz0], [ix1, h, iz1], [ix0, h, iz1]];
    emit_bar_quad(
        scratch,
        top_q,
        [0.0, 1.0, 0.0],
        (t, t),
        (1.0, 1.0),
        rebuild_idx,
    );
    emit_bar_sides(scratch, (ox0, ox1, oz0, oz1, hc), t, rebuild_idx);
    emit_bar_chamfers(
        scratch,
        (ox0, ox1, oz0, oz1),
        (ix0, ix1, iz0, iz1),
        (hc, h),
        t,
        rebuild_idx,
    );
}

fn emit_bar_sides(
    scratch: &mut Chart3dMeshScratch,
    (ox0, ox1, oz0, oz1, hc): (f32, f32, f32, f32, f32),
    t: f32,
    rebuild_idx: bool,
) {
    let sides = [
        (
            [
                [ox0, 0.0, oz1],
                [ox1, 0.0, oz1],
                [ox1, hc, oz1],
                [ox0, hc, oz1],
            ],
            [0.0, 0.0, 1.0],
        ),
        (
            [
                [ox1, 0.0, oz0],
                [ox0, 0.0, oz0],
                [ox0, hc, oz0],
                [ox1, hc, oz0],
            ],
            [0.0, 0.0, -1.0],
        ),
        (
            [
                [ox1, 0.0, oz1],
                [ox1, 0.0, oz0],
                [ox1, hc, oz0],
                [ox1, hc, oz1],
            ],
            [1.0, 0.0, 0.0],
        ),
        (
            [
                [ox0, 0.0, oz0],
                [ox0, 0.0, oz1],
                [ox0, hc, oz1],
                [ox0, hc, oz0],
            ],
            [-1.0, 0.0, 0.0],
        ),
    ];
    for (q, n) in sides {
        emit_bar_quad(scratch, q, n, (t * 0.78, t), (0.74, 0.98), rebuild_idx);
    }
}

fn emit_bar_chamfers(
    scratch: &mut Chart3dMeshScratch,
    (ox0, ox1, oz0, oz1): (f32, f32, f32, f32),
    (ix0, ix1, iz0, iz1): (f32, f32, f32, f32),
    (hc, h): (f32, f32),
    t: f32,
    rebuild_idx: bool,
) {
    let inv_s2 = std::f32::consts::FRAC_1_SQRT_2;
    let chamfers = [
        (
            [[ox0, hc, oz1], [ox1, hc, oz1], [ix1, h, iz1], [ix0, h, iz1]],
            [0.0, inv_s2, inv_s2],
        ),
        (
            [[ox1, hc, oz0], [ox0, hc, oz0], [ix0, h, iz0], [ix1, h, iz0]],
            [0.0, inv_s2, -inv_s2],
        ),
        (
            [[ox1, hc, oz1], [ox1, hc, oz0], [ix1, h, iz0], [ix1, h, iz1]],
            [inv_s2, inv_s2, 0.0],
        ),
        (
            [[ox0, hc, oz0], [ox0, hc, oz1], [ix0, h, iz1], [ix0, h, iz0]],
            [-inv_s2, inv_s2, 0.0],
        ),
    ];
    for (q, n) in chamfers {
        emit_bar_quad(scratch, q, n, (t, t), (0.98, 1.0), rebuild_idx);
    }
}

fn emit_bar_quad(
    scratch: &mut Chart3dMeshScratch,
    corners: [[f32; 3]; 4],
    normal: [f32; 3],
    (t_lo, t_hi): (f32, f32),
    (ao_lo, ao_hi): (f32, f32),
    rebuild_idx: bool,
) {
    let uv = [[0.0_f32, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let mut q = [Chart3dGpuVertex::default(); 4];
    for i in 0..4 {
        let is_hi = i >= 2;
        q[i] = Chart3dGpuVertex {
            pos: corners[i],
            normal,
            params: [
                uv[i][0],
                uv[i][1],
                if is_hi { t_hi } else { t_lo },
                if is_hi { ao_hi } else { ao_lo },
            ],
        };
    }
    let base = push_quad_verts(&mut scratch.opaque_verts, q);
    if rebuild_idx {
        push_quad_indices(&mut scratch.opaque_indices, base);
    }
}

pub(crate) fn build_scatter_into(
    scratch: &mut Chart3dMeshScratch,
    sc: &Scatter3dData,
    (v_min, v_max): (f64, f64),
    flags: MeshBuildFlags,
) {
    let (x0, x1) = slice_bounds_f64(sc.xs());
    let (z0, z1) = slice_bounds_f64(sc.zs());
    let norm_axis = |v: f64, lo: f64, hi: f64| -> f64 {
        let diff = hi - lo;
        let t = if diff.is_finite() {
            (v - lo) / diff.max(1e-9)
        } else {
            (v * 0.5 - lo * 0.5) / (hi * 0.5 - lo * 0.5).max(1e-9)
        };
        if t.is_finite() { t } else { 0.0 }
    };
    let (ico_v, ico_i) = ICOSPHERE_TEMPLATE.get_or_init(build_unit_icosphere_template);
    let n = sc.len();
    let sphere_r = 0.023_f32;

    for i in 0..n {
        let (rx, ry, rz) = (sc.xs()[i], sc.ys()[i], sc.zs()[i]);
        let nx = if rx.is_finite() {
            (norm_axis(rx, x0, x1) - 0.5) as f32
        } else {
            0.0
        };
        let nz = if rz.is_finite() {
            (norm_axis(rz, z0, z1) - 0.5) as f32
        } else {
            0.0
        };
        let t = if ry.is_finite() {
            norm_axis(ry, v_min, v_max).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let ny = t * 0.85;
        if flags.emit_floor_shadows {
            emit_floor_shadow_verts(
                scratch,
                FloorShadowQuad {
                    center: [nx, nz],
                    radii: [0.028, 0.028],
                    alpha: 0.30,
                },
                flags.rebuild_indices,
            );
        }
        emit_cylinder_stem(
            scratch,
            nx,
            nz,
            (ny - sphere_r * 0.5).max(0.0041),
            flags.rebuild_indices,
        );
        let base = scratch.opaque_verts.len() as u32;
        for &nv in ico_v {
            let _ = push_vert(
                &mut scratch.opaque_verts,
                Chart3dGpuVertex {
                    pos: [
                        nx + nv[0] * sphere_r,
                        ny + nv[1] * sphere_r,
                        nz + nv[2] * sphere_r,
                    ],
                    normal: nv,
                    params: [0.5, 0.5, t, 0.96],
                },
            );
        }
        if flags.rebuild_indices {
            for &idx in ico_i {
                scratch.opaque_indices.push(base + idx);
            }
        }
    }
}

fn emit_cylinder_stem(
    scratch: &mut Chart3dMeshScratch,
    cx: f32,
    cz: f32,
    y_top: f32,
    rebuild_idx: bool,
) {
    let sides = 8_usize;
    let r = 0.0022_f32;
    let base = scratch.opaque_verts.len() as u32;
    for s in 0..sides {
        let ang = (s as f32 / sides as f32) * std::f32::consts::TAU;
        let (sa, ca) = ang.sin_cos();
        let n = [ca, 0.0, sa];
        let _ = push_vert(
            &mut scratch.opaque_verts,
            Chart3dGpuVertex {
                pos: [cx + ca * r, 0.002, cz + sa * r],
                normal: n,
                params: [0.5, 0.5, 0.0, -0.84],
            },
        );
        let _ = push_vert(
            &mut scratch.opaque_verts,
            Chart3dGpuVertex {
                pos: [cx + ca * r, y_top, cz + sa * r],
                normal: n,
                params: [0.5, 0.5, 0.0, -0.94],
            },
        );
    }
    if rebuild_idx {
        for s in 0..sides {
            let next = (s + 1) % sides;
            let (b0, t0) = (base + (s * 2) as u32, base + (s * 2 + 1) as u32);
            let (b1, t1) = (base + (next * 2) as u32, base + (next * 2 + 1) as u32);
            scratch
                .opaque_indices
                .extend_from_slice(&[b0, b1, t1, b0, t1, t0]);
        }
    }
}

fn build_unit_icosphere_template() -> (Vec<[f32; 3]>, Vec<u32>) {
    let phi = (1.0 + 5.0_f32.sqrt()) * 0.5;
    let raw = [
        [-1.0, phi, 0.0],
        [1.0, phi, 0.0],
        [-1.0, -phi, 0.0],
        [1.0, -phi, 0.0],
        [0.0, -1.0, phi],
        [0.0, 1.0, phi],
        [0.0, -1.0, -phi],
        [0.0, 1.0, -phi],
        [phi, 0.0, -1.0],
        [phi, 0.0, 1.0],
        [-phi, 0.0, -1.0],
        [-phi, 0.0, 1.0],
    ];
    let mut verts: Vec<[f32; 3]> = raw.into_iter().map(norm_vec3).collect();
    let mut tris: Vec<[u32; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    let mut mid_cache = HashMap::<(u32, u32), u32>::new();
    let mut next = Vec::with_capacity(tris.len() * 4);
    for [a, b, c] in tris.drain(..) {
        let ab = midpoint_idx(&mut verts, &mut mid_cache, a, b);
        let bc = midpoint_idx(&mut verts, &mut mid_cache, b, c);
        let ca = midpoint_idx(&mut verts, &mut mid_cache, c, a);
        next.extend_from_slice(&[[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
    }
    (
        verts,
        next.into_iter().flat_map(|t| t.into_iter()).collect(),
    )
}

fn midpoint_idx(
    verts: &mut Vec<[f32; 3]>,
    cache: &mut HashMap<(u32, u32), u32>,
    a: u32,
    b: u32,
) -> u32 {
    let key = if a < b { (a, b) } else { (b, a) };
    if let Some(&idx) = cache.get(&key) {
        return idx;
    }
    let idx = verts.len() as u32;
    let (va, vb) = (verts[a as usize], verts[b as usize]);
    verts.push(norm_vec3([
        (va[0] + vb[0]) * 0.5,
        (va[1] + vb[1]) * 0.5,
        (va[2] + vb[2]) * 0.5,
    ]));
    cache.insert(key, idx);
    idx
}

#[inline]
fn norm_vec3(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
    [v[0] / len, v[1] / len, v[2] / len]
}
