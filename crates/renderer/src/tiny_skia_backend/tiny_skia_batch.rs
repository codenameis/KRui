//! Batched 2D chart primitive rasterization for `TinySkiaRenderer`.

use super::tiny_skia_prim::{
    SkiaPaintCtx, build_skia_gradient_shader, fill_skia_path, stroke_skia_path_styled,
    to_skia_color,
};
use krui_style::Color;
use krui_ui_types::{
    BatchMarker, BatchRect, BatchSegment, CanvasLineCap, CanvasLineJoin, CanvasMarkerShape,
    CanvasStrokePaint,
};

/// Batched 2D chart primitive helpers called directly from the exhaustive `CanvasCommand` match.
pub(super) fn render_rects_batch(
    pixmap: &mut tiny_skia::Pixmap,
    rects: &[BatchRect],
    c: SkiaPaintCtx<'_>,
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
        paint.set_color(to_skia_color(r.color, c.opacity));
        pixmap.fill_rect(sr, &paint, c.tx, c.mask);
    }
}

pub(super) fn render_segments_batch(
    pixmap: &mut tiny_skia::Pixmap,
    segments: &[BatchSegment],
    (line_width, cap): (f32, CanvasLineCap),
    c: SkiaPaintCtx<'_>,
) {
    let mut cur_color: Option<Color> = None;
    let mut pb = tiny_skia::PathBuilder::new();
    let flush = |pm: &mut tiny_skia::Pixmap,
                 col: Option<Color>,
                 builder: tiny_skia::PathBuilder| {
        if let (Some(col), Some(path)) = (col, builder.finish()) {
            stroke_skia_path_styled(pm, &path, (col, line_width, cap, CanvasLineJoin::Miter), c);
        }
    };
    for s in segments {
        if s.color.a == 0 {
            continue;
        }
        if cur_color.is_some_and(|col| col != s.color) {
            flush(pixmap, cur_color, std::mem::take(&mut pb));
        }
        cur_color = Some(s.color);
        pb.move_to(s.x1, s.y1);
        pb.line_to(s.x2, s.y2);
    }
    flush(pixmap, cur_color, pb);
}

pub(super) fn render_polyline_skia(
    pixmap: &mut tiny_skia::Pixmap,
    points: &[[f32; 2]],
    (line_width, cap, join): (f32, CanvasLineCap, CanvasLineJoin),
    paint_kind: &CanvasStrokePaint,
    (dash, dash_offset): (&[f32], f32),
    c: SkiaPaintCtx<'_>,
) {
    if points.len() < 2 || !line_width.is_finite() || line_width <= 0.0 {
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
        CanvasStrokePaint::Solid(col) => paint.set_color(to_skia_color(*col, c.opacity)),
        CanvasStrokePaint::Gradient(g) => {
            let Some(shader) = build_skia_gradient_shader(g, c.opacity) else {
                return;
            };
            paint.shader = shader;
        }
    }
    let mut pat: Vec<f32> = dash
        .iter()
        .copied()
        .filter(|d| d.is_finite() && *d >= 0.0)
        .collect();
    if pat.len() % 2 == 1 {
        pat.extend_from_within(..);
    }
    let safe_offset = if dash_offset.is_finite() {
        dash_offset
    } else {
        0.0
    };
    let stroke_dash = (!pat.is_empty())
        .then(|| tiny_skia::StrokeDash::new(pat, safe_offset))
        .flatten();
    let stroke = tiny_skia::Stroke {
        width: line_width,
        line_cap: to_skia_cap(cap),
        line_join: to_skia_join(join),
        dash: stroke_dash,
        ..tiny_skia::Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, c.tx, c.mask);
}

pub(super) fn render_markers_batch_skia(
    pixmap: &mut tiny_skia::Pixmap,
    shape: CanvasMarkerShape,
    markers: &[BatchMarker],
    c: SkiaPaintCtx<'_>,
) {
    for m in markers {
        if m.radius <= 0.0 {
            continue;
        }
        let Some((path, line_only)) = build_marker_skia_path(shape, m.x, m.y, m.radius) else {
            continue;
        };
        if !line_only && m.fill.a > 0 && shape != CanvasMarkerShape::Ring {
            fill_skia_path(pixmap, &path, m.fill, c.opacity, c.tx, c.mask);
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
                (stroke_col, sw, CanvasLineCap::Round, CanvasLineJoin::Round),
                c,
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
