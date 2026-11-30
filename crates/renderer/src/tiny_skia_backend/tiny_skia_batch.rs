//! Batched 2D chart primitive rasterization for `TinySkiaRenderer`.

use super::tiny_skia_canvas::build_skia_gradient_shader;
use super::tiny_skia_shapes::{fill_skia_path, stroke_skia_path_styled, to_skia_color};
use krui_core::{
    BatchMarker, BatchRect, BatchSegment, CanvasCommand, CanvasLineCap, CanvasLineJoin,
    CanvasMarkerShape, CanvasStrokePaint,
};
use krui_style::Color;

/// Renders batched canvas commands into `pixmap`; returns `true` when `cmd` was handled.
pub(super) fn render_canvas_batch_skia(
    pixmap: &mut tiny_skia::Pixmap,
    cmd: &CanvasCommand,
    skia_tx: tiny_skia::Transform,
    opacity: f32,
    mask: Option<&tiny_skia::Mask>,
) -> bool {
    match cmd {
        CanvasCommand::FillRectsBatch { rects } => {
            render_rects_batch(pixmap, rects, opacity, skia_tx, mask);
            true
        }
        CanvasCommand::StrokeSegmentsBatch {
            segments,
            line_width,
            line_cap,
        } => {
            render_segments_batch(
                pixmap,
                segments,
                (*line_width, *line_cap),
                opacity,
                skia_tx,
                mask,
            );
            true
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
            render_polyline_skia(
                pixmap,
                points,
                (*line_width, *line_cap, *line_join),
                paint,
                (dash, *dash_offset),
                opacity,
                skia_tx,
                mask,
            );
            true
        }
        CanvasCommand::DrawMarkersBatch { shape, markers } => {
            render_markers_batch_skia(pixmap, *shape, markers, opacity, skia_tx, mask);
            true
        }
        _ => false,
    }
}

fn render_rects_batch(
    pixmap: &mut tiny_skia::Pixmap,
    rects: &[BatchRect],
    opacity: f32,
    skia_tx: tiny_skia::Transform,
    mask: Option<&tiny_skia::Mask>,
) {
    let mut paint = tiny_skia::Paint {
        anti_alias: false,
        ..Default::default()
    };
    for r in rects {
        if r.w <= 0.0 || r.h <= 0.0 || r.color.a == 0 {
            continue;
        }
        let Some(sr) = tiny_skia::Rect::from_xywh(r.x, r.y, r.w, r.h) else {
            continue;
        };
        paint.set_color(to_skia_color(r.color, opacity));
        pixmap.fill_rect(sr, &paint, skia_tx, mask);
    }
}

fn render_segments_batch(
    pixmap: &mut tiny_skia::Pixmap,
    segments: &[BatchSegment],
    (line_width, cap): (f32, CanvasLineCap),
    opacity: f32,
    skia_tx: tiny_skia::Transform,
    mask: Option<&tiny_skia::Mask>,
) {
    let mut cur_color: Option<Color> = None;
    let mut pb = tiny_skia::PathBuilder::new();
    let flush =
        |pm: &mut tiny_skia::Pixmap, col: Option<Color>, builder: tiny_skia::PathBuilder| {
            if let (Some(c), Some(path)) = (col, builder.finish()) {
                stroke_skia_path_styled(
                    pm,
                    &path,
                    c,
                    opacity,
                    line_width,
                    cap,
                    CanvasLineJoin::Miter,
                    skia_tx,
                    mask,
                );
            }
        };
    for s in segments {
        if s.color.a == 0 {
            continue;
        }
        if cur_color.is_some_and(|c| c != s.color) {
            flush(pixmap, cur_color, std::mem::take(&mut pb));
        }
        cur_color = Some(s.color);
        pb.move_to(s.x1, s.y1);
        pb.line_to(s.x2, s.y2);
    }
    flush(pixmap, cur_color, pb);
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal rasterizer helper takes explicit stroke parameters"
)]
fn render_polyline_skia(
    pixmap: &mut tiny_skia::Pixmap,
    points: &[[f32; 2]],
    (line_width, cap, join): (f32, CanvasLineCap, CanvasLineJoin),
    paint_kind: &CanvasStrokePaint,
    (dash, dash_offset): (&[f32], f32),
    opacity: f32,
    skia_tx: tiny_skia::Transform,
    mask: Option<&tiny_skia::Mask>,
) {
    if points.len() < 2 {
        return;
    }
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(points[0][0], points[0][1]);
    for pt in &points[1..] {
        pb.line_to(pt[0], pt[1]);
    }
    let Some(path) = pb.finish() else {
        return;
    };
    let mut paint = tiny_skia::Paint {
        anti_alias: true,
        ..Default::default()
    };
    match paint_kind {
        CanvasStrokePaint::Solid(c) => paint.set_color(to_skia_color(*c, opacity)),
        CanvasStrokePaint::Gradient(g) => {
            let Some(shader) = build_skia_gradient_shader(g, opacity) else {
                return;
            };
            paint.shader = shader;
        }
    }
    let stroke_dash = (!dash.is_empty())
        .then(|| tiny_skia::StrokeDash::new(dash.to_vec(), dash_offset))
        .flatten();
    let stroke = tiny_skia::Stroke {
        width: line_width,
        line_cap: to_skia_cap(cap),
        line_join: to_skia_join(join),
        dash: stroke_dash,
        ..tiny_skia::Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, skia_tx, mask);
}

