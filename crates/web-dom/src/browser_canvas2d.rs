//! Browser HTML5 `<canvas>` 2D renderer executing [`CanvasDraw`] + `ResizeObserver`.

use krui_style::{Affine2, Color};
use krui_ui_types::{
    CanvasCommand, CanvasFillRule, CanvasGradient, CanvasLineCap, CanvasLineJoin, CanvasTextAlign,
    PathSegment, Size,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{Clamped, JsCast};

pub(crate) struct CanvasBinding {
    observer: web_sys::ResizeObserver,
    _observer_cb: Closure<dyn FnMut(js_sys::Array)>,
    win: Option<web_sys::Window>,
    win_resize_cb: Option<Closure<dyn FnMut(web_sys::Event)>>,
    cached_size: Rc<Cell<Size>>,
    cached_dpr: Rc<Cell<f32>>,
    ctx2d: Option<web_sys::CanvasRenderingContext2d>,
}

impl Drop for CanvasBinding {
    fn drop(&mut self) {
        self.observer.disconnect();
        if let (Some(win), Some(cb)) = (&self.win, &self.win_resize_cb) {
            let _ = win.remove_event_listener_with_callback("resize", cb.as_ref().unchecked_ref());
        }
    }
}

fn measure_window_dpr() -> f32 {
    web_sys::window()
        .map(|w| w.device_pixel_ratio() as f32)
        .unwrap_or(1.0)
        .max(1.0)
}

impl CanvasBinding {
    pub(crate) fn new(canvas: web_sys::HtmlCanvasElement, on_resize: Rc<dyn Fn()>) -> Option<Self> {
        let cached_size = Rc::new(Cell::new(canvas_logical_size(&canvas)));
        let cached_dpr = Rc::new(Cell::new(measure_window_dpr()));
        let ctx2d = canvas
            .get_context("2d")
            .ok()
            .flatten()
            .and_then(|o| o.dyn_into::<web_sys::CanvasRenderingContext2d>().ok());

        let (obs_canvas, obs_size, obs_dpr) = (
            canvas.clone(),
            Rc::clone(&cached_size),
            Rc::clone(&cached_dpr),
        );
        let on_resize_win = Rc::clone(&on_resize);
        let observer_cb = Closure::wrap(Box::new(move |_: js_sys::Array| {
            obs_size.set(canvas_logical_size(&obs_canvas));
            obs_dpr.set(measure_window_dpr());
            on_resize();
        }) as Box<dyn FnMut(js_sys::Array)>);
        let observer = web_sys::ResizeObserver::new(observer_cb.as_ref().unchecked_ref()).ok()?;
        observer.observe(canvas.as_ref());

        let (win_canvas, win_size, win_dpr) =
            (canvas, Rc::clone(&cached_size), Rc::clone(&cached_dpr));
        let win = web_sys::window();
        let win_resize_cb = win.as_ref().and_then(|w| {
            let cb = Closure::wrap(Box::new(move |_: web_sys::Event| {
                win_size.set(canvas_logical_size(&win_canvas));
                win_dpr.set(measure_window_dpr());
                on_resize_win();
            }) as Box<dyn FnMut(web_sys::Event)>);
            w.add_event_listener_with_callback("resize", cb.as_ref().unchecked_ref())
                .ok()
                .map(|()| cb)
        });
        Some(Self {
            observer,
            _observer_cb: observer_cb,
            win,
            win_resize_cb,
            cached_size,
            cached_dpr,
            ctx2d,
        })
    }

    pub(crate) fn logical_size(&self, canvas: &web_sys::HtmlCanvasElement) -> Size {
        let sz = self.cached_size.get();
        if sz.width > 1.0 && sz.height > 1.0 {
            return sz;
        }
        let measured = canvas_logical_size(canvas);
        if measured.width > 1.0 && measured.height > 1.0 {
            self.cached_size.set(measured);
        }
        measured
    }
}

pub(crate) fn canvas_logical_size(canvas: &web_sys::HtmlCanvasElement) -> Size {
    let rect = canvas.get_bounding_client_rect();
    Size::new(
        (rect.width() as f32).max(1.0),
        (rect.height() as f32).max(1.0),
    )
}

pub(crate) fn color_css(c: Color) -> String {
    let alpha = c.a as f32 / 255.0;
    format!("rgba({}, {}, {}, {alpha:.4})", c.r, c.g, c.b)
}

pub(crate) fn render_canvas_commands(
    canvas: &web_sys::HtmlCanvasElement,
    binding: Option<&CanvasBinding>,
    size: Size,
    commands: &[CanvasCommand],
) {
    let dpr = binding
        .map(|b| b.cached_dpr.get().max(1.0))
        .unwrap_or_else(measure_window_dpr);
    let logical_w = size.width.max(1.0);
    let logical_h = size.height.max(1.0);
    let px_w = (logical_w * dpr).round().max(1.0) as u32;
    let px_h = (logical_h * dpr).round().max(1.0) as u32;
    if canvas.width() != px_w {
        canvas.set_width(px_w);
    }
    if canvas.height() != px_h {
        canvas.set_height(px_h);
    }
    let Some(ctx2d) = binding.and_then(|b| b.ctx2d.clone()).or_else(|| {
        canvas
            .get_context("2d")
            .ok()
            .flatten()
            .and_then(|o| o.dyn_into::<web_sys::CanvasRenderingContext2d>().ok())
    }) else {
        return;
    };
    let _ = ctx2d.set_transform(1.0, 0.0, 0.0, 1.0, 0.0, 0.0);
    ctx2d.clear_rect(0.0, 0.0, f64::from(px_w), f64::from(px_h));
    ctx2d.save();
    let scale_x = f64::from(px_w) / f64::from(logical_w);
    let scale_y = f64::from(px_h) / f64::from(logical_h);
    let _ = ctx2d.scale(scale_x, scale_y);
    let backing_scale = (scale_x as f32, scale_y as f32);
    for cmd in commands {
        execute_command(&ctx2d, cmd, backing_scale);
    }
    ctx2d.restore();
}

fn execute_command(
    ctx: &web_sys::CanvasRenderingContext2d,
    cmd: &CanvasCommand,
    backing_scale: (f32, f32),
) {
    match cmd {
        CanvasCommand::FillRect {
            x,
            y,
            w,
            h,
            radius,
            color,
        } => draw_fill_rect(ctx, *x, *y, *w, *h, *radius, *color),
        CanvasCommand::StrokeRect {
            x,
            y,
            w,
            h,
            line_width,
            color,
        } => {
            ctx.set_stroke_style_str(&color_css(*color));
            ctx.set_line_width(*line_width as f64);
            ctx.stroke_rect(*x as f64, *y as f64, *w as f64, *h as f64);
        }
        CanvasCommand::FillCircle {
            cx,
            cy,
            radius,
            color,
        } => {
            ctx.begin_path();
            let _ = ctx.arc(
                *cx as f64,
                *cy as f64,
                (*radius).max(0.0) as f64,
                0.0,
                std::f64::consts::TAU,
            );
            ctx.set_fill_style_str(&color_css(*color));
            ctx.fill();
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
            ctx.begin_path();
            ctx.move_to(*x1 as f64, *y1 as f64);
            ctx.line_to(*x2 as f64, *y2 as f64);
            ctx.set_line_cap(cap_str(*line_cap));
            ctx.set_line_width(*line_width as f64);
            ctx.set_stroke_style_str(&color_css(*color));
            ctx.stroke();
        }
        other => execute_complex_command(ctx, other, backing_scale),
    }
}

fn execute_complex_command(
    ctx: &web_sys::CanvasRenderingContext2d,
    cmd: &CanvasCommand,
    backing_scale: (f32, f32),
) {
    match cmd {
        CanvasCommand::FillPath {
            segments,
            fill_rule,
            color,
        } => {
            replay_segments(ctx, segments);
            ctx.set_fill_style_str(&color_css(*color));
            fill_with_rule(ctx, *fill_rule);
        }
        CanvasCommand::StrokePath {
            segments,
            line_width,
            line_cap,
            line_join,
            color,
        } => {
            replay_segments(ctx, segments);
            ctx.set_line_cap(cap_str(*line_cap));
            ctx.set_line_join(join_str(*line_join));
            ctx.set_line_width(*line_width as f64);
            ctx.set_stroke_style_str(&color_css(*color));
            ctx.stroke();
        }
        CanvasCommand::SetTransform(m) => apply_affine(ctx, *m, backing_scale),
        CanvasCommand::PushClip {
            segments,
            fill_rule,
        } => {
            ctx.save();
            replay_segments(ctx, segments);
            clip_with_rule(ctx, *fill_rule);
        }
        CanvasCommand::PopClip => ctx.restore(),
        CanvasCommand::FillGradient {
            segments,
            fill_rule,
            gradient,
            alpha,
        } => fill_gradient(ctx, segments, *fill_rule, gradient, *alpha),
        CanvasCommand::DrawText {
            text,
            x,
            y,
            font_size,
            font_weight,
            color,
            align,
        } => draw_text(ctx, text, *x, *y, *font_size, *font_weight, *color, *align),
        CanvasCommand::DrawImage {
            source: krui_ui_types::ImageSource::Decoded(img),
            dst_rect,
            alpha,
            ..
        } => {
            draw_decoded_rgba(ctx, &img.rgba8, img.width, img.height, *dst_rect, *alpha);
        }
        other if super::browser_canvas2d_batch::execute_batch_command(ctx, other) => {}
        _ => {}
    }
}

fn draw_fill_rect(
    ctx: &web_sys::CanvasRenderingContext2d,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    color: Color,
) {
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

fn replay_segments(ctx: &web_sys::CanvasRenderingContext2d, segments: &[PathSegment]) {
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
                let _ = ctx.ellipse_with_anticlockwise(
                    cx as f64,
                    cy as f64,
                    rx.abs().max(0.01) as f64,
                    ry.abs().max(0.01) as f64,
                    x_rotation_rad as f64,
                    start_rad as f64,
                    (start_rad + sweep_rad) as f64,
                    sweep_rad < 0.0,
                );
            }
            PathSegment::Close => ctx.close_path(),
        }
    }
}

