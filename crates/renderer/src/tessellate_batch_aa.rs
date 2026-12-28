//! Physical-pixel 3-strip AA fringe ribbons for batched 2D `<canvas>` lines & polylines.

use crate::ATLAS_SIZE;
use crate::tessellate_vertex::{GpuVertex, to_ndc};
use lyon_tessellation::VertexBuffers;

const SOLID_WHITE_UV: [f32; 2] = [1.5 / ATLAS_SIZE as f32, 1.5 / ATLAS_SIZE as f32];
const MAX_MITER_SCALE: f32 = 2.0;

/// Computes `(core_half_px, feather_px, alpha_scale)` conserving subpixel line coverage.
pub(crate) fn aa_stroke_profile(line_width: f32, scale: f32) -> (f32, f32, f32) {
    let w_phys = if line_width.is_finite() && scale.is_finite() {
        (line_width * scale).max(0.0)
    } else {
        0.0
    };
    let core_half = ((w_phys - 1.0) * 0.5).max(0.04);
    let alpha_scale = (w_phys / (2.0 * core_half + 1.0)).clamp(0.0, 1.0);
    (core_half, 1.0, alpha_scale)
}

#[inline]
fn push_vert(
    mesh: &mut VertexBuffers<GpuVertex, u32>,
    p: [f32; 2],
    col: [f32; 4],
    (vw, vh): (f32, f32),
) -> u32 {
    let idx = mesh.vertices.len() as u32;
    mesh.vertices.push(GpuVertex {
        position: to_ndc(p[0], p[1], vw, vh),
        uv: SOLID_WHITE_UV,
        color: col,
    });
    idx
}

#[inline]
fn transparent(mut c: [f32; 4]) -> [f32; 4] {
    c[3] = 0.0;
    c
}

/// Emits a single AA segment (`outer_L[0] -> core_L -> core_R -> outer_R[0]`) with feathered caps.
pub(crate) fn emit_aa_phys_segment(
    mesh: &mut VertexBuffers<GpuVertex, u32>,
    p1: [f32; 2],
    p2: [f32; 2],
    (core_half, feather, extend): (f32, f32, bool),
    cols: ([f32; 4], [f32; 4]),
    vp: (f32, f32),
) {
    if !(p1[0].is_finite() && p1[1].is_finite() && p2[0].is_finite() && p2[1].is_finite()) {
        return;
    }
    let (dx, dy) = (p2[0] - p1[0], p2[1] - p1[1]);
    let len = dx.hypot(dy);
    if !(len.is_finite() && len > 1e-4) {
        return;
    }
    let (ux, uy) = (dx / len, dy / len);
    let eff_feather = if (dx.abs() < 1e-3 || dy.abs() < 1e-3) && core_half >= 0.05 {
        feather.min(0.5)
    } else {
        feather
    };
    let ex = if extend { core_half } else { 0.0 };
    let a = [p1[0] - ux * ex, p1[1] - uy * ex];
    let b = [p2[0] + ux * ex, p2[1] + uy * ex];
    let n = [-uy, ux];
    let i0 = emit_station(mesh, a, n, (core_half, eff_feather), cols.0, vp);
    let i1 = emit_station(mesh, b, n, (core_half, eff_feather), cols.1, vp);
    connect_stations(mesh, i0, i1);
    emit_cap_start(
        mesh,
        a,
        ([ux, uy], n),
        (core_half, eff_feather),
        CapStyle {
            base: i0,
            col: cols.0,
            vp,
        },
    );
    emit_cap_end(
        mesh,
        b,
        ([ux, uy], n),
        (core_half, eff_feather),
        CapStyle {
            base: i1,
            col: cols.1,
            vp,
        },
    );
}

/// End-cap treatment at the start or end of an AA polyline strip.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EndCapKind {
    Butt,
    Square,
    Seam,
}

/// Emits a connected miter-clamped AA polyline, breaking cleanly into sub-strips on hairpins.
pub(crate) fn emit_aa_polyline_run(
    mesh: &mut VertexBuffers<GpuVertex, u32>,
    pts: &[[f32; 2]],
    cols: &[[f32; 4]],
    (core_half, feather, extend): (f32, f32, bool),
    vp: (f32, f32),
) {
    let cap = if extend {
        EndCapKind::Square
    } else {
        EndCapKind::Butt
    };
    emit_aa_polyline_run_caps(mesh, pts, cols, (core_half, feather, cap, cap), vp);
}

