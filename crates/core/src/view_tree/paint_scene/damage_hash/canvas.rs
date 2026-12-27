//! Exhaustive canvas command and vector path hashing for [`super::hash_primitive`].

use super::{hash_affine, hash_image_source, hash_rect};
use crate::scene::{CanvasCommand, CanvasStrokePaint};
use krui_ui_types::{CanvasGradient, PathSegment};
use std::hash::{Hash, Hasher};

pub(super) fn hash_canvas_cmd(h: &mut impl Hasher, cmd: &CanvasCommand) {
    use CanvasCommand as C;
    std::mem::discriminant(cmd).hash(h);
    match cmd {
        C::FillRect {
            x,
            y,
            w,
            h: rh,
            radius: r,
            color: c,
        } => hf(h, &[*x, *y, *w, *rh, *r], *c),
        C::StrokeRect {
            x,
            y,
            w,
            h: rh,
            line_width: lw,
            color: c,
        } => hf(h, &[*x, *y, *w, *rh, *lw], *c),
        C::FillCircle {
            cx,
            cy,
            radius: r,
            color: c,
        } => hf(h, &[*cx, *cy, *r], *c),
        C::StrokeLine {
            x1,
            y1,
            x2,
            y2,
            line_width: lw,
            line_cap: cap,
            color: c,
        } => {
            cap.hash(h);
            hf(h, &[*x1, *y1, *x2, *y2, *lw], *c);
        }
        C::FillPath {
            segments: s,
            fill_rule: fr,
            color: c,
        } => hash_fp(h, s, *fr, *c),
        C::StrokePath {
            segments: s,
            line_width: lw,
            line_cap: lc,
            line_join: lj,
            color: c,
        } => hash_sp(h, s, *lw, (*lc, *lj), *c),
        C::SetTransform(aff) => hash_affine(h, *aff),
        C::PushClip {
            segments: s,
            fill_rule: fr,
        } => {
            hash_path_segments(h, s);
            fr.hash(h);
        }
        C::PopClip => {}
        C::FillGradient { .. }
        | C::DrawText { .. }
        | C::DrawImage { .. }
        | C::FillRectsBatch { .. }
        | C::StrokePolyline { .. }
        | C::StrokeSegmentsBatch { .. }
        | C::DrawMarkersBatch { .. } => hash_media_and_batch_cmd(h, cmd),
    }
}

fn hash_media_and_batch_cmd(h: &mut impl Hasher, cmd: &CanvasCommand) {
    use CanvasCommand as C;
    match cmd {
        C::FillGradient {
            segments: s,
            fill_rule: fr,
            gradient: g,
            alpha: a,
        } => hash_fill_gradient(h, s, *fr, g, *a),
        C::DrawText {
            text: t,
            x,
            y,
            font_size: fs,
            font_weight: fw,
            color: c,
            align: al,
        } => {
            (t, fw, al).hash(h);
            hf(h, &[*x, *y, *fs], *c);
        }
        C::DrawImage {
            source: s,
            src_rect: sr,
            dst_rect: dr,
            alpha: a,
        } => hash_draw_image(h, s, *sr, *dr, *a),
        C::FillRectsBatch { rects } => hash_fill_rects_batch(h, rects),
        C::StrokePolyline {
            points: p,
            line_width: lw,
            line_cap: lc,
            line_join: lj,
            paint: pt,
            dash: d,
            dash_offset: df,
        } => hash_stroke_polyline(h, p, (*lw, *df), (*lc, *lj), pt, d),
        C::StrokeSegmentsBatch {
            segments: s,
            line_width: lw,
            line_cap: lc,
        } => hash_stroke_segments_batch(h, s, *lw, *lc),
        C::DrawMarkersBatch {
            shape: sh,
            markers: m,
        } => hash_draw_markers_batch(h, *sh, m),
        C::FillRect { .. }
        | C::StrokeRect { .. }
        | C::FillCircle { .. }
        | C::StrokeLine { .. }
        | C::FillPath { .. }
        | C::StrokePath { .. }
        | C::SetTransform(_)
        | C::PushClip { .. }
        | C::PopClip => {}
    }
}

#[inline]
fn hash_sp(
    h: &mut impl Hasher,
    s: &[PathSegment],
    lw: f32,
    caps: (krui_ui_types::CanvasLineCap, krui_ui_types::CanvasLineJoin),
    c: krui_style::Color,
) {
    hash_path_segments(h, s);
    (lw.to_bits(), caps).hash(h);
    hash_color(h, c);
}

#[inline]
fn hash_fill_gradient(
    h: &mut impl Hasher,
    s: &[PathSegment],
    fr: krui_ui_types::CanvasFillRule,
    g: &CanvasGradient,
    a: f32,
) {
    hash_path_segments(h, s);
    fr.hash(h);
    hash_canvas_gradient(h, g);
    a.to_bits().hash(h);
}

#[inline]
fn hash_fp(
    h: &mut impl Hasher,
    s: &[PathSegment],
    fr: krui_ui_types::CanvasFillRule,
    c: krui_style::Color,
) {
    hash_path_segments(h, s);
    fr.hash(h);
    hash_color(h, c);
}

#[inline]
fn hash_color(h: &mut impl Hasher, c: krui_style::Color) {
    [c.r, c.g, c.b, c.a].hash(h);
}

#[inline]
fn hf(h: &mut impl Hasher, vals: &[f32], c: krui_style::Color) {
    for v in vals {
        v.to_bits().hash(h);
    }
    hash_color(h, c);
}

