//! `<canvas>` command dispatch for `TinySkiaRenderer`.

use super::super::tiny_skia_batch;
use super::super::tiny_skia_prim::{
    build_skia_path, build_skia_round_rect, fill_skia_path, fill_skia_path_with_rule,
    stroke_skia_path_styled, SkiaPaintCtx,
};
use krui_core::{CanvasCommand, CanvasFillRule, CanvasLineCap, CanvasLineJoin};

fn to_skia_fill_rule(rule: CanvasFillRule) -> tiny_skia::FillRule {
    match rule {
        CanvasFillRule::NonZero => tiny_skia::FillRule::Winding,
        CanvasFillRule::EvenOdd => tiny_skia::FillRule::EvenOdd,
    }
}

pub(in crate::tiny_skia_backend) fn render_canvas_cmd_skia(
    pixmap: &mut tiny_skia::Pixmap,
    cmd: &CanvasCommand,
    skia_tx: tiny_skia::Transform,
    opacity: f32,
    mask: Option<&tiny_skia::Mask>,
) {
    use CanvasCommand as C;
    let ctx = SkiaPaintCtx {
        opacity,
        tx: skia_tx,
        mask,
    };
    match cmd {
        C::FillRect {
            x,
            y,
            w,
            h,
            radius,
            color,
        } if *w > 0.0 && *h > 0.0 => {
            if let Some(p) = build_skia_round_rect(*x, *y, *w, *h, *radius) {
                fill_skia_path(pixmap, &p, *color, opacity, skia_tx, mask);
            }
        }
        C::FillCircle {
            cx,
            cy,
            radius,
            color,
        } if *radius > 0.0 => {
            if let Some(p) = tiny_skia::PathBuilder::from_circle(*cx, *cy, *radius) {
                fill_skia_path(pixmap, &p, *color, opacity, skia_tx, mask);
            }
        }
        C::FillRectsBatch { .. }
        | C::StrokeSegmentsBatch { .. }
        | C::StrokePolyline { .. }
        | C::DrawMarkersBatch { .. } => render_canvas_batch_variants_skia(pixmap, cmd, ctx),
        C::StrokeRect { .. } | C::StrokeLine { .. } | C::FillPath { .. } | C::StrokePath { .. } => {
            render_canvas_stroke_or_path_skia(pixmap, cmd, ctx)
        }
        C::FillRect { .. }
        | C::FillCircle { .. }
        | C::SetTransform(_)
        | C::PushClip { .. }
        | C::PopClip
        | C::FillGradient { .. }
        | C::DrawText { .. }
        | C::DrawImage { .. } => {}
    }
}

fn render_canvas_batch_variants_skia(
    pixmap: &mut tiny_skia::Pixmap,
    cmd: &CanvasCommand,
    ctx: SkiaPaintCtx<'_>,
) {
    use CanvasCommand as C;
    match cmd {
        C::FillRectsBatch { rects } => {
            tiny_skia_batch::render_rects_batch(pixmap, rects, ctx.opacity, ctx.tx, ctx.mask);
        }
        C::StrokeSegmentsBatch {
            segments,
            line_width,
            line_cap,
        } => {
            tiny_skia_batch::render_segments_batch(
                pixmap,
                segments,
                (*line_width, *line_cap),
                ctx.opacity,
                ctx.tx,
                ctx.mask,
            );
        }
        C::StrokePolyline {
            points,
            line_width,
            line_cap,
            line_join,
            paint,
            dash,
            dash_offset,
        } => {
            tiny_skia_batch::render_polyline_skia(
                pixmap,
                points,
                (*line_width, *line_cap, *line_join),
                paint,
                (dash, *dash_offset),
                (ctx.opacity, ctx.tx, ctx.mask),
            );
        }
        C::DrawMarkersBatch { shape, markers } => {
            tiny_skia_batch::render_markers_batch_skia(
                pixmap,
                *shape,
                markers,
                ctx.opacity,
                ctx.tx,
                ctx.mask,
            );
        }
        C::FillRect { .. }
        | C::StrokeRect { .. }
        | C::FillCircle { .. }
        | C::StrokeLine { .. }
        | C::FillPath { .. }
        | C::StrokePath { .. }
        | C::SetTransform(_)
        | C::PushClip { .. }
        | C::PopClip
        | C::FillGradient { .. }
        | C::DrawText { .. }
        | C::DrawImage { .. } => {}
    }
}

fn render_canvas_stroke_or_path_skia(
    pixmap: &mut tiny_skia::Pixmap,
    cmd: &CanvasCommand,
    ctx: SkiaPaintCtx<'_>,
) {
    match cmd {
        CanvasCommand::StrokeRect {
            x,
            y,
            w,
            h,
            line_width,
            color,
        } if *w > 0.0 && *h > 0.0 && *line_width > 0.0 => {
            if let Some(r) = tiny_skia::Rect::from_xywh(*x, *y, *w, *h) {
                let p = tiny_skia::PathBuilder::from_rect(r);
                let style = (
                    *color,
                    *line_width,
                    CanvasLineCap::Butt,
                    CanvasLineJoin::Miter,
                );
                stroke_skia_path_styled(pixmap, &p, style, ctx);
            }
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
            let mut pb = tiny_skia::PathBuilder::new();
            pb.move_to(*x1, *y1);
            pb.line_to(*x2, *y2);
            if let Some(p) = pb.finish() {
                let style = (*color, *line_width, *line_cap, CanvasLineJoin::Miter);
                stroke_skia_path_styled(pixmap, &p, style, ctx);
            }
        }
        CanvasCommand::FillPath {
            segments,
            fill_rule,
            color,
        } => {
            if let Some(p) = build_skia_path(segments) {
                fill_skia_path_with_rule(pixmap, &p, *color, to_skia_fill_rule(*fill_rule), ctx);
            }
        }
        CanvasCommand::StrokePath {
            segments,
            line_width,
            line_cap,
            line_join,
            color,
        } => {
            if let Some(p) = build_skia_path(segments) {
                let style = (*color, *line_width, *line_cap, *line_join);
                stroke_skia_path_styled(pixmap, &p, style, ctx);
            }
        }
        CanvasCommand::FillRect { .. }
        | CanvasCommand::StrokeRect { .. }
        | CanvasCommand::FillCircle { .. }
        | CanvasCommand::FillRectsBatch { .. }
        | CanvasCommand::StrokeSegmentsBatch { .. }
        | CanvasCommand::StrokePolyline { .. }
        | CanvasCommand::DrawMarkersBatch { .. }
        | CanvasCommand::SetTransform(_)
        | CanvasCommand::PushClip { .. }
        | CanvasCommand::PopClip
        | CanvasCommand::FillGradient { .. }
        | CanvasCommand::DrawText { .. }
        | CanvasCommand::DrawImage { .. } => {}
    }
}
