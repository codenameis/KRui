//! Shared `GpuVertex`, color/NDC conversions, and custom `PathSegment` builder for tessellation.

use crate::ATLAS_SIZE;
use crate::radii::flatten_arc_to_cubics;
use bytemuck::{Pod, Zeroable};
use krui_style::{Affine2, Color};
use krui_ui_types::PathSegment;
use lyon_path::Path as LyonPath;
use lyon_path::math::point;
use lyon_tessellation::VertexBuffers;

const SOLID_WHITE_UV: [f32; 2] = [1.5 / ATLAS_SIZE as f32, 1.5 / ATLAS_SIZE as f32];

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct GpuVertex {
    pub position: [f32; 2],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

pub(crate) fn apply_opacity(c: Color, opacity: f32) -> [f32; 4] {
    let mut arr = c.to_f32_array();
    let op = crate::radii::clamp01_finite(opacity);
    arr[3] = crate::radii::clamp01_finite(arr[3] * op);
    arr
}

pub(crate) fn to_ndc(px: f32, py: f32, vw: f32, vh: f32) -> [f32; 2] {
    [(px / vw) * 2.0 - 1.0, 1.0 - (py / vh) * 2.0]
}

pub(crate) fn tx_scale(phys_tx: Affine2) -> f32 {
    0.5 * (phys_tx.a.hypot(phys_tx.b) + phys_tx.c.hypot(phys_tx.d)).max(1e-4)
}

pub(crate) fn push_solid_tri(
    mesh: &mut VertexBuffers<GpuVertex, u32>,
    pts: [[f32; 2]; 3],
    color: [f32; 4],
    (vw, vh): (f32, f32),
) {
    let base = mesh.vertices.len() as u32;
    for p in pts {
        mesh.vertices.push(GpuVertex {
            position: to_ndc(p[0], p[1], vw, vh),
            uv: SOLID_WHITE_UV,
            color,
        });
    }
    mesh.indices.extend_from_slice(&[base, base + 1, base + 2]);
}

pub(crate) fn push_colored_quad(
    mesh: &mut VertexBuffers<GpuVertex, u32>,
    pts: [[f32; 2]; 4],
    cols: [[f32; 4]; 4],
    (vw, vh): (f32, f32),
) {
    let base = mesh.vertices.len() as u32;
    for (p, color) in pts.into_iter().zip(cols) {
        mesh.vertices.push(GpuVertex {
            position: to_ndc(p[0], p[1], vw, vh),
            uv: SOLID_WHITE_UV,
            color,
        });
    }
    mesh.indices
        .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

pub(crate) fn build_custom_lyon_path(segments: &[PathSegment], tx: Affine2) -> LyonPath {
    let mut b = LyonPath::builder();
    let mut open = false;
    for &seg in segments {
        match seg {
            PathSegment::MoveTo(x, y) => push_move_lyon(&mut b, &mut open, x, y, tx),
            PathSegment::LineTo(x, y) => push_line_lyon(&mut b, &mut open, x, y, tx),
            PathSegment::QuadTo { cx, cy, x, y } => {
                push_quad_lyon(&mut b, &mut open, (cx, cy, x, y), tx);
            }
            PathSegment::CubicTo {
                c1x,
                c1y,
                c2x,
                c2y,
                x,
                y,
            } => push_cubic_lyon(&mut b, &mut open, (c1x, c1y, c2x, c2y, x, y), tx),
            PathSegment::Arc {
                cx,
                cy,
                rx,
                ry,
                start_rad,
                sweep_rad,
                x_rotation_rad,
            } => push_arc_lyon(
                &mut b,
                &mut open,
                (cx, cy, rx, ry, start_rad, sweep_rad, x_rotation_rad),
                tx,
            ),
            PathSegment::Close if open => {
                b.close();
                open = false;
            }
            PathSegment::Close => {}
        }
    }
    if open {
        b.end(false);
    }
    b.build()
}

fn push_move_lyon(b: &mut lyon_path::path::Builder, open: &mut bool, x: f32, y: f32, tx: Affine2) {
    if *open {
        b.end(false);
    }
    let (px, py) = tx.transform_point(x, y);
    b.begin(point(px, py));
    *open = true;
}

fn push_line_lyon(b: &mut lyon_path::path::Builder, open: &mut bool, x: f32, y: f32, tx: Affine2) {
    let (px, py) = tx.transform_point(x, y);
    if !*open {
        b.begin(point(px, py));
        *open = true;
    } else {
        b.line_to(point(px, py));
    }
}

fn push_quad_lyon(
    b: &mut lyon_path::path::Builder,
    open: &mut bool,
    (cx, cy, x, y): (f32, f32, f32, f32),
    tx: Affine2,
) {
    let (pcx, pcy) = tx.transform_point(cx, cy);
    let (px, py) = tx.transform_point(x, y);
    if !*open {
        b.begin(point(px, py));
        *open = true;
    } else {
        b.quadratic_bezier_to(point(pcx, pcy), point(px, py));
    }
}

fn push_cubic_lyon(
    b: &mut lyon_path::path::Builder,
    open: &mut bool,
    (c1x, c1y, c2x, c2y, x, y): (f32, f32, f32, f32, f32, f32),
    tx: Affine2,
) {
    let (p1x, p1y) = tx.transform_point(c1x, c1y);
    let (p2x, p2y) = tx.transform_point(c2x, c2y);
    let (px, py) = tx.transform_point(x, y);
    if !*open {
        b.begin(point(px, py));
        *open = true;
    } else {
        b.cubic_bezier_to(point(p1x, p1y), point(p2x, p2y), point(px, py));
    }
}

fn push_arc_lyon(
    b: &mut lyon_path::path::Builder,
    open: &mut bool,
    (cx, cy, rx, ry, start_rad, sweep_rad, x_rot): (f32, f32, f32, f32, f32, f32, f32),
    tx: Affine2,
) {
    let (start_pt, cubics) = flatten_arc_to_cubics((cx, cy, rx, ry), (start_rad, sweep_rad, x_rot));
    let (sx, sy) = tx.transform_point(start_pt.0, start_pt.1);
    if !*open {
        b.begin(point(sx, sy));
        *open = true;
    } else {
        b.line_to(point(sx, sy));
    }
    for [c1, c2, end] in cubics {
        let (p1x, p1y) = tx.transform_point(c1.0, c1.1);
        let (p2x, p2y) = tx.transform_point(c2.0, c2.1);
        let (ex, ey) = tx.transform_point(end.0, end.1);
        b.cubic_bezier_to(point(p1x, p1y), point(p2x, p2y), point(ex, ey));
    }
}