fn apply_affine(ctx: &web_sys::CanvasRenderingContext2d, m: Affine2, (sx, sy): (f32, f32)) {
    let (dx, dy) = (sx as f64, sy as f64);
    let _ = ctx.set_transform(
        m.a as f64 * dx,
        m.b as f64 * dy,
        m.c as f64 * dx,
        m.d as f64 * dy,
        m.tx as f64 * dx,
        m.ty as f64 * dy,
    );
}

fn fill_with_rule(ctx: &web_sys::CanvasRenderingContext2d, rule: CanvasFillRule) {
    let winding = match rule {
        CanvasFillRule::NonZero => web_sys::CanvasWindingRule::Nonzero,
        CanvasFillRule::EvenOdd => web_sys::CanvasWindingRule::Evenodd,
    };
    ctx.fill_with_canvas_winding_rule(winding);
}

fn clip_with_rule(ctx: &web_sys::CanvasRenderingContext2d, rule: CanvasFillRule) {
    let winding = match rule {
        CanvasFillRule::NonZero => web_sys::CanvasWindingRule::Nonzero,
        CanvasFillRule::EvenOdd => web_sys::CanvasWindingRule::Evenodd,
    };
    ctx.clip_with_canvas_winding_rule(winding);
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

fn fill_gradient(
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

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn draw_text(
    ctx: &web_sys::CanvasRenderingContext2d,
    text: &str,
    x: f32,
    y: f32,
    font_size: f32,
    font_weight: u16,
    color: Color,
    align: CanvasTextAlign,
) {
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
    let _ = ctx.fill_text(text, x as f64, y as f64);
}

thread_local! {
    static SCRATCH_RGBA_CANVAS: RefCell<Option<web_sys::HtmlCanvasElement>> = const { RefCell::new(None) };
}

fn draw_decoded_rgba(
    ctx: &web_sys::CanvasRenderingContext2d,
    rgba: &[u8],
    w: u32,
    h: u32,
    dst: krui_style::LayoutRect,
    alpha: f32,
) {
    if w == 0 || h == 0 || rgba.len() != (w as usize) * (h as usize) * 4 {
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
            let _ = tctx.put_image_data(&img_data, 0.0, 0.0);
            ctx.save();
            ctx.set_global_alpha(alpha.clamp(0.0, 1.0) as f64);
            ctx.set_image_smoothing_enabled(true);
            let _ = js_sys::Reflect::set(
                ctx.as_ref(),
                &wasm_bindgen::JsValue::from_str("imageSmoothingQuality"),
                &wasm_bindgen::JsValue::from_str("high"),
            );
            let _ = ctx.draw_image_with_html_canvas_element_and_dw_and_dh(
                tmp,
                dst.x as f64,
                dst.y as f64,
                dst.width as f64,
                dst.height as f64,
            );
            ctx.restore();
        }
    });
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
