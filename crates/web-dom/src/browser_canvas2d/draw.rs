//! Canvas 2D primitive drawing, path replay, gradient fill, text, and RGBA blit helpers.

use super::paint_style::{build_js_canvas_gradient, cap_str, color_css, join_str};
use crate::backend::clamp_src_and_dst;
use krui_style::{Affine2, Color, LayoutRect};
use krui_ui_types::{
    CanvasFillRule, CanvasGradient, CanvasLineCap, CanvasLineJoin, CanvasTextAlign, PathSegment,
};
use std::cell::RefCell;
use wasm_bindgen::{Clamped, JsCast};

pub(super) fn draw_fill_rect(
    ctx: &web_sys::CanvasRenderingContext2d,
    (x, y, w, h): (f32, f32, f32, f32),
    r: f32,
    color: Color,
) {
    if !x.is_finite()
        || !y.is_finite()
        || !w.is_finite()
        || !h.is_finite()
        || !r.is_finite()
        || w <= 0.0
        || h <= 0.0
    {
        return;
    }
    ctx.set_fill_style_str(&color_css(color));
    if r <= 0.1 {
        ctx.fill_rect(x as f64, y as f64, w as f64, h as f64);
        return;
    }
    let rr = r.min(w * 0.5).min(h * 0.5).max(0.0) as f64;
    let (x0, y0, wf, hf) = (x as f64, y as f64, w as f64, h as f64);
    ctx.begin_path();
    ctx.move_to(x0 + rr, y0);
    ctx.line_to(x0 + wf - rr, y0);
    ctx.quadratic_curve_to(x0 + wf, y0, x0 + wf, y0 + rr);
    ctx.line_to(x0 + wf, y0 + hf - rr);
    ctx.quadratic_curve_to(x0 + wf, y0 + hf, x0 + wf - rr, y0 + hf);
    ctx.line_to(x0 + rr, y0 + hf);
    ctx.quadratic_curve_to(x0, y0 + hf, x0, y0 + hf - rr);
    ctx.line_to(x0, y0 + rr);
    ctx.quadratic_curve_to(x0, y0, x0 + rr, y0);
    ctx.close_path();
    ctx.fill();
}

pub(super) fn replay_segments(ctx: &web_sys::CanvasRenderingContext2d, segments: &[PathSegment]) {
    ctx.begin_path();
    for &seg in segments {
        match seg {
            PathSegment::MoveTo(x, y) => ctx.move_to(x as f64, y as f64),
            PathSegment::LineTo(x, y) => ctx.line_to(x as f64, y as f64),
            PathSegment::QuadTo { cx, cy, x, y } => {
                ctx.quadratic_curve_to(cx as f64, cy as f64, x as f64, y as f64);
            }
            PathSegment::CubicTo {
                c1x,
                c1y,
                c2x,
                c2y,
                x,
                y,
            } => ctx.bezier_curve_to(
                c1x as f64, c1y as f64, c2x as f64, c2y as f64, x as f64, y as f64,
            ),
            PathSegment::Arc {
                cx,
                cy,
                rx,
                ry,
                start_rad,
                sweep_rad,
                x_rotation_rad,
            } => {
                drop(ctx.ellipse_with_anticlockwise(
                    cx as f64,
                    cy as f64,
                    rx.abs().max(0.01) as f64,
                    ry.abs().max(0.01) as f64,
                    x_rotation_rad as f64,
                    start_rad as f64,
                    (start_rad + sweep_rad) as f64,
                    sweep_rad < 0.0,
                ));
            }
            PathSegment::Close => ctx.close_path(),
        }
    }
}

pub(super) fn apply_affine(
    ctx: &web_sys::CanvasRenderingContext2d,
    m: Affine2,
    (sx, sy): (f32, f32),
) {
    let (dx, dy) = (sx as f64, sy as f64);
    drop(ctx.set_transform(
        m.a as f64 * dx,
        m.b as f64 * dy,
        m.c as f64 * dx,
        m.d as f64 * dy,
        m.tx as f64 * dx,
        m.ty as f64 * dy,
    ));
}

