//! Color formatting, canvas gradient construction, and stroke cap/join helpers.

use krui_style::Color;
use krui_ui_types::{CanvasGradient, CanvasLineCap, CanvasLineJoin};

pub(crate) fn color_css(c: Color) -> String {
    let alpha = c.a as f32 / 255.0;
    format!("rgba({}, {}, {}, {alpha:.4})", c.r, c.g, c.b)
}

pub(crate) fn build_js_canvas_gradient(
    ctx: &web_sys::CanvasRenderingContext2d,
    grad: &CanvasGradient,
    alpha: f32,
) -> Option<web_sys::CanvasGradient> {
    let js_grad = match grad {
        CanvasGradient::Linear { x0, y0, x1, y1, .. } => {
            Ok(ctx.create_linear_gradient(*x0 as f64, *y0 as f64, *x1 as f64, *y1 as f64))
        }
        CanvasGradient::Radial {
            x0,
            y0,
            r0,
            x1,
            y1,
            r1,
            ..
        } => ctx.create_radial_gradient(
            *x0 as f64, *y0 as f64, *r0 as f64, *x1 as f64, *y1 as f64, *r1 as f64,
        ),
    };
    let g = js_grad.ok()?;
    for stop in grad.stops() {
        let mut c = stop.color;
        c.a = ((c.a as f32) * alpha.clamp(0.0, 1.0)).round() as u8;
        let _ = g.add_color_stop(stop.offset, &color_css(c));
    }
    Some(g)
}

pub(crate) fn cap_str(cap: CanvasLineCap) -> &'static str {
    match cap {
        CanvasLineCap::Butt => "butt",
        CanvasLineCap::Round => "round",
        CanvasLineCap::Square => "square",
    }
}

pub(crate) fn join_str(join: CanvasLineJoin) -> &'static str {
    match join {
        CanvasLineJoin::Miter => "miter",
        CanvasLineJoin::Round => "round",
        CanvasLineJoin::Bevel => "bevel",
    }
}
