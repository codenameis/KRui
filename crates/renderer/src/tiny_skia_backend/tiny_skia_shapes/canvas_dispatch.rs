//! `<canvas>` shape draw helpers called from the single `tiny_skia_canvas` dispatch.

use super::super::tiny_skia_prim::{
    build_skia_path, build_skia_round_rect, fill_skia_path, fill_skia_path_with_rule,
    stroke_skia_path_styled, SkiaPaintCtx,
};
use krui_style::Color;
use krui_ui_types::{CanvasFillRule, CanvasLineCap, CanvasLineJoin, PathSegment};

fn to_skia_fill_rule(rule: CanvasFillRule) -> tiny_skia::FillRule {
    match rule {
        CanvasFillRule::NonZero => tiny_skia::FillRule::Winding,
        CanvasFillRule::EvenOdd => tiny_skia::FillRule::EvenOdd,
    }
}

pub(in crate::tiny_skia_backend) fn draw_fill_rect(
    pm: &mut tiny_skia::Pixmap,
    (x, y, w, h, radius): (f32, f32, f32, f32, f32),
    color: Color,
    c: SkiaPaintCtx<'_>,
) {
    if w > 0.0 && h > 0.0 {
        if let Some(p) = build_skia_round_rect(x, y, w, h, radius) {
            fill_skia_path(pm, &p, color, c.opacity, c.tx, c.mask);
        }
    }
}

pub(in crate::tiny_skia_backend) fn draw_stroke_rect(
    pm: &mut tiny_skia::Pixmap,
    (x, y, w, h): (f32, f32, f32, f32),
    line_width: f32,
    color: Color,
    c: SkiaPaintCtx<'_>,
) {
    if w > 0.0 && h > 0.0 && line_width > 0.0 {
        if let Some(r) = tiny_skia::Rect::from_xywh(x, y, w, h) {
            let p = tiny_skia::PathBuilder::from_rect(r);
            let style = (
                color,
                line_width,
                CanvasLineCap::Butt,
                CanvasLineJoin::Miter,
            );
            stroke_skia_path_styled(pm, &p, style, c);
        }
    }
}

pub(in crate::tiny_skia_backend) fn draw_fill_circle(
    pm: &mut tiny_skia::Pixmap,
    (cx, cy, radius): (f32, f32, f32),
    color: Color,
    c: SkiaPaintCtx<'_>,
) {
    if radius > 0.0 {
        if let Some(p) = tiny_skia::PathBuilder::from_circle(cx, cy, radius) {
            fill_skia_path(pm, &p, color, c.opacity, c.tx, c.mask);
        }
    }
}

pub(in crate::tiny_skia_backend) fn draw_stroke_line(
    pm: &mut tiny_skia::Pixmap,
    (x1, y1, x2, y2): (f32, f32, f32, f32),
    (line_width, line_cap): (f32, CanvasLineCap),
    color: Color,
    c: SkiaPaintCtx<'_>,
) {
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(x1, y1);
    pb.line_to(x2, y2);
    if let Some(p) = pb.finish() {
        let style = (color, line_width, line_cap, CanvasLineJoin::Miter);
        stroke_skia_path_styled(pm, &p, style, c);
    }
}

pub(in crate::tiny_skia_backend) fn draw_fill_path(
    pm: &mut tiny_skia::Pixmap,
    segments: &[PathSegment],
    fill_rule: CanvasFillRule,
    color: Color,
    c: SkiaPaintCtx<'_>,
) {
    if let Some(p) = build_skia_path(segments) {
        fill_skia_path_with_rule(pm, &p, color, to_skia_fill_rule(fill_rule), c);
    }
}

pub(in crate::tiny_skia_backend) fn draw_stroke_path(
    pm: &mut tiny_skia::Pixmap,
    segments: &[PathSegment],
    (line_width, line_cap, line_join): (f32, CanvasLineCap, CanvasLineJoin),
    color: Color,
    c: SkiaPaintCtx<'_>,
) {
    if let Some(p) = build_skia_path(segments) {
        let style = (color, line_width, line_cap, line_join);
        stroke_skia_path_styled(pm, &p, style, c);
    }
}