pub(super) fn fill_with_rule(ctx: &web_sys::CanvasRenderingContext2d, rule: CanvasFillRule) {
    let winding = match rule {
        CanvasFillRule::NonZero => web_sys::CanvasWindingRule::Nonzero,
        CanvasFillRule::EvenOdd => web_sys::CanvasWindingRule::Evenodd,
    };
    ctx.fill_with_canvas_winding_rule(winding);
}

pub(super) fn clip_with_rule(ctx: &web_sys::CanvasRenderingContext2d, rule: CanvasFillRule) {
    let winding = match rule {
        CanvasFillRule::NonZero => web_sys::CanvasWindingRule::Nonzero,
        CanvasFillRule::EvenOdd => web_sys::CanvasWindingRule::Evenodd,
    };
    ctx.clip_with_canvas_winding_rule(winding);
}

pub(super) fn fill_gradient(
    ctx: &web_sys::CanvasRenderingContext2d,
    segments: &[PathSegment],
    rule: CanvasFillRule,
    grad: &CanvasGradient,
    alpha: f32,
) {
    let Some(g) = build_js_canvas_gradient(ctx, grad, alpha) else {
        return;
    };
    replay_segments(ctx, segments);
    ctx.set_fill_style_canvas_gradient(&g);
    fill_with_rule(ctx, rule);
}

pub(super) fn draw_text(
    ctx: &web_sys::CanvasRenderingContext2d,
    text: &str,
    (x, y): (f32, f32),
    (font_size, font_weight): (f32, u16),
    color: Color,
    align: CanvasTextAlign,
) {
    if !x.is_finite() || !y.is_finite() || !font_size.is_finite() || font_size <= 0.0 {
        return;
    }
    ctx.set_font(&format!(
        "{font_weight} {font_size:.1}px Roboto, sans-serif"
    ));
    ctx.set_fill_style_str(&color_css(color));
    ctx.set_text_align(match align {
        CanvasTextAlign::Left => "left",
        CanvasTextAlign::Center => "center",
        CanvasTextAlign::Right => "right",
    });
    ctx.set_text_baseline("top");
    drop(ctx.fill_text(text, x as f64, y as f64));
}

thread_local! {
    static SCRATCH_RGBA_CANVAS: RefCell<Option<web_sys::HtmlCanvasElement>> = const { RefCell::new(None) };
}

pub(super) struct DecodedRgbaDraw<'a> {
    pub(super) rgba: &'a [u8],
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) src_rect: Option<[f32; 4]>,
    pub(super) dst: LayoutRect,
    pub(super) alpha: f32,
}

pub(super) fn draw_decoded_rgba(
    ctx: &web_sys::CanvasRenderingContext2d,
    draw: DecodedRgbaDraw<'_>,
) {
    let DecodedRgbaDraw {
        rgba,
        width: w,
        height: h,
        src_rect,
        dst,
        alpha,
    } = draw;
    if !dst.x.is_finite()
        || !dst.y.is_finite()
        || !dst.width.is_finite()
        || !dst.height.is_finite()
        || dst.width <= 0.0
        || dst.height <= 0.0
        || !alpha.is_finite()
    {
        return;
    }
    let mapped_blit = match src_rect {
        Some(rect) => {
            let Some(mapped) = clamp_src_and_dst(rect, w, h, dst) else {
                return;
            };
            Some(mapped)
        }
        None => None,
    };
    let Some(expected_len) = (w as usize)
        .checked_mul(h as usize)
        .and_then(|px| px.checked_mul(4))
    else {
        return;
    };
    if w == 0 || h == 0 || rgba.len() != expected_len {
        return;
    }
    SCRATCH_RGBA_CANVAS.with(|slot| {
        let mut cell = slot.borrow_mut();
        if cell.is_none() {
            let created = web_sys::window()
                .and_then(|win| win.document())
                .and_then(|doc| doc.create_element("canvas").ok())
                .and_then(|el| el.dyn_into::<web_sys::HtmlCanvasElement>().ok());
            *cell = created;
        }
        let Some(tmp) = cell.as_ref() else {
            return;
        };
        if tmp.width() != w {
            tmp.set_width(w);
        }
        if tmp.height() != h {
            tmp.set_height(h);
        }
        let Ok(Some(obj)) = tmp.get_context("2d") else {
            return;
        };
        let Ok(tctx) = obj.dyn_into::<web_sys::CanvasRenderingContext2d>() else {
            return;
        };
        tctx.clear_rect(0.0, 0.0, w as f64, h as f64);
        if let Ok(img_data) = web_sys::ImageData::new_with_u8_clamped_array(Clamped(rgba), w) {
            drop(tctx.put_image_data(&img_data, 0.0, 0.0));
            ctx.save();
            ctx.set_global_alpha(alpha.clamp(0.0, 1.0) as f64);
            ctx.set_image_smoothing_enabled(true);
            drop(js_sys::Reflect::set(
                ctx.as_ref(),
                &wasm_bindgen::JsValue::from_str("imageSmoothingQuality"),
                &wasm_bindgen::JsValue::from_str("high"),
            ));
            if let Some(m) = mapped_blit {
                drop(
                    ctx.draw_image_with_html_canvas_element_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(
                        tmp, m.src[0], m.src[1], m.src[2], m.src[3], m.dst[0], m.dst[1], m.dst[2],
                        m.dst[3],
                    ),
                );
            } else {
                drop(ctx.draw_image_with_html_canvas_element_and_dw_and_dh(
                    tmp,
                    dst.x as f64,
                    dst.y as f64,
                    dst.width as f64,
                    dst.height as f64,
                ));
            }
            ctx.restore();
        }
    });
}