fn hash_draw_image(
    h: &mut impl Hasher,
    source: &krui_ui_types::ImageSource,
    src_rect: Option<[f32; 4]>,
    dst_rect: krui_layout::LayoutRect,
    alpha: f32,
) {
    hash_image_source(h, source);
    if let Some(sr) = src_rect {
        1_u8.hash(h);
        sr.map(f32::to_bits).hash(h);
    } else {
        0_u8.hash(h);
    }
    hash_rect(h, dst_rect);
    alpha.to_bits().hash(h);
}

fn hash_fill_rects_batch(h: &mut impl Hasher, rects: &[krui_ui_types::BatchRect]) {
    rects.len().hash(h);
    for r in rects {
        [r.x, r.y, r.w, r.h].map(f32::to_bits).hash(h);
        [r.color.r, r.color.g, r.color.b, r.color.a].hash(h);
    }
}

fn hash_stroke_polyline(
    h: &mut impl Hasher,
    points: &[[f32; 2]],
    (line_width, dash_offset): (f32, f32),
    (line_cap, line_join): (krui_ui_types::CanvasLineCap, krui_ui_types::CanvasLineJoin),
    paint: &CanvasStrokePaint,
    dash: &[f32],
) {
    points.len().hash(h);
    for p in points {
        [p[0].to_bits(), p[1].to_bits()].hash(h);
    }
    [line_width.to_bits(), dash_offset.to_bits()].hash(h);
    (line_cap, line_join, dash.len()).hash(h);
    for d in dash {
        d.to_bits().hash(h);
    }
    hash_stroke_paint(h, paint);
}

fn hash_stroke_segments_batch(
    h: &mut impl Hasher,
    segments: &[krui_ui_types::BatchSegment],
    line_width: f32,
    line_cap: krui_ui_types::CanvasLineCap,
) {
    segments.len().hash(h);
    line_width.to_bits().hash(h);
    line_cap.hash(h);
    for s in segments {
        [s.x1, s.y1, s.x2, s.y2].map(f32::to_bits).hash(h);
        [s.color.r, s.color.g, s.color.b, s.color.a].hash(h);
    }
}

fn hash_draw_markers_batch(
    h: &mut impl Hasher,
    shape: krui_ui_types::CanvasMarkerShape,
    markers: &[krui_ui_types::BatchMarker],
) {
    shape.hash(h);
    markers.len().hash(h);
    for m in markers {
        [m.x, m.y, m.radius, m.stroke_width]
            .map(f32::to_bits)
            .hash(h);
        [m.fill.r, m.fill.g, m.fill.b, m.fill.a].hash(h);
        [m.stroke.r, m.stroke.g, m.stroke.b, m.stroke.a].hash(h);
    }
}

fn hash_stroke_paint(h: &mut impl Hasher, paint: &CanvasStrokePaint) {
    match paint {
        CanvasStrokePaint::Solid(c) => {
            1_u8.hash(h);
            [c.r, c.g, c.b, c.a].hash(h);
        }
        CanvasStrokePaint::Gradient(g) => {
            2_u8.hash(h);
            hash_canvas_gradient(h, g);
        }
    }
}

pub(super) fn hash_path_segments(h: &mut impl Hasher, segments: &[PathSegment]) {
    segments.len().hash(h);
    for seg in segments {
        match *seg {
            PathSegment::MoveTo(x, y) => [0_u32, x.to_bits(), y.to_bits()].hash(h),
            PathSegment::LineTo(x, y) => [1_u32, x.to_bits(), y.to_bits()].hash(h),
            PathSegment::QuadTo { cx, cy, x, y } => {
                [2_u32, cx.to_bits(), cy.to_bits(), x.to_bits(), y.to_bits()].hash(h);
            }
            PathSegment::CubicTo {
                c1x,
                c1y,
                c2x,
                c2y,
                x,
                y,
            } => [
                3_u32,
                c1x.to_bits(),
                c1y.to_bits(),
                c2x.to_bits(),
                c2y.to_bits(),
                x.to_bits(),
                y.to_bits(),
            ]
            .hash(h),
            PathSegment::Arc {
                cx,
                cy,
                rx,
                ry,
                start_rad,
                sweep_rad,
                x_rotation_rad,
            } => [
                4_u32,
                cx.to_bits(),
                cy.to_bits(),
                rx.to_bits(),
                ry.to_bits(),
                start_rad.to_bits(),
                sweep_rad.to_bits(),
                x_rotation_rad.to_bits(),
            ]
            .hash(h),
            PathSegment::Close => 5_u32.hash(h),
        }
    }
}

fn hash_canvas_gradient(h: &mut impl Hasher, gradient: &CanvasGradient) {
    match gradient {
        CanvasGradient::Linear {
            x0,
            y0,
            x1,
            y1,
            stops,
        } => {
            0_u8.hash(h);
            [x0.to_bits(), y0.to_bits(), x1.to_bits(), y1.to_bits()].hash(h);
            stops.len().hash(h);
            for stop in stops {
                stop.offset.to_bits().hash(h);
                [stop.color.r, stop.color.g, stop.color.b, stop.color.a].hash(h);
            }
        }
        CanvasGradient::Radial {
            x0,
            y0,
            r0,
            x1,
            y1,
            r1,
            stops,
        } => {
            1_u8.hash(h);
            [
                x0.to_bits(),
                y0.to_bits(),
                r0.to_bits(),
                x1.to_bits(),
                y1.to_bits(),
                r1.to_bits(),
            ]
            .hash(h);
            stops.len().hash(h);
            for stop in stops {
                stop.offset.to_bits().hash(h);
                [stop.color.r, stop.color.g, stop.color.b, stop.color.a].hash(h);
            }
        }
    }
}
