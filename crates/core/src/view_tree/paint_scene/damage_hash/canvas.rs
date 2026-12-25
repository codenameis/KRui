//! Exhaustive canvas command and vector path hashing for [`super::hash_primitive`].

use super::{hash_affine, hash_image_source, hash_rect};
use crate::scene::{CanvasCommand, CanvasStrokePaint};
use krui_ui_types::{CanvasGradient, PathSegment};
use std::hash::{Hash, Hasher};

pub(super) fn hash_canvas_cmd(h: &mut impl Hasher, cmd: &CanvasCommand) {
    std::mem::discriminant(cmd).hash(h);
    match cmd {
        CanvasCommand::FillRect { .. }
        | CanvasCommand::StrokeRect { .. }
        | CanvasCommand::FillCircle { .. }
        | CanvasCommand::StrokeLine { .. } => hash_geom_cmd(h, cmd),
        CanvasCommand::FillPath { .. }
        | CanvasCommand::StrokePath { .. }
        | CanvasCommand::SetTransform(_)
        | CanvasCommand::PushClip { .. }
        | CanvasCommand::FillGradient { .. } => hash_path_cmd(h, cmd),
        CanvasCommand::PopClip => {}
        CanvasCommand::DrawText { .. } | CanvasCommand::DrawImage { .. } => hash_media_cmd(h, cmd),
        CanvasCommand::FillRectsBatch { .. }
        | CanvasCommand::StrokePolyline { .. }
        | CanvasCommand::StrokeSegmentsBatch { .. }
        | CanvasCommand::DrawMarkersBatch { .. } => hash_batch_cmd(h, cmd),
    }
}

fn hash_geom_cmd(h: &mut impl Hasher, cmd: &CanvasCommand) {
    match cmd {
        CanvasCommand::FillRect {
            x,
            y,
            w,
            h: rh,
            radius,
            color,
        } => {
            [x, y, w, rh, radius].map(|v| v.to_bits()).hash(h);
            [color.r, color.g, color.b, color.a].hash(h);
        }
        CanvasCommand::StrokeRect {
            x,
            y,
            w,
            h: rh,
            line_width,
            color,
        } => {
            [x, y, w, rh, line_width].map(|v| v.to_bits()).hash(h);
            [color.r, color.g, color.b, color.a].hash(h);
        }
        CanvasCommand::FillCircle {
            cx,
            cy,
            radius,
            color,
        } => {
            [cx, cy, radius].map(|v| v.to_bits()).hash(h);
            [color.r, color.g, color.b, color.a].hash(h);
        }
        CanvasCommand::StrokeLine {
            x1,
            y1,
            x2,
            y2,
            line_width,
            line_cap,
            color,
        } => {
            [x1, y1, x2, y2, line_width].map(|v| v.to_bits()).hash(h);
            line_cap.hash(h);
            [color.r, color.g, color.b, color.a].hash(h);
        }
        _ => {}
    }
}

fn hash_path_cmd(h: &mut impl Hasher, cmd: &CanvasCommand) {
    match cmd {
        CanvasCommand::FillPath {
            segments,
            fill_rule,
            color,
        } => {
            hash_path_segments(h, segments);
            fill_rule.hash(h);
            [color.r, color.g, color.b, color.a].hash(h);
        }
        CanvasCommand::StrokePath {
            segments,
            line_width,
            line_cap,
            line_join,
            color,
        } => {
            hash_path_segments(h, segments);
            line_width.to_bits().hash(h);
            (*line_cap, *line_join).hash(h);
            [color.r, color.g, color.b, color.a].hash(h);
        }
        CanvasCommand::SetTransform(aff) => hash_affine(h, *aff),
        CanvasCommand::PushClip {
            segments,
            fill_rule,
        } => {
            hash_path_segments(h, segments);
            fill_rule.hash(h);
        }
        CanvasCommand::FillGradient {
            segments,
            fill_rule,
            gradient,
            alpha,
        } => {
            hash_path_segments(h, segments);
            fill_rule.hash(h);
            hash_canvas_gradient(h, gradient);
            alpha.to_bits().hash(h);
        }
        _ => {}
    }
}

fn hash_media_cmd(h: &mut impl Hasher, cmd: &CanvasCommand) {
    match cmd {
        CanvasCommand::DrawText {
            text,
            x,
            y,
            font_size,
            font_weight,
            color,
            align,
        } => {
            text.hash(h);
            [x, y, font_size].map(|v| v.to_bits()).hash(h);
            font_weight.hash(h);
            [color.r, color.g, color.b, color.a].hash(h);
            align.hash(h);
        }
        CanvasCommand::DrawImage {
            source,
            src_rect,
            dst_rect,
            alpha,
        } => {
            hash_image_source(h, source);
            if let Some(sr) = src_rect {
                1_u8.hash(h);
                sr.map(f32::to_bits).hash(h);
            } else {
                0_u8.hash(h);
            }
            hash_rect(h, *dst_rect);
            alpha.to_bits().hash(h);
        }
        _ => {}
    }
}

fn hash_batch_cmd(h: &mut impl Hasher, cmd: &CanvasCommand) {
    match cmd {
        CanvasCommand::FillRectsBatch { rects } => {
            rects.len().hash(h);
            for r in rects {
                [r.x, r.y, r.w, r.h].map(f32::to_bits).hash(h);
                [r.color.r, r.color.g, r.color.b, r.color.a].hash(h);
            }
        }
        CanvasCommand::StrokePolyline {
            points,
            line_width,
            line_cap,
            line_join,
            paint,
            dash,
            dash_offset,
        } => {
            points.len().hash(h);
            for p in points {
                [p[0].to_bits(), p[1].to_bits()].hash(h);
            }
            [line_width.to_bits(), dash_offset.to_bits()].hash(h);
            (*line_cap, *line_join, dash.len()).hash(h);
            for d in dash {
                d.to_bits().hash(h);
            }
            hash_stroke_paint(h, paint);
        }
        CanvasCommand::StrokeSegmentsBatch {
            segments,
            line_width,
            line_cap,
        } => {
            segments.len().hash(h);
            line_width.to_bits().hash(h);
            line_cap.hash(h);
            for s in segments {
                [s.x1, s.y1, s.x2, s.y2].map(f32::to_bits).hash(h);
                [s.color.r, s.color.g, s.color.b, s.color.a].hash(h);
            }
        }
        CanvasCommand::DrawMarkersBatch { shape, markers } => {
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
        _ => {}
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
            g.stops().len().hash(h);
            for s in g.stops() {
                s.offset.to_bits().hash(h);
                [s.color.r, s.color.g, s.color.b, s.color.a].hash(h);
            }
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