pub(super) fn draw_stroke_rect(
    ctx: &web_sys::CanvasRenderingContext2d,
    (x, y, w, h): (f32, f32, f32, f32),
    line_width: f32,
    color: Color,
) {
    if !x.is_finite()
        || !y.is_finite()
        || !w.is_finite()
        || !h.is_finite()
        || !line_width.is_finite()
        || w <= 0.0
        || h <= 0.0
        || line_width <= 0.0
    {
        return;
    }
    ctx.set_stroke_style_str(&color_css(color));
    ctx.set_line_width(line_width as f64);
    ctx.stroke_rect(x as f64, y as f64, w as f64, h as f64);
}

pub(super) fn draw_fill_circle(
    ctx: &web_sys::CanvasRenderingContext2d,
    cx: f32,
    cy: f32,
    radius: f32,
    color: Color,
) {
    if !cx.is_finite() || !cy.is_finite() || !radius.is_finite() || radius <= 0.0 {
        return;
    }
    ctx.begin_path();
    drop(ctx.arc(
        cx as f64,
        cy as f64,
        radius as f64,
        0.0,
        std::f64::consts::TAU,
    ));
    ctx.set_fill_style_str(&color_css(color));
    ctx.fill();
}

pub(super) fn draw_stroke_line(
    ctx: &web_sys::CanvasRenderingContext2d,
    (x1, y1, x2, y2): (f32, f32, f32, f32),
    line_width: f32,
    line_cap: CanvasLineCap,
    color: Color,
) {
    if !x1.is_finite()
        || !y1.is_finite()
        || !x2.is_finite()
        || !y2.is_finite()
        || !line_width.is_finite()
        || line_width <= 0.0
    {
        return;
    }
    ctx.begin_path();
    ctx.move_to(x1 as f64, y1 as f64);
    ctx.line_to(x2 as f64, y2 as f64);
    ctx.set_line_cap(cap_str(line_cap));
    ctx.set_line_width(line_width as f64);
    ctx.set_stroke_style_str(&color_css(color));
    ctx.stroke();
}

pub(super) fn draw_fill_path(
    ctx: &web_sys::CanvasRenderingContext2d,
    segments: &[PathSegment],
    fill_rule: CanvasFillRule,
    color: Color,
) {
    replay_segments(ctx, segments);
    ctx.set_fill_style_str(&color_css(color));
    fill_with_rule(ctx, fill_rule);
}

pub(super) fn draw_stroke_path(
    ctx: &web_sys::CanvasRenderingContext2d,
    segments: &[PathSegment],
    line_width: f32,
    line_cap: CanvasLineCap,
    line_join: CanvasLineJoin,
    color: Color,
) {
    if !line_width.is_finite() || line_width <= 0.0 {
        return;
    }
    replay_segments(ctx, segments);
    ctx.set_line_cap(cap_str(line_cap));
    ctx.set_line_join(join_str(line_join));
    ctx.set_line_width(line_width as f64);
    ctx.set_stroke_style_str(&color_css(color));
    ctx.stroke();
}