/// Emits an AA polyline run with independent start/end cap modes (`Seam` omits cap feathering).
pub(crate) fn emit_aa_polyline_run_caps(
    mesh: &mut VertexBuffers<GpuVertex, u32>,
    pts: &[[f32; 2]],
    cols: &[[f32; 4]],
    (core_half, feather, start_cap, end_cap): (f32, f32, EndCapKind, EndCapKind),
    vp: (f32, f32),
) {
    let (f_pts, f_cols) = filter_consecutive_points(pts, cols);
    if f_pts.len() < 2 {
        return;
    }
    let mut start = 0_usize;
    for i in 1..(f_pts.len() - 1) {
        let u0 = unit_vec(f_pts[i - 1], f_pts[i]);
        let u1 = unit_vec(f_pts[i], f_pts[i + 1]);
        if u0[0] * u1[0] + u0[1] * u1[1] <= -0.25 {
            let s_cap = if start == 0 {
                start_cap
            } else {
                EndCapKind::Butt
            };
            emit_smooth_strip(
                mesh,
                &f_pts[start..=i],
                &f_cols[start..=i],
                (core_half, feather, s_cap, EndCapKind::Butt),
                vp,
            );
            start = i;
        }
    }
    let s_cap = if start == 0 {
        start_cap
    } else {
        EndCapKind::Butt
    };
    emit_smooth_strip(
        mesh,
        &f_pts[start..],
        &f_cols[start..],
        (core_half, feather, s_cap, end_cap),
        vp,
    );
}

fn filter_consecutive_points(
    pts: &[[f32; 2]],
    cols: &[[f32; 4]],
) -> (Vec<[f32; 2]>, Vec<[f32; 4]>) {
    let n = pts.len().min(cols.len());
    let mut out_p: Vec<[f32; 2]> = Vec::with_capacity(n);
    let mut out_c = Vec::with_capacity(n);
    for i in 0..n {
        if !(pts[i][0].is_finite() && pts[i][1].is_finite()) {
            continue;
        }
        if let Some(&prev) = out_p.last()
            && (pts[i][0] - prev[0]).hypot(pts[i][1] - prev[1]) <= 1e-3
        {
            continue;
        }
        out_p.push(pts[i]);
        out_c.push(cols[i]);
    }
    (out_p, out_c)
}

#[inline]
fn unit_vec(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l = dx.hypot(dy).max(1e-6);
    [dx / l, dy / l]
}

fn emit_smooth_strip(
    mesh: &mut VertexBuffers<GpuVertex, u32>,
    pts: &[[f32; 2]],
    cols: &[[f32; 4]],
    (core_half, feather, start_cap, end_cap): (f32, f32, EndCapKind, EndCapKind),
    vp: (f32, f32),
) {
    if pts.len() < 2 {
        return;
    }
    let last = pts.len() - 1;
    let u_first = unit_vec(pts[0], pts[1]);
    let u_last = unit_vec(pts[last - 1], pts[last]);
    let ex0 = if start_cap == EndCapKind::Square {
        core_half
    } else {
        0.0
    };
    let ex1 = if end_cap == EndCapKind::Square {
        core_half
    } else {
        0.0
    };
    let p_first = [pts[0][0] - u_first[0] * ex0, pts[0][1] - u_first[1] * ex0];
    let p_last = [
        pts[last][0] + u_last[0] * ex1,
        pts[last][1] + u_last[1] * ex1,
    ];

    let n0 = [-u_first[1], u_first[0]];
    let f0 = axis_feather(pts[0], pts[1], core_half, feather);
    let mut prev_idx = emit_station(mesh, p_first, n0, (core_half, f0), cols[0], vp);
    if start_cap != EndCapKind::Seam {
        emit_cap_start(
            mesh,
            p_first,
            (u_first, n0),
            (core_half, f0),
            CapStyle {
                base: prev_idx,
                col: cols[0],
                vp,
            },
        );
    }

    for i in 1..last {
        let ua = unit_vec(pts[i - 1], pts[i]);
        let ub = unit_vec(pts[i], pts[i + 1]);
        let na = [-ua[1], ua[0]];
        let nb = [-ub[1], ub[0]];
        let sum = [na[0] + nb[0], na[1] + nb[1]];
        let sum_len = sum[0].hypot(sum[1]);
        let (n_miter, miter_scale) = if sum_len > 1e-4 {
            let nm = [sum[0] / sum_len, sum[1] / sum_len];
            let cos_h = (nm[0] * na[0] + nm[1] * na[1]).max(0.25);
            (nm, (1.0 / cos_h).min(MAX_MITER_SCALE))
        } else {
            (na, 1.0)
        };
        let cur_idx = emit_station(
            mesh,
            pts[i],
            n_miter,
            (core_half * miter_scale, feather * miter_scale),
            cols[i],
            vp,
        );
        connect_stations(mesh, prev_idx, cur_idx);
        prev_idx = cur_idx;
    }

    let nl = [-u_last[1], u_last[0]];
    let fl = axis_feather(pts[last - 1], pts[last], core_half, feather);
    let end_idx = emit_station(mesh, p_last, nl, (core_half, fl), cols[last], vp);
    connect_stations(mesh, prev_idx, end_idx);
    if end_cap != EndCapKind::Seam {
        emit_cap_end(
            mesh,
            p_last,
            (u_last, nl),
            (core_half, fl),
            CapStyle {
                base: end_idx,
                col: cols[last],
                vp,
            },
        );
    }
}

