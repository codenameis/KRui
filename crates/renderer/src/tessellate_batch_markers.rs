//! Fast-path direct vertex tessellation for batched canvas point markers (`wgpu`).

use crate::ATLAS_SIZE;
use crate::tessellate_batch_aa::emit_phys_segment;
use crate::tessellate_vertex::{
    GpuVertex, apply_opacity, push_colored_quad, push_solid_tri, to_ndc, tx_scale,
};
use krui_style::Affine2;
use krui_ui_types::{BatchMarker, CanvasMarkerShape};
use lyon_tessellation::VertexBuffers;

const SOLID_WHITE_UV: [f32; 2] = [1.5 / ATLAS_SIZE as f32, 1.5 / ATLAS_SIZE as f32];
const CIRCLE_STEPS: usize = 24;

/// Tessellates a batch of markers of homogeneous `shape`.
pub(crate) fn tessellate_markers_batch(
    shape: CanvasMarkerShape,
    markers: &[BatchMarker],
    phys_tx: Affine2,
    opacity: f32,
    vp: (f32, f32),
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    let scale = tx_scale(phys_tx);
    for m in markers {
        if !(m.x.is_finite()
            && m.y.is_finite()
            && m.radius.is_finite()
            && m.radius > 0.0
            && m.stroke_width.is_finite())
        {
            continue;
        }
        let c = phys_tx.transform_point(m.x, m.y);
        let r = m.radius * scale;
        let sw = (m.stroke_width * scale).max(0.5);
        if !(c.0.is_finite() && c.1.is_finite() && r.is_finite() && sw.is_finite()) {
            continue;
        }
        let fill = apply_opacity(m.fill, opacity);
        let stroke = apply_opacity(m.stroke, opacity);
        emit_marker_geometry(shape, [c.0, c.1], (r, sw), (fill, stroke), vp, mesh);
    }
}

fn emit_marker_geometry(
    shape: CanvasMarkerShape,
    c: [f32; 2],
    (r, sw): (f32, f32),
    (fill, stroke): ([f32; 4], [f32; 4]),
    vp: (f32, f32),
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    match shape {
        CanvasMarkerShape::Circle => emit_circle_marker(c, (r, sw), (fill, stroke), vp, mesh),
        CanvasMarkerShape::Ring => {
            let col = if stroke[3] > 0.0 { stroke } else { fill };
            emit_ring_fan(mesh, c, (r - sw.max(1.2)).max(0.5), r, col, vp);
        }
        CanvasMarkerShape::Square => emit_square_marker(c, (r, sw), (fill, stroke), vp, mesh),
        CanvasMarkerShape::Diamond => emit_diamond_marker(c, (r, sw), (fill, stroke), vp, mesh),
        CanvasMarkerShape::TriangleUp | CanvasMarkerShape::TriangleDown => {
            emit_triangle_marker(shape, c, (r, sw), (fill, stroke), vp, mesh);
        }
        CanvasMarkerShape::Cross => emit_cross_marker(c, (r, sw), (fill, stroke), vp, mesh),
        CanvasMarkerShape::Plus => emit_plus_marker(c, (r, sw), (fill, stroke), vp, mesh),
    }
}

fn emit_circle_marker(
    c: [f32; 2],
    (r, sw): (f32, f32),
    (fill, stroke): ([f32; 4], [f32; 4]),
    vp: (f32, f32),
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    if fill[3] > 0.0 {
        emit_circle_fan(mesh, c, r, fill, vp);
    }
    if stroke[3] > 0.0 {
        emit_ring_fan(mesh, c, (r - sw * 0.5).max(0.0), r + sw * 0.5, stroke, vp);
    }
}

fn emit_square_marker(
    c: [f32; 2],
    (r, sw): (f32, f32),
    (fill, stroke): ([f32; 4], [f32; 4]),
    vp: (f32, f32),
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    let corners = [
        [c[0] - r, c[1] - r],
        [c[0] + r, c[1] - r],
        [c[0] + r, c[1] + r],
        [c[0] - r, c[1] + r],
    ];
    if fill[3] > 0.0 {
        push_colored_quad(mesh, corners, [fill; 4], vp);
    }
    if stroke[3] > 0.0 {
        emit_closed_outline(mesh, &corners, sw * 0.5, stroke, vp);
    }
}

