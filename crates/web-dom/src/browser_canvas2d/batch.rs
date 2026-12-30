//! Batched HTML5 `<canvas>` 2D command execution minimizing WASM-JS boundary crossings.

use super::paint_style::{build_js_canvas_gradient, cap_str, color_css, join_str};
use krui_style::Color;
use krui_ui_types::{
    BatchMarker, BatchRect, BatchSegment, CanvasLineCap, CanvasLineJoin, CanvasMarkerShape,
    CanvasStrokePaint,
};

/// Named stroke context replacing anonymous tuples in [`draw_polyline_batch`].
pub(super) struct PolylineStrokeSpec<'a> {
    pub points: &'a [[f32; 2]],
    pub line_width: f32,
    pub line_cap: CanvasLineCap,
    pub line_join: CanvasLineJoin,
    pub paint: &'a CanvasStrokePaint,
    pub dash: &'a [f32],
    pub dash_offset: f32,
}

pub(super) fn draw_rects_batch(ctx: &web_sys::CanvasRenderingContext2d, rects: &[BatchRect]) {
    let mut last_color: Option<Color> = None;
    for r in rects {
        if !r.x.is_finite()
            || !r.y.is_finite()
            || !r.w.is_finite()
            || !r.h.is_finite()
            || r.w <= 0.0
            || r.h <= 0.0
            || r.color.a == 0
        {
            continue;
        }
        if last_color != Some(r.color) {
            ctx.set_fill_style_str(&color_css(r.color));
            last_color = Some(r.color);
        }
        ctx.fill_rect(r.x as f64, r.y as f64, r.w as f64, r.h as f64);
    }
}

pub(super) fn draw_segments_batch(
    ctx: &web_sys::CanvasRenderingContext2d,
    segments: &[BatchSegment],
    line_width: f32,
    line_cap: CanvasLineCap,
) {
    if !line_width.is_finite() || line_width <= 0.0 {
        return;
    }
    ctx.set_line_width(line_width as f64);
    ctx.set_line_cap(cap_str(line_cap));
    let mut cur_color: Option<Color> = None;
    let mut has_path = false;
    for s in segments {
        if s.color.a == 0
            || !s.x1.is_finite()
            || !s.y1.is_finite()
            || !s.x2.is_finite()
            || !s.y2.is_finite()
        {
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

pub(super) fn draw_polyline_batch(
    ctx: &web_sys::CanvasRenderingContext2d,
    spec: &PolylineStrokeSpec<'_>,
) {
    if spec.points.len() < 2 || !spec.line_width.is_finite() || spec.line_width <= 0.0 {
        return;
    }
    match spec.paint {
        CanvasStrokePaint::Solid(c) => ctx.set_stroke_style_str(&color_css(*c)),
        CanvasStrokePaint::Gradient(g) => {
            let Some(js_grad) = build_js_canvas_gradient(ctx, g, 1.0) else {
                return;
            };
            ctx.set_stroke_style_canvas_gradient(&js_grad);
        }
    }
    let has_dash = !spec.dash.is_empty();
    let mut applied_dash = false;
    if has_dash {
        let arr = js_sys::Array::new();
        for &d in spec.dash {
            if d.is_finite() && d >= 0.0 {
                arr.push(&wasm_bindgen::JsValue::from_f64(d as f64));
            }
        }
        if arr.length() > 0 {
            drop(ctx.set_line_dash(&arr));
            let offset = if spec.dash_offset.is_finite() {
                spec.dash_offset as f64
            } else {
                0.0
            };
            ctx.set_line_dash_offset(offset);
            applied_dash = true;
        }
    }
    ctx.set_line_width(spec.line_width as f64);
    ctx.set_line_cap(cap_str(spec.line_cap));
    ctx.set_line_join(join_str(spec.line_join));
    ctx.begin_path();
    let mut pending_start: Option<[f32; 2]> = None;
    let mut in_run = false;
    let mut has_segment = false;
    for &pt in spec.points {
        if !pt[0].is_finite() || !pt[1].is_finite() {
            pending_start = None;
            in_run = false;
            continue;
        }
        if !in_run {
            if let Some(start) = pending_start.replace(pt) {
                ctx.move_to(start[0] as f64, start[1] as f64);
                ctx.line_to(pt[0] as f64, pt[1] as f64);
                in_run = true;
                has_segment = true;
                pending_start = None;
            }
        } else {
            ctx.line_to(pt[0] as f64, pt[1] as f64);
        }
    }
    if has_segment {
        ctx.stroke();
    }
    if applied_dash {
        drop(ctx.set_line_dash(&js_sys::Array::new()));
        ctx.set_line_dash_offset(0.0);
    }
}

pub(super) fn draw_markers_batch(
    ctx: &web_sys::CanvasRenderingContext2d,
    shape: CanvasMarkerShape,
    markers: &[BatchMarker],
) {
    let mut last_fill: Option<Color> = None;
    let mut last_stroke: Option<Color> = None;
    let mut last_sw = -1.0_f32;
    for m in markers {
        if !m.x.is_finite() || !m.y.is_finite() || !m.radius.is_finite() || m.radius <= 0.0 {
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
        if sw.is_finite()
            && sw > 0.0
            && sc.a > 0
            && (line_only || shape == CanvasMarkerShape::Ring || m.stroke.a > 0)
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
            drop(ctx.arc(xf, yf, rf, 0.0, std::f64::consts::TAU));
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