#[inline]
fn axis_feather(a: [f32; 2], b: [f32; 2], core_half: f32, feather: f32) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    if (dx.abs() < 1e-3 || dy.abs() < 1e-3) && core_half >= 0.05 {
        feather.min(0.5)
    } else {
        feather
    }
}

fn emit_station(
    mesh: &mut VertexBuffers<GpuVertex, u32>,
    p: [f32; 2],
    n: [f32; 2],
    (core_half, feather): (f32, f32),
    col: [f32; 4],
    vp: (f32, f32),
) -> u32 {
    let outer = core_half + feather;
    let clear = transparent(col);
    let base = push_vert(mesh, [p[0] - n[0] * outer, p[1] - n[1] * outer], clear, vp);
    push_vert(
        mesh,
        [p[0] - n[0] * core_half, p[1] - n[1] * core_half],
        col,
        vp,
    );
    push_vert(
        mesh,
        [p[0] + n[0] * core_half, p[1] + n[1] * core_half],
        col,
        vp,
    );
    push_vert(mesh, [p[0] + n[0] * outer, p[1] + n[1] * outer], clear, vp);
    base
}

fn connect_stations(mesh: &mut VertexBuffers<GpuVertex, u32>, a: u32, b: u32) {
    for k in 0..3 {
        let (o0, o1) = (a + k, b + k);
        mesh.indices
            .extend_from_slice(&[o0, o1, o1 + 1, o0, o1 + 1, o0 + 1]);
    }
}

#[derive(Clone, Copy)]
struct CapStyle {
    base: u32,
    col: [f32; 4],
    vp: (f32, f32),
}

fn emit_cap_start(
    mesh: &mut VertexBuffers<GpuVertex, u32>,
    p: [f32; 2],
    (u, n): ([f32; 2], [f32; 2]),
    (core_half, feather): (f32, f32),
    cap: CapStyle,
) {
    let CapStyle { base, col, vp } = cap;
    if feather <= 1e-4 {
        return;
    }
    let clear = transparent(col);
    let cp = [p[0] - u[0] * feather, p[1] - u[1] * feather];
    let cl = push_vert(
        mesh,
        [cp[0] - n[0] * core_half, cp[1] - n[1] * core_half],
        clear,
        vp,
    );
    let cr = push_vert(
        mesh,
        [cp[0] + n[0] * core_half, cp[1] + n[1] * core_half],
        clear,
        vp,
    );
    mesh.indices.extend_from_slice(&[
        base,
        base + 1,
        cl,
        base + 1,
        base + 2,
        cr,
        base + 1,
        cr,
        cl,
        base + 2,
        base + 3,
        cr,
    ]);
}