fn emit_diamond_marker(
    c: [f32; 2],
    (r, sw): (f32, f32),
    (fill, stroke): ([f32; 4], [f32; 4]),
    vp: (f32, f32),
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    let pts = [
        [c[0], c[1] - r],
        [c[0] + r, c[1]],
        [c[0], c[1] + r],
        [c[0] - r, c[1]],
    ];
    if fill[3] > 0.0 {
        push_colored_quad(mesh, pts, [fill; 4], vp);
    }
    if stroke[3] > 0.0 {
        emit_closed_outline(mesh, &pts, sw * 0.5, stroke, vp);
    }
}

fn emit_triangle_marker(
    shape: CanvasMarkerShape,
    c: [f32; 2],
    (r, sw): (f32, f32),
    (fill, stroke): ([f32; 4], [f32; 4]),
    vp: (f32, f32),
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    let s = if shape == CanvasMarkerShape::TriangleUp {
        1.0
    } else {
        -1.0
    };
    let pts = [
        [c[0], c[1] - r * s],
        [c[0] + r * 0.9, c[1] + r * 0.8 * s],
        [c[0] - r * 0.9, c[1] + r * 0.8 * s],
    ];
    if fill[3] > 0.0 {
        push_solid_tri(mesh, pts, fill, vp);
    }
    if stroke[3] > 0.0 {
        emit_closed_outline(mesh, &pts, sw * 0.5, stroke, vp);
    }
}

fn emit_cross_marker(
    c: [f32; 2],
    (r, sw): (f32, f32),
    (fill, stroke): ([f32; 4], [f32; 4]),
    vp: (f32, f32),
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    let col = if stroke[3] > 0.0 { stroke } else { fill };
    let hw = sw.max(1.2) * 0.5;
    let d = r * 0.82;
    emit_phys_segment(
        mesh,
        [c[0] - d, c[1] - d],
        [c[0] + d, c[1] + d],
        (hw, true),
        (col, col),
        vp,
    );
    emit_phys_segment(
        mesh,
        [c[0] - d, c[1] + d],
        [c[0] + d, c[1] - d],
        (hw, true),
        (col, col),
        vp,
    );
}

fn emit_plus_marker(
    c: [f32; 2],
    (r, sw): (f32, f32),
    (fill, stroke): ([f32; 4], [f32; 4]),
    vp: (f32, f32),
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    let col = if stroke[3] > 0.0 { stroke } else { fill };
    let hw = sw.max(1.2) * 0.5;
    emit_phys_segment(
        mesh,
        [c[0] - r, c[1]],
        [c[0] + r, c[1]],
        (hw, true),
        (col, col),
        vp,
    );
    emit_phys_segment(
        mesh,
        [c[0], c[1] - r],
        [c[0], c[1] + r],
        (hw, true),
        (col, col),
        vp,
    );
}

fn emit_closed_outline(
    mesh: &mut VertexBuffers<GpuVertex, u32>,
    pts: &[[f32; 2]],
    half_w: f32,
    col: [f32; 4],
    vp: (f32, f32),
) {
    for i in 0..pts.len() {
        emit_phys_segment(
            mesh,
            pts[i],
            pts[(i + 1) % pts.len()],
            (half_w, true),
            (col, col),
            vp,
        );
    }
}

fn emit_circle_fan(
    mesh: &mut VertexBuffers<GpuVertex, u32>,
    c: [f32; 2],
    r: f32,
    col: [f32; 4],
    (vw, vh): (f32, f32),
) {
    let inner_r = (r - 0.5).max(0.1);
    let outer_r = r + 0.5;
    let clear = [col[0], col[1], col[2], 0.0];
    let center = mesh.vertices.len() as u32;
    mesh.vertices.push(GpuVertex {
        position: to_ndc(c[0], c[1], vw, vh),
        uv: SOLID_WHITE_UV,
        color: col,
    });
    for i in 0..CIRCLE_STEPS {
        let a = (i as f32) * std::f32::consts::TAU / (CIRCLE_STEPS as f32);
        let (ca, sa) = (a.cos(), a.sin());
        mesh.vertices.push(GpuVertex {
            position: to_ndc(c[0] + inner_r * ca, c[1] + inner_r * sa, vw, vh),
            uv: SOLID_WHITE_UV,
            color: col,
        });
        mesh.vertices.push(GpuVertex {
            position: to_ndc(c[0] + outer_r * ca, c[1] + outer_r * sa, vw, vh),
            uv: SOLID_WHITE_UV,
            color: clear,
        });
        let cur = center + 1 + (i as u32) * 2;
        let next = center + 1 + (((i + 1) % CIRCLE_STEPS) as u32) * 2;
        mesh.indices.extend_from_slice(&[
            center,
            cur,
            next,
            cur,
            cur + 1,
            next + 1,
            cur,
            next + 1,
            next,
        ]);
    }
}

