//! Non-layout decorative box layers emitted after the base node `StyledBox`:
//! 1. Bottom accent indicator strip (`border_bottom_width` / `border_bottom_color`)
//! 2. Non-layout focus/accent ring (`outline_width` / `outline_offset` / `outline_color`)

mod borders;
pub(super) use self::borders::emit_base_and_shadow_boxes;
use self::borders::emit_outline_layer;
pub(crate) use self::borders::{emit_scrollbar_thumb, ScrollbarThumbSpec};
use crate::scene::{CanvasCommand, DrawPrimitive, PaintScene, PathSegment};
use crate::view_tree::paint::{push_flat_box, FlatBoxSpec, NodePaintFrame};
use krui_layout::LayoutRect;
use krui_style::{Color, LayoutStyle, PaintStyle};
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};
use std::sync::Arc;

pub(super) fn has_non_uniform_per_side_border(p: &PaintStyle, l: &LayoutStyle) -> bool {
    let e = p.effective_border_edges(l);
    if e.top <= 0.0 && e.right <= 0.0 && e.bottom <= 0.0 && e.left <= 0.0 {
        return false;
    }
    let uniform_w = (e.top - e.right).abs() < 1e-4
        && (e.top - e.bottom).abs() < 1e-4
        && (e.top - e.left).abs() < 1e-4;
    let uniform_c = p
        .border_side_colors
        .is_none_or(|c| c[0] == c[1] && c[0] == c[2] && c[0] == c[3]);
    !(uniform_w && uniform_c)
}

/// Returns `true` if `p` or `l` emits any extra decorative box layer beyond base background/uniform border/shadow.
pub(crate) fn paint_has_extra_box_layers(p: &PaintStyle, l: &LayoutStyle) -> bool {
    (p.outline_width > 0.0 && p.outline_color.a > 0) || has_non_uniform_per_side_border(p, l)
}

/// Emits per-side borders and non-layout outer ring onto `scene`.
pub(crate) fn emit_extra_box_layers(f: &NodePaintFrame, scene: &mut PaintScene) {
    let corners = f
        .effective_paint
        .resolve_corner_radii(f.world_rect.width, f.world_rect.height);
    if has_non_uniform_per_side_border(&f.effective_paint, &f.layout) {
        emit_per_side_borders(f, scene);
    }
    emit_outline_layer(f, corners, scene);
}

fn normalize_box_radii(w: f32, h: f32, radii: [f32; 4]) -> [f32; 4] {
    let r = radii.map(|v| v.max(0.0));
    if w <= 0.0 || h <= 0.0 {
        return [0.0; 4];
    }
    let f = [
        w / (r[0] + r[1]).max(1e-4),
        w / (r[3] + r[2]).max(1e-4),
        h / (r[0] + r[3]).max(1e-4),
        h / (r[1] + r[2]).max(1e-4),
    ]
    .into_iter()
    .fold(1.0_f32, f32::min);
    r.map(|v| v * f)
}

fn append_corner(segs: &mut Vec<PathSegment>, cx: f32, cy: f32, r_mid: f32, start_rad: f32) {
    segs.push(PathSegment::Arc {
        cx,
        cy,
        rx: r_mid,
        ry: r_mid,
        start_rad,
        sweep_rad: FRAC_PI_4,
        x_rotation_rad: 0.0,
    });
}

struct RoundedSideBounds {
    width: f32,
    height: f32,
    half_stroke: f32,
    radii: [f32; 4],
}