fn emit_cap_end(
    mesh: &mut VertexBuffers<GpuVertex, u32>,
    p: [f32; 2],
    (u, n): ([f32; 2], [f32; 2]),
    (core_half, feather): (f32, f32),
    cap: CapStyle,
) {
    let CapStyle { base, col, vp } = cap;
    if feather <= 1e-4 {
        return;
    }
    let clear = transparent(col);
    let cp = [p[0] + u[0] * feather, p[1] + u[1] * feather];
    let cl = push_vert(
        mesh,
        [cp[0] - n[0] * core_half, cp[1] - n[1] * core_half],
        clear,
        vp,
    );
    let cr = push_vert(
        mesh,
        [cp[0] + n[0] * core_half, cp[1] + n[1] * core_half],
        clear,
        vp,
    );
    mesh.indices.extend_from_slice(&[
        base,
        cl,
        base + 1,
        base + 1,
        cl,
        cr,
        base + 1,
        cr,
        base + 2,
        base + 2,
        cr,
        base + 3,
    ]);
}

pub(crate) fn emit_phys_segment(
    mesh: &mut VertexBuffers<GpuVertex, u32>,
    p1: [f32; 2],
    p2: [f32; 2],
    (half_w, extend): (f32, bool),
    cols: ([f32; 4], [f32; 4]),
    vp: (f32, f32),
) {
    let (core_half, alpha_scale) = if half_w < 0.55 {
        (0.04, (half_w / 0.55).clamp(0.15, 1.0))
    } else {
        ((half_w - 0.5).max(0.04), 1.0)
    };
    let c0 = [cols.0[0], cols.0[1], cols.0[2], cols.0[3] * alpha_scale];
    let c1 = [cols.1[0], cols.1[1], cols.1[2], cols.1[3] * alpha_scale];
    emit_aa_phys_segment(mesh, p1, p2, (core_half, 1.0, extend), (c0, c1), vp);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagonal_polyline_emits_core_and_zero_alpha_fringe_vertices() {
        let mut mesh = VertexBuffers::new();
        let pts = [[20.0, 20.0], [100.0, 75.0], [180.0, 40.0]];
        let col = [0.2, 0.5, 0.9, 1.0];
        let cols = [col; 3];
        let (core, feather, _) = aa_stroke_profile(2.0, 1.0);
        emit_aa_polyline_run(
            &mut mesh,
            &pts,
            &cols,
            (core, feather, true),
            (256.0, 256.0),
        );
        assert!(mesh.vertices.iter().any(|v| v.color[3] > 0.9));
        assert!(mesh.vertices.iter().any(|v| v.color[3] == 0.0));
        assert!(!mesh.indices.is_empty());
        assert!(
            mesh.vertices
                .iter()
                .all(|v| v.position[0].is_finite() && v.position[1].is_finite())
        );
    }

    #[test]
    fn acute_hairpin_reversal_clamps_without_miter_spike() {
        let mut mesh = VertexBuffers::new();
        let pts = [[10.0, 10.0], [60.0, 12.0], [11.0, 10.5]];
        let cols = [[1.0, 0.2, 0.2, 1.0]; 3];
        emit_aa_polyline_run(&mut mesh, &pts, &cols, (0.8, 1.0, true), (200.0, 200.0));
        assert!(!mesh.indices.is_empty());
        for v in &mesh.vertices {
            let px = (v.position[0] + 1.0) * 0.5 * 200.0;
            let py = (1.0 - v.position[1]) * 0.5 * 200.0;
            assert!(px.is_finite() && py.is_finite());
            assert!((5.0..=65.0).contains(&px), "unexpected X excursion {px}");
            assert!((5.0..=17.0).contains(&py), "unexpected Y excursion {py}");
        }
    }

    #[test]
    fn butt_cap_does_not_extend_beyond_endpoints() {
        let mut mesh = VertexBuffers::new();
        let pts = [[20.0, 50.0], [80.0, 50.0]];
        let cols = [[1.0, 1.0, 1.0, 1.0]; 2];
        emit_aa_polyline_run(&mut mesh, &pts, &cols, (5.0, 1.0, false), (100.0, 100.0));
        let min_x = mesh
            .vertices
            .iter()
            .map(|v| (v.position[0] + 1.0) * 0.5 * 100.0)
            .fold(f32::INFINITY, f32::min);
        let max_x = mesh
            .vertices
            .iter()
            .map(|v| (v.position[0] + 1.0) * 0.5 * 100.0)
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(min_x >= 18.9, "butt start extended too far left: {min_x}");
        assert!(max_x <= 81.1, "butt end extended too far right: {max_x}");
    }
}