fn emit_ring_fan(
    mesh: &mut VertexBuffers<GpuVertex, u32>,
    c: [f32; 2],
    r_in: f32,
    r_out: f32,
    col: [f32; 4],
    (vw, vh): (f32, f32),
) {
    let clear = [col[0], col[1], col[2], 0.0];
    let ri_out = (r_in - 0.5).max(0.0);
    let ri_in = r_in + 0.35;
    let ro_in = (r_out - 0.35).max(ri_in);
    let ro_out = r_out + 0.5;
    let base = mesh.vertices.len() as u32;
    for i in 0..CIRCLE_STEPS {
        let a = (i as f32) * std::f32::consts::TAU / (CIRCLE_STEPS as f32);
        let (ca, sa) = (a.cos(), a.sin());
        for (rad, ccol) in [(ri_out, clear), (ri_in, col), (ro_in, col), (ro_out, clear)] {
            mesh.vertices.push(GpuVertex {
                position: to_ndc(c[0] + rad * ca, c[1] + rad * sa, vw, vh),
                uv: SOLID_WHITE_UV,
                color: ccol,
            });
        }
        let i0 = base + (i as u32) * 4;
        let i1 = base + (((i + 1) % CIRCLE_STEPS) as u32) * 4;
        mesh.indices.extend_from_slice(&[
            i0,
            i0 + 1,
            i1 + 1,
            i0,
            i1 + 1,
            i1,
            i0 + 1,
            i0 + 2,
            i1 + 2,
            i0 + 1,
            i1 + 2,
            i1 + 1,
            i0 + 2,
            i0 + 3,
            i1 + 3,
            i0 + 2,
            i1 + 3,
            i1 + 2,
        ]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_style::Color;

    #[test]
    fn non_finite_markers_and_opacity_emit_zero_nan_vertices() {
        let mut mesh = VertexBuffers::new();
        let markers = [
            BatchMarker {
                x: f32::NAN,
                y: 10.0,
                radius: 4.0,
                fill: Color::WHITE,
                stroke: Color::BLACK,
                stroke_width: 1.0,
            },
            BatchMarker {
                x: 10.0,
                y: 10.0,
                radius: f32::INFINITY,
                fill: Color::WHITE,
                stroke: Color::BLACK,
                stroke_width: 1.0,
            },
            BatchMarker {
                x: 20.0,
                y: 20.0,
                radius: 5.0,
                fill: Color::WHITE,
                stroke: Color::BLACK,
                stroke_width: 1.0,
            },
        ];
        tessellate_markers_batch(
            CanvasMarkerShape::Square,
            &markers,
            Affine2::IDENTITY,
            1.0,
            (100.0, 100.0),
            &mut mesh,
        );
        assert!(!mesh.vertices.is_empty());
        for v in &mesh.vertices {
            assert!(v.position.iter().all(|x| x.is_finite()));
            assert!(v.color.iter().all(|x| x.is_finite()));
            assert!((0.0..=1.0).contains(&v.color[3]));
        }
        assert!(mesh.vertices.iter().any(|v| v.color[3] == 1.0));
        assert_eq!(apply_opacity(Color::WHITE, f32::NAN)[3], 0.0);
        let mut nan_mesh = VertexBuffers::new();
        tessellate_markers_batch(
            CanvasMarkerShape::Square,
            &markers,
            Affine2::IDENTITY,
            f32::NAN,
            (100.0, 100.0),
            &mut nan_mesh,
        );
        assert!(nan_mesh.vertices.is_empty());
    }
}