fn build_rounded_side_segments(side: usize, b: RoundedSideBounds) -> Vec<PathSegment> {
    let RoundedSideBounds {
        width: wb,
        height: hb,
        half_stroke: hw,
        radii: [tl, tr, br, bl],
    } = b;
    let ((r0, c0, a0), m0, (p0, p1), (r1, c1, a1)) = match side {
        0 => (
            (tl, (tl, tl), -3.0 * FRAC_PI_4),
            (0.0, hw),
            (
                (if tl > hw + 0.25 { tl } else { 0.0 }, hw),
                (if tr > hw + 0.25 { wb - tr } else { wb }, hw),
            ),
            (tr, (wb - tr, tr), -FRAC_PI_2),
        ),
        1 => (
            (tr, (wb - tr, tr), -FRAC_PI_4),
            (wb - hw, 0.0),
            (
                (wb - hw, if tr > hw + 0.25 { tr } else { 0.0 }),
                (wb - hw, if br > hw + 0.25 { hb - br } else { hb }),
            ),
            (br, (wb - br, hb - br), 0.0),
        ),
        2 => (
            (br, (wb - br, hb - br), FRAC_PI_4),
            (wb, hb - hw),
            (
                (if br > hw + 0.25 { wb - br } else { wb }, hb - hw),
                (if bl > hw + 0.25 { bl } else { 0.0 }, hb - hw),
            ),
            (bl, (bl, hb - bl), FRAC_PI_2),
        ),
        _ => (
            (bl, (bl, hb - bl), 3.0 * FRAC_PI_4),
            (hw, hb),
            (
                (hw, if bl > hw + 0.25 { hb - bl } else { hb }),
                (hw, if tl > hw + 0.25 { tl } else { 0.0 }),
            ),
            (tl, (tl, tl), PI),
        ),
    };
    let mut s = Vec::with_capacity(4);
    if r0 > hw + 0.25 {
        append_corner(&mut s, c0.0, c0.1, r0 - hw, a0);
    } else {
        s.push(PathSegment::MoveTo(m0.0, m0.1));
    }
    if (p1.0 - p0.0).abs() + (p1.1 - p0.1).abs() > 1e-3 {
        s.push(PathSegment::LineTo(p1.0, p1.1));
    }
    if r1 > hw + 0.25 {
        append_corner(&mut s, c1.0, c1.1, r1 - hw, a1);
    }
    s
}

fn emit_rounded_per_side_borders(
    f: &NodePaintFrame,
    widths: [f32; 4],
    colors: [Color; 4],
    nr: [f32; 4],
    scene: &mut PaintScene,
) {
    let (r, clip, transform, opacity) = (
        f.world_rect,
        f.clip,
        f.effective_transform,
        f.effective_opacity,
    );
    let mut cmds = Vec::with_capacity(4);
    for side in 0..4 {
        let (w, c) = (widths[side].min(r.width.min(r.height) * 0.5), colors[side]);
        if w > 0.0 && c.a > 0 {
            let segments = build_rounded_side_segments(
                side,
                RoundedSideBounds {
                    width: r.width,
                    height: r.height,
                    half_stroke: w * 0.5,
                    radii: nr,
                },
            );
            if !segments.is_empty() {
                cmds.push(CanvasCommand::StrokePath {
                    segments,
                    line_width: w,
                    line_cap: crate::scene::CanvasLineCap::Butt,
                    line_join: crate::scene::CanvasLineJoin::Miter,
                    color: c,
                });
            }
        }
    }
    if !cmds.is_empty() {
        scene.primitives.push(DrawPrimitive::CanvasBatch {
            viewport: r,
            clip: clip.rect,
            clip_radius: clip.max_radius(),
            clip_radii: clip.radii,
            transform,
            opacity,
            commands: Arc::from(cmds),
        });
    }
}

fn emit_per_side_borders(f: &NodePaintFrame, scene: &mut PaintScene) {
    let (r, clip, transform, opacity, p, l) = (
        f.world_rect,
        f.clip,
        f.effective_transform,
        f.effective_opacity,
        &f.effective_paint,
        &f.layout,
    );
    if r.width <= 0.0 || r.height <= 0.0 {
        return;
    }
    let edges = p.effective_border_edges(l);
    let colors = p.border_side_colors.unwrap_or([p.border_color; 4]);
    let nr = normalize_box_radii(r.width, r.height, p.resolve_corner_radii(r.width, r.height));
    if nr.iter().any(|&c| c > 0.5) {
        let widths = [edges.top, edges.right, edges.bottom, edges.left];
        emit_rounded_per_side_borders(f, widths, colors, nr, scene);
        return;
    }
    let (tw, rw, bw, lw) = (
        edges.top.min(r.height),
        edges.right.min(r.width),
        edges.bottom.min(r.height),
        edges.left.min(r.width),
    );
    let sides = [
        (edges.top, colors[0], (r.x, r.y, r.width, tw)),
        (
            edges.right,
            colors[1],
            (r.x + r.width - rw, r.y, rw, r.height),
        ),
        (
            edges.bottom,
            colors[2],
            (r.x, r.y + r.height - bw, r.width, bw),
        ),
        (edges.left, colors[3], (r.x, r.y, lw, r.height)),
    ];
    for (w, c, (x, y, sw, sh)) in sides {
        if w > 0.0 && c.a > 0 && sw > 0.0 && sh > 0.0 {
            push_flat_box(
                scene,
                FlatBoxSpec {
                    rect: LayoutRect {
                        x,
                        y,
                        width: sw,
                        height: sh,
                    },
                    clip,
                    transform,
                    opacity,
                    color: c,
                    border_radius: 0.0,
                },
            );
        }
    }
}
