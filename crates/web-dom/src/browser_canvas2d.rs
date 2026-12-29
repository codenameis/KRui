//! Browser HTML5 `<canvas>` 2D renderer executing [`CanvasDraw`] + `ResizeObserver`.

mod batch;
mod draw_ops;
pub(crate) mod paint_style;

use draw_ops::{
    DecodedRgbaDraw, apply_affine, clip_with_rule, draw_decoded_rgba, draw_fill_circle,
    draw_fill_path, draw_fill_rect, draw_stroke_line, draw_stroke_path, draw_stroke_rect,
    draw_text, fill_gradient, replay_segments,
};
use krui_ui_types::{CanvasCommand as C, ImageSource, Size};
use std::cell::Cell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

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
            drop(win.remove_event_listener_with_callback("resize", cb.as_ref().unchecked_ref()));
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

pub(crate) fn render_canvas_commands(
    canvas: &web_sys::HtmlCanvasElement,
    binding: Option<&CanvasBinding>,
    size: Size,
    commands: &[C],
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
    drop(ctx2d.set_transform(1.0, 0.0, 0.0, 1.0, 0.0, 0.0));
    ctx2d.clear_rect(0.0, 0.0, f64::from(px_w), f64::from(px_h));
    ctx2d.save();
    let scale_x = f64::from(px_w) / f64::from(logical_w);
    let scale_y = f64::from(px_h) / f64::from(logical_h);
    drop(ctx2d.scale(scale_x, scale_y));
    let backing_scale = (scale_x as f32, scale_y as f32);
    let mut clip_depth = 0_usize;
    for cmd in commands {
        execute_command(&ctx2d, cmd, backing_scale, &mut clip_depth);
    }
    while clip_depth > 0 {
        ctx2d.restore();
        clip_depth -= 1;
    }
    ctx2d.restore();
}

fn execute_command(
    ctx: &web_sys::CanvasRenderingContext2d,
    cmd: &C,
    backing_scale: (f32, f32),
    clip_depth: &mut usize,
) {
    match cmd {
        C::FillRect {
            x,
            y,
            w,
            h,
            radius,
            color,
        } => draw_fill_rect(ctx, (*x, *y, *w, *h), *radius, *color),
        C::StrokeRect {
            x,
            y,
            w,
            h,
            line_width,
            color,
        } => draw_stroke_rect(ctx, (*x, *y, *w, *h), *line_width, *color),
        C::FillCircle {
            cx,
            cy,
            radius,
            color,
        } => draw_fill_circle(ctx, *cx, *cy, *radius, *color),
        C::StrokeLine {
            x1,
            y1,
            x2,
            y2,
            line_width,
            line_cap,
            color,
        } => draw_stroke_line(ctx, (*x1, *y1, *x2, *y2), *line_width, *line_cap, *color),
        C::FillPath {
            segments,
            fill_rule,
            color,
        } => draw_fill_path(ctx, segments, *fill_rule, *color),
        C::StrokePath {
            segments,
            line_width,
            line_cap,
            line_join,
            color,
        } => draw_stroke_path(ctx, segments, *line_width, *line_cap, *line_join, *color),
        C::SetTransform(m) => apply_affine(ctx, *m, backing_scale),
        C::PushClip {
            segments,
            fill_rule,
        } => {
            ctx.save();
            *clip_depth += 1;
            replay_segments(ctx, segments);
            clip_with_rule(ctx, *fill_rule);
        }
        C::PopClip => {
            if *clip_depth > 0 {
                ctx.restore();
                *clip_depth -= 1;
            }
        }
        C::FillGradient {
            segments,
            fill_rule,
            gradient,
            alpha,
        } => fill_gradient(ctx, segments, *fill_rule, gradient, *alpha),
        C::DrawText {
            text,
            x,
            y,
            font_size,
            font_weight,
            color,
            align,
        } => draw_text(
            ctx,
            text,
            (*x, *y),
            (*font_size, *font_weight),
            *color,
            *align,
        ),
        C::DrawImage {
            source,
            src_rect,
            dst_rect,
            alpha,
        } => dispatch_draw_image(ctx, source, *src_rect, *dst_rect, *alpha),
        C::FillRectsBatch { rects } => batch::draw_rects_batch(ctx, rects),
        C::StrokeSegmentsBatch {
            segments,
            line_width,
            line_cap,
        } => batch::draw_segments_batch(ctx, segments, *line_width, *line_cap),
        C::StrokePolyline {
            points,
            line_width,
            line_cap,
            line_join,
            paint,
            dash,
            dash_offset,
        } => {
            let spec = batch::PolylineStrokeSpec {
                points,
                line_width: *line_width,
                line_cap: *line_cap,
                line_join: *line_join,
                paint,
                dash,
                dash_offset: *dash_offset,
            };
            batch::draw_polyline_batch(ctx, &spec);
        }
        C::DrawMarkersBatch { shape, markers } => batch::draw_markers_batch(ctx, *shape, markers),
    }
}

fn dispatch_draw_image(
    ctx: &web_sys::CanvasRenderingContext2d,
    source: &ImageSource,
    src_rect: Option<[f32; 4]>,
    dst_rect: krui_style::LayoutRect,
    alpha: f32,
) {
    match source {
        ImageSource::Decoded(img) => {
            draw_decoded_rgba(
                ctx,
                DecodedRgbaDraw {
                    rgba: &img.rgba8,
                    width: img.width,
                    height: img.height,
                    src_rect,
                    dst: dst_rect,
                    alpha,
                },
            );
        }
        // [Domain Why]: External GPU texture handles are unsupported on 2D DOM canvas slots.
        ImageSource::External { .. } => {}
    }
}
