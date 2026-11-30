//! Batched HTML5 `<canvas>` 2D command execution minimizing WASM-JS boundary crossings.

use super::browser_canvas2d::{build_js_canvas_gradient, cap_str, color_css, join_str};
use krui_style::Color;
use krui_ui_types::{
    BatchMarker, BatchRect, BatchSegment, CanvasCommand, CanvasLineCap, CanvasMarkerShape,
    CanvasStrokePaint,
};

/// Executes batched 2D canvas primitives; returns `true` when handled.
pub(crate) fn execute_batch_command(
    ctx: &web_sys::CanvasRenderingContext2d,
    cmd: &CanvasCommand,
) -> bool {
    match cmd {
        CanvasCommand::FillRectsBatch { rects } => {
            draw_rects_batch(ctx, rects);
            true
        }
        CanvasCommand::StrokeSegmentsBatch {
            segments,
            line_width,
            line_cap,
        } => {
            draw_segments_batch(ctx, segments, *line_width, *line_cap);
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
            draw_polyline_batch(
                ctx,
                points,
                *line_width,
                *line_cap,
                *line_join,
                paint,
                (dash, *dash_offset),
            );
            true
        }
        CanvasCommand::DrawMarkersBatch { shape, markers } => {
            draw_markers_batch(ctx, *shape, markers);
            true
        }
        _ => false,
    }
}

fn draw_rects_batch(ctx: &web_sys::CanvasRenderingContext2d, rects: &[BatchRect]) {
    let mut last_color: Option<Color> = None;
    for r in rects {
        if r.w <= 0.0 || r.h <= 0.0 || r.color.a == 0 {
            continue;
        }
        if last_color != Some(r.color) {
            ctx.set_fill_style_str(&color_css(r.color));
            last_color = Some(r.color);
        }
        ctx.fill_rect(r.x as f64, r.y as f64, r.w as f64, r.h as f64);
    }
}

fn draw_segments_batch(
    ctx: &web_sys::CanvasRenderingContext2d,
    segments: &[BatchSegment],
    line_width: f32,
    line_cap: CanvasLineCap,
) {
    ctx.set_line_width(line_width as f64);
    ctx.set_line_cap(cap_str(line_cap));
    let mut cur_color: Option<Color> = None;
    let mut has_path = false;
    for s in segments {
        if s.color.a == 0 {
            continue;
        }
        if cur_color != Some(s.color) {
            if has_path {
                ctx.stroke();
            }
            ctx.begin_path();
            ctx.set_stroke_style_str(&color_css(s.color));
            cur_color = Some(s.color);
            has_path = true;
        }
        ctx.move_to(s.x1 as f64, s.y1 as f64);
        ctx.line_to(s.x2 as f64, s.y2 as f64);
    }
    if has_path {
        ctx.stroke();
    }
}

fn draw_polyline_batch(
    ctx: &web_sys::CanvasRenderingContext2d,
    points: &[[f32; 2]],
    line_width: f32,
    line_cap: krui_ui_types::CanvasLineCap,
    line_join: krui_ui_types::CanvasLineJoin,
    paint: &CanvasStrokePaint,
    (dash, dash_offset): (&[f32], f32),
) {
    if points.len() < 2 {
        return;
    }
    if !dash.is_empty() {
        let arr = js_sys::Array::new();
        for &d in dash {
            arr.push(&wasm_bindgen::JsValue::from_f64(d as f64));
        }
        let _ = ctx.set_line_dash(&arr);
        ctx.set_line_dash_offset(dash_offset as f64);
    }
    ctx.set_line_width(line_width as f64);
    ctx.set_line_cap(cap_str(line_cap));
    ctx.set_line_join(join_str(line_join));
    match paint {
        CanvasStrokePaint::Solid(c) => ctx.set_stroke_style_str(&color_css(*c)),
        CanvasStrokePaint::Gradient(g) => {
            if let Some(js_grad) = build_js_canvas_gradient(ctx, g, 1.0) {
                ctx.set_stroke_style_canvas_gradient(&js_grad);
            }
        }
    }
    ctx.begin_path();
    ctx.move_to(points[0][0] as f64, points[0][1] as f64);
    for pt in &points[1..] {
        ctx.line_to(pt[0] as f64, pt[1] as f64);
    }
    ctx.stroke();
    if !dash.is_empty() {
        let _ = ctx.set_line_dash(&js_sys::Array::new());
        ctx.set_line_dash_offset(0.0);
    }
}