fn render_markers_batch_skia(
    pixmap: &mut tiny_skia::Pixmap,
    shape: CanvasMarkerShape,
    markers: &[BatchMarker],
    opacity: f32,
    skia_tx: tiny_skia::Transform,
    mask: Option<&tiny_skia::Mask>,
) {
    for m in markers {
        if m.radius <= 0.0 {
            continue;
        }
        let Some((path, line_only)) = build_marker_skia_path(shape, m.x, m.y, m.radius) else {
            continue;
        };
        if !line_only && m.fill.a > 0 && shape != CanvasMarkerShape::Ring {
            fill_skia_path(pixmap, &path, m.fill, opacity, skia_tx, mask);
        }
        let sw = if line_only || shape == CanvasMarkerShape::Ring {
            m.stroke_width.max(1.4)
        } else {
            m.stroke_width
        };
        let stroke_col = if m.stroke.a > 0 { m.stroke } else { m.fill };
        if sw > 0.0
            && stroke_col.a > 0
            && (line_only || shape == CanvasMarkerShape::Ring || m.stroke.a > 0)
        {
            stroke_skia_path_styled(
                pixmap,
                &path,
                stroke_col,
                opacity,
                sw,
                CanvasLineCap::Round,
                CanvasLineJoin::Round,
                skia_tx,
                mask,
            );
        }
    }
}

fn build_marker_skia_path(
    shape: CanvasMarkerShape,
    x: f32,
    y: f32,
    r: f32,
) -> Option<(tiny_skia::Path, bool)> {
    let mut pb = tiny_skia::PathBuilder::new();
    let line_only = matches!(shape, CanvasMarkerShape::Cross | CanvasMarkerShape::Plus);
    match shape {
        CanvasMarkerShape::Circle | CanvasMarkerShape::Ring => {
            return tiny_skia::PathBuilder::from_circle(x, y, r).map(|p| (p, false));
        }
        CanvasMarkerShape::Square => {
            let sr = tiny_skia::Rect::from_xywh(x - r, y - r, r * 2.0, r * 2.0)?;
            pb.push_rect(sr);
        }
        CanvasMarkerShape::Diamond => {
            pb.move_to(x, y - r);
            pb.line_to(x + r, y);
            pb.line_to(x, y + r);
            pb.line_to(x - r, y);
            pb.close();
        }
        CanvasMarkerShape::TriangleUp | CanvasMarkerShape::TriangleDown => {
            let s = if shape == CanvasMarkerShape::TriangleUp {
                1.0
            } else {
                -1.0
            };
            pb.move_to(x, y - r * s);
            pb.line_to(x + r * 0.9, y + r * 0.8 * s);
            pb.line_to(x - r * 0.9, y + r * 0.8 * s);
            pb.close();
        }
        CanvasMarkerShape::Cross => {
            let d = r * 0.8;
            pb.move_to(x - d, y - d);
            pb.line_to(x + d, y + d);
            pb.move_to(x - d, y + d);
            pb.line_to(x + d, y - d);
        }
        CanvasMarkerShape::Plus => {
            pb.move_to(x - r, y);
            pb.line_to(x + r, y);
            pb.move_to(x, y - r);
            pb.line_to(x, y + r);
        }
    }
    pb.finish().map(|p| (p, line_only))
}

fn to_skia_cap(c: CanvasLineCap) -> tiny_skia::LineCap {
    match c {
        CanvasLineCap::Butt => tiny_skia::LineCap::Butt,
        CanvasLineCap::Round => tiny_skia::LineCap::Round,
        CanvasLineCap::Square => tiny_skia::LineCap::Square,
    }
}

fn to_skia_join(j: CanvasLineJoin) -> tiny_skia::LineJoin {
    match j {
        CanvasLineJoin::Miter => tiny_skia::LineJoin::Miter,
        CanvasLineJoin::Round => tiny_skia::LineJoin::Round,
        CanvasLineJoin::Bevel => tiny_skia::LineJoin::Bevel,
    }
}