fn draw_markers_batch(
    ctx: &web_sys::CanvasRenderingContext2d,
    shape: CanvasMarkerShape,
    markers: &[BatchMarker],
) {
    let mut last_fill: Option<Color> = None;
    let mut last_stroke: Option<Color> = None;
    let mut last_sw = -1.0_f32;
    for m in markers {
        if m.radius <= 0.0 {
            continue;
        }
        let line_only = matches!(shape, CanvasMarkerShape::Cross | CanvasMarkerShape::Plus);
        trace_marker_js(ctx, shape, m.x, m.y, m.radius);
        if !line_only && shape != CanvasMarkerShape::Ring && m.fill.a > 0 {
            if last_fill != Some(m.fill) {
                ctx.set_fill_style_str(&color_css(m.fill));
                last_fill = Some(m.fill);
            }
            ctx.fill();
        }
        let sw = if line_only || shape == CanvasMarkerShape::Ring {
            m.stroke_width.max(1.4)
        } else {
            m.stroke_width
        };
        let sc = if m.stroke.a > 0 { m.stroke } else { m.fill };
        if sw > 0.0 && sc.a > 0 && (line_only || shape == CanvasMarkerShape::Ring || m.stroke.a > 0)
        {
            if last_stroke != Some(sc) {
                ctx.set_stroke_style_str(&color_css(sc));
                last_stroke = Some(sc);
            }
            if (last_sw - sw).abs() > 1e-4 {
                ctx.set_line_width(sw as f64);
                last_sw = sw;
            }
            ctx.stroke();
        }
    }
}

fn trace_marker_js(
    ctx: &web_sys::CanvasRenderingContext2d,
    shape: CanvasMarkerShape,
    x: f32,
    y: f32,
    r: f32,
) {
    let (xf, yf, rf) = (x as f64, y as f64, r as f64);
    ctx.begin_path();
    match shape {
        CanvasMarkerShape::Circle | CanvasMarkerShape::Ring => {
            let _ = ctx.arc(xf, yf, rf, 0.0, std::f64::consts::TAU);
        }
        CanvasMarkerShape::Square => {
            ctx.rect(xf - rf, yf - rf, rf * 2.0, rf * 2.0);
        }
        CanvasMarkerShape::Diamond => {
            ctx.move_to(xf, yf - rf);
            ctx.line_to(xf + rf, yf);
            ctx.line_to(xf, yf + rf);
            ctx.line_to(xf - rf, yf);
            ctx.close_path();
        }
        CanvasMarkerShape::TriangleUp | CanvasMarkerShape::TriangleDown => {
            let s = if shape == CanvasMarkerShape::TriangleUp {
                1.0
            } else {
                -1.0
            };
            ctx.move_to(xf, yf - rf * s);
            ctx.line_to(xf + rf * 0.9, yf + rf * 0.8 * s);
            ctx.line_to(xf - rf * 0.9, yf + rf * 0.8 * s);
            ctx.close_path();
        }
        CanvasMarkerShape::Cross => {
            let d = rf * 0.8;
            ctx.move_to(xf - d, yf - d);
            ctx.line_to(xf + d, yf + d);
            ctx.move_to(xf - d, yf + d);
            ctx.line_to(xf + d, yf - d);
        }
        CanvasMarkerShape::Plus => {
            ctx.move_to(xf - rf, yf);
            ctx.line_to(xf + rf, yf);
            ctx.move_to(xf, yf - rf);
            ctx.line_to(xf, yf + rf);
        }
    }
}
