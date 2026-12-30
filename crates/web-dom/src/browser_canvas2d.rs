//! Browser HTML5 `<canvas>` 2D renderer executing [`CanvasDraw`] + `ResizeObserver`.

mod batch;
mod draw_ops;
pub(crate) mod paint_style;

use crate::canvas_stream::{CanvasStreamBuf, StreamEncodeStatus};
use draw_ops::{
    DecodedRgbaDraw, apply_affine, clip_with_rule, draw_decoded_rgba, draw_fill_circle,
    draw_fill_path, draw_fill_rect, draw_stroke_line, draw_stroke_path, draw_stroke_rect,
    draw_text, fill_gradient, replay_segments,
};
use krui_ui_types::{CanvasCommand as C, ImageSource, Size};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};

const CANVAS_EXEC_JS: &str = r#"
const ops = new Uint32Array(mem.buffer, opPtr, opLen);
const f = new Float32Array(mem.buffer, fPtr, fLen);
const u8 = new Uint8Array(mem.buffer, uPtr, uLen);
const fin = Number.isFinite;
const dec = globalThis.__kruiUtf8 || (globalThis.__kruiUtf8 = new TextDecoder());
const cmap = globalThis.__kruiColors || (globalThis.__kruiColors = new Map());
const col = (p) => {
  const key = p >>> 0;
  let s = cmap.get(key);
  if (s === undefined) {
    const r = (key >>> 24) & 255, g = (key >>> 16) & 255, b = (key >>> 8) & 255, a = key & 255;
    s = a === 255 ? `rgb(${r},${g},${b})` : `rgba(${r},${g},${b},${(a / 255).toFixed(4)})`;
    if (cmap.size > 512) cmap.clear();
    cmap.set(key, s);
  }
  return s;
};
const caps = ['butt', 'round', 'square'];
const joins = ['miter', 'round', 'bevel'];
const aligns = ['left', 'center', 'right'];
let oi = 0, fi = 0, clipDepth = 0;
const replay = () => {
  const n = ops[oi++];
  ctx.beginPath();
  for (let k = 0; k < n; k++) {
    const t = ops[oi++];
    if (t === 0) ctx.moveTo(f[fi++], f[fi++]);
    else if (t === 1) ctx.lineTo(f[fi++], f[fi++]);
    else if (t === 2) ctx.quadraticCurveTo(f[fi++], f[fi++], f[fi++], f[fi++]);
    else if (t === 3) ctx.bezierCurveTo(f[fi++], f[fi++], f[fi++], f[fi++], f[fi++], f[fi++]);
    else if (t === 4) {
      const cx = f[fi++], cy = f[fi++], rx = f[fi++], ry = f[fi++], sr = f[fi++], sw = f[fi++], rot = f[fi++];
      ctx.ellipse(cx, cy, Math.max(0.01, Math.abs(rx)), Math.max(0.01, Math.abs(ry)), rot, sr, sr + sw, sw < 0);
    } else ctx.closePath();
  }
};
const readGrad = (alpha) => {
  const al = fin(alpha) ? Math.min(1, Math.max(0, alpha)) : 1;
  const kind = ops[oi++], sc = ops[oi++];
  let g = null;
  if (kind === 0) {
    const x0 = f[fi++], y0 = f[fi++], x1 = f[fi++], y1 = f[fi++];
    if (fin(x0) && fin(y0) && fin(x1) && fin(y1)) g = ctx.createLinearGradient(x0, y0, x1, y1);
  } else {
    const x0 = f[fi++], y0 = f[fi++], r0 = f[fi++], x1 = f[fi++], y1 = f[fi++], r1 = f[fi++];
    if (fin(x0) && fin(y0) && fin(r0) && fin(x1) && fin(y1) && fin(r1) && r0 >= 0 && r1 >= 0) {
      g = ctx.createRadialGradient(x0, y0, r0, x1, y1, r1);
    }
  }
  for (let k = 0; k < sc; k++) {
    const off = f[fi++], p = ops[oi++];
    if (g && fin(off) && off >= 0 && off <= 1) {
      const a = Math.round((p & 255) * al);
      const cp = ((p & 0xffffff00) | (a & 255)) >>> 0;
      g.addColorStop(off, col(cp));
    }
  }
  return g;
};
const markerPath = (shape, x, y, r) => {
  if (shape === 0 || shape === 7) { ctx.moveTo(x + r, y); ctx.arc(x, y, r, 0, Math.PI * 2); }
  else if (shape === 1) ctx.rect(x - r, y - r, r * 2, r * 2);
  else if (shape === 2) { ctx.moveTo(x, y - r); ctx.lineTo(x + r, y); ctx.lineTo(x, y + r); ctx.lineTo(x - r, y); ctx.closePath(); }
  else if (shape === 3) { ctx.moveTo(x, y - r); ctx.lineTo(x + r * 0.9, y + r * 0.8); ctx.lineTo(x - r * 0.9, y + r * 0.8); ctx.closePath(); }
  else if (shape === 4) { ctx.moveTo(x, y + r); ctx.lineTo(x + r * 0.9, y - r * 0.8); ctx.lineTo(x - r * 0.9, y - r * 0.8); ctx.closePath(); }
  else if (shape === 5) { const d = r * 0.8; ctx.moveTo(x - d, y - d); ctx.lineTo(x + d, y + d); ctx.moveTo(x - d, y + d); ctx.lineTo(x + d, y - d); }
  else { ctx.moveTo(x - r, y); ctx.lineTo(x + r, y); ctx.moveTo(x, y - r); ctx.lineTo(x, y + r); }
};
try {
while (oi < opLen) {
  const op = ops[oi++];
  if (op === 1) {
    const p = ops[oi++], x = f[fi++], y = f[fi++], w = f[fi++], h = f[fi++], r = f[fi++];
    if (!fin(x) || !fin(y) || !fin(w) || !fin(h) || !fin(r) || w <= 0 || h <= 0) continue;
    ctx.fillStyle = col(p);
    if (r <= 0.1) ctx.fillRect(x, y, w, h);
    else {
      const rr = Math.max(0, Math.min(r, w * 0.5, h * 0.5));
      ctx.beginPath();
      if (ctx.roundRect) ctx.roundRect(x, y, w, h, rr);
      else {
        ctx.moveTo(x + rr, y); ctx.lineTo(x + w - rr, y); ctx.quadraticCurveTo(x + w, y, x + w, y + rr);
        ctx.lineTo(x + w, y + h - rr); ctx.quadraticCurveTo(x + w, y + h, x + w - rr, y + h);
        ctx.lineTo(x + rr, y + h); ctx.quadraticCurveTo(x, y + h, x, y + h - rr);
        ctx.lineTo(x, y + rr); ctx.quadraticCurveTo(x, y, x + rr, y); ctx.closePath();
      }
      ctx.fill();
    }
  } else if (op === 2) {
    const p = ops[oi++], x = f[fi++], y = f[fi++], w = f[fi++], h = f[fi++], lw = f[fi++];
    if (fin(x) && fin(y) && fin(w) && fin(h) && fin(lw) && w > 0 && h > 0 && lw > 0) {
      ctx.strokeStyle = col(p); ctx.lineWidth = lw; ctx.strokeRect(x, y, w, h);
    }
  } else if (op === 3) {
    const p = ops[oi++], cx = f[fi++], cy = f[fi++], r = f[fi++];
    if (fin(cx) && fin(cy) && fin(r) && r > 0) {
      ctx.fillStyle = col(p); ctx.beginPath(); ctx.arc(cx, cy, r, 0, Math.PI * 2); ctx.fill();
    }
  } else if (op === 4) {
    const cap = ops[oi++], p = ops[oi++], x1 = f[fi++], y1 = f[fi++], x2 = f[fi++], y2 = f[fi++], lw = f[fi++];
    if (fin(x1) && fin(y1) && fin(x2) && fin(y2) && fin(lw) && lw > 0) {
      ctx.lineCap = caps[cap] || 'butt'; ctx.strokeStyle = col(p); ctx.lineWidth = lw;
      ctx.beginPath(); ctx.moveTo(x1, y1); ctx.lineTo(x2, y2); ctx.stroke();
    }
  } else if (op === 5) {
    const rule = ops[oi++] === 1 ? 'evenodd' : 'nonzero';
    ctx.fillStyle = col(ops[oi++]); replay(); ctx.fill(rule);
  } else if (op === 6) {
    const cap = ops[oi++], join = ops[oi++], p = ops[oi++], lw = f[fi++];
    replay();
    if (fin(lw) && lw > 0) {
      ctx.lineCap = caps[cap] || 'butt'; ctx.lineJoin = joins[join] || 'miter';
      ctx.strokeStyle = col(p); ctx.lineWidth = lw; ctx.stroke();
    }
  } else if (op === 7) {
    const a = f[fi++], b = f[fi++], c = f[fi++], d = f[fi++], tx = f[fi++], ty = f[fi++];
    ctx.setTransform(a * sx, b * sy, c * sx, d * sy, tx * sx, ty * sy);
  } else if (op === 8) {
    const rule = ops[oi++] === 1 ? 'evenodd' : 'nonzero';
    ctx.save(); clipDepth++; replay(); ctx.clip(rule);
  } else if (op === 9) {
    if (clipDepth > 0) { ctx.restore(); clipDepth--; }
  } else if (op === 10) {
    const rule = ops[oi++] === 1 ? 'evenodd' : 'nonzero';
    const alpha = f[fi++]; replay();
    const g = readGrad(alpha);
    if (g) { ctx.fillStyle = g; ctx.fill(rule); }
  } else if (op === 11) {
    const wt = ops[oi++], c = ops[oi++], al = ops[oi++], start = ops[oi++], len = ops[oi++];
    const x = f[fi++], y = f[fi++], sz = f[fi++];
    if (fin(x) && fin(y) && fin(sz) && sz > 0) {
      ctx.font = `${wt} ${sz.toFixed(1)}px Roboto, sans-serif`;
      ctx.textAlign = aligns[al] || 'left'; ctx.textBaseline = 'top';
      ctx.fillStyle = col(c); ctx.fillText(dec.decode(u8.subarray(start, start + len)), x, y);
    }
  } else if (op === 12) {
    const n = ops[oi++];
    let last = -1;
    for (let k = 0; k < n; k++) {
      const c = ops[oi++], x = f[fi++], y = f[fi++], w = f[fi++], h = f[fi++];
      if (!fin(x) || !fin(y) || !fin(w) || !fin(h) || w <= 0 || h <= 0) continue;
      if (c !== last) { ctx.fillStyle = col(c); last = c; }
      ctx.fillRect(x, y, w, h);
    }
  } else if (op === 13) {
    const cap = ops[oi++], join = ops[oi++], pc = ops[oi++], dc = ops[oi++];
    const lw = f[fi++], doff = f[fi++];
    const pk = ops[oi++];
    const paint = pk === 0 ? col(ops[oi++]) : readGrad(1);
    if (!fin(lw) || lw <= 0 || pc < 2 || !paint) { fi += pc * 2 + dc; continue; }
    ctx.strokeStyle = paint; ctx.lineWidth = lw;
    ctx.lineCap = caps[cap] || 'butt'; ctx.lineJoin = joins[join] || 'miter';
    ctx.beginPath();
    let pendX = 0, pendY = 0, hasPend = false, inRun = false, hasSeg = false;
    for (let k = 0; k < pc; k++) {
      const px = f[fi++], py = f[fi++];
      if (!fin(px) || !fin(py)) { hasPend = false; inRun = false; continue; }
      if (!inRun) {
        if (hasPend) { ctx.moveTo(pendX, pendY); ctx.lineTo(px, py); inRun = true; hasSeg = true; hasPend = false; }
        else { pendX = px; pendY = py; hasPend = true; }
      } else ctx.lineTo(px, py);
    }
    let appliedDash = false;
    if (dc > 0) {
      const arr = [];
      for (let k = 0; k < dc; k++) { const d = f[fi++]; if (fin(d) && d >= 0) arr.push(d); }
      if (arr.length > 0) { ctx.setLineDash(arr); ctx.lineDashOffset = fin(doff) ? doff : 0; appliedDash = true; }
    }
    if (hasSeg) ctx.stroke();
    if (appliedDash) { ctx.setLineDash([]); ctx.lineDashOffset = 0; }
  } else if (op === 14) {
    const cap = ops[oi++], n = ops[oi++], lw = f[fi++];
    if (!fin(lw) || lw <= 0) { oi += n; fi += n * 4; continue; }
    ctx.lineWidth = lw; ctx.lineCap = caps[cap] || 'butt';
    let last = -1, open = false;
    for (let k = 0; k < n; k++) {
      const c = ops[oi++], x1 = f[fi++], y1 = f[fi++], x2 = f[fi++], y2 = f[fi++];
      if (!fin(x1) || !fin(y1) || !fin(x2) || !fin(y2)) continue;
      if (c !== last) { if (open) ctx.stroke(); ctx.strokeStyle = col(c); ctx.beginPath(); last = c; open = true; }
      ctx.moveTo(x1, y1); ctx.lineTo(x2, y2);
    }
    if (open) ctx.stroke();
  } else if (op === 15) {
    const shape = ops[oi++], n = ops[oi++];
    const lineOnly = shape === 5 || shape === 6, isRing = shape === 7;
    let lastFill = -1, fillOpen = false;
    for (let k = 0; k < n; k++) {
      const fc = ops[oi++], sc = ops[oi++], x = f[fi++], y = f[fi++], r = f[fi++], sw = f[fi++];
      if (!fin(x) || !fin(y) || !fin(r) || r <= 0) continue;
      if (!lineOnly && !isRing && (fc & 255) > 0) {
        if (fc !== lastFill) { if (fillOpen) ctx.fill(); ctx.fillStyle = col(fc); ctx.beginPath(); lastFill = fc; fillOpen = true; }
        markerPath(shape, x, y, r);
      }
      const swEff = (lineOnly || isRing) ? Math.max(fin(sw) ? sw : 0, 1.4) : sw;
      const scEff = (sc & 255) > 0 ? sc : fc;
      if (fin(swEff) && swEff > 0 && (scEff & 255) > 0 && (lineOnly || isRing || (sc & 255) > 0)) {
        if (fillOpen) { ctx.fill(); fillOpen = false; lastFill = -1; }
        ctx.strokeStyle = col(scEff); ctx.lineWidth = swEff;
        ctx.beginPath(); markerPath(shape, x, y, r); ctx.stroke();
      }
    }
    if (fillOpen) ctx.fill();
  }
}
} finally {
  while (clipDepth > 0) { ctx.restore(); clipDepth--; }
}
"#;

thread_local! {
    static STREAM_BUF: RefCell<CanvasStreamBuf> = RefCell::new(CanvasStreamBuf::new());
    static CANVAS_EXEC_FN: RefCell<Option<js_sys::Function>> = const { RefCell::new(None) };
    static CANVAS_EXEC_FAILED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn try_get_canvas_exec_fn() -> Option<js_sys::Function> {
    if CANVAS_EXEC_FAILED.with(std::cell::Cell::get) {
        return None;
    }
    CANVAS_EXEC_FN.with(|slot| {
        if let Some(f) = slot.borrow().as_ref() {
            return Some(f.clone());
        }
        let global = js_sys::global();
        let existing = js_sys::Reflect::get(&global, &JsValue::from_str("__kruiCanvasExec"))
            .ok()
            .and_then(|v| v.dyn_into::<js_sys::Function>().ok());
        let f = match existing {
            Some(func) => func,
            None => {
                let ctor = js_sys::Reflect::get(&global, &JsValue::from_str("Function"))
                    .ok()
                    .and_then(|v| v.dyn_into::<js_sys::Function>().ok());
                let Some(ctor) = ctor else {
                    CANVAS_EXEC_FAILED.with(|c| c.set(true));
                    return None;
                };
                let ctor_args = js_sys::Array::of2(
                    &JsValue::from_str("ctx,mem,opPtr,opLen,fPtr,fLen,uPtr,uLen,sx,sy"),
                    &JsValue::from_str(CANVAS_EXEC_JS),
                );
                let Ok(compiled_val) = js_sys::Reflect::construct(&ctor, &ctor_args) else {
                    CANVAS_EXEC_FAILED.with(|c| c.set(true));
                    return None;
                };
                let Ok(compiled) = compiled_val.dyn_into::<js_sys::Function>() else {
                    CANVAS_EXEC_FAILED.with(|c| c.set(true));
                    return None;
                };
                drop(js_sys::Reflect::set(
                    &global,
                    &JsValue::from_str("__kruiCanvasExec"),
                    &compiled,
                ));
                compiled
            }
        };
        *slot.borrow_mut() = Some(f.clone());
        Some(f)
    })
}

enum StreamExecOutcome {
    Executed,
    NotEncoded,
    ExecFailed,
}

fn try_exec_stream(
    ctx2d: &web_sys::CanvasRenderingContext2d,
    commands: &[C],
    backing_scale: (f32, f32),
) -> StreamExecOutcome {
    STREAM_BUF.with(|cell| {
        let mut buf = cell.borrow_mut();
        if buf.encode_commands(commands) != StreamEncodeStatus::Encoded {
            return StreamExecOutcome::NotEncoded;
        }
        let Some(exec) = try_get_canvas_exec_fn() else {
            return StreamExecOutcome::NotEncoded;
        };
        let mem = wasm_bindgen::memory();
        let args = js_sys::Array::new_with_length(10);
        args.set(0, JsValue::from(ctx2d));
        args.set(1, mem);
        args.set(2, JsValue::from_f64(buf.ops().as_ptr() as usize as f64));
        args.set(3, JsValue::from_f64(buf.ops().len() as f64));
        args.set(4, JsValue::from_f64(buf.f32s().as_ptr() as usize as f64));
        args.set(5, JsValue::from_f64(buf.f32s().len() as f64));
        args.set(6, JsValue::from_f64(buf.utf8().as_ptr() as usize as f64));
        args.set(7, JsValue::from_f64(buf.utf8().len() as f64));
        args.set(8, JsValue::from_f64(f64::from(backing_scale.0)));
        args.set(9, JsValue::from_f64(f64::from(backing_scale.1)));
        if exec.apply(&JsValue::UNDEFINED, &args).is_ok() {
            StreamExecOutcome::Executed
        } else {
            StreamExecOutcome::ExecFailed
        }
    })
}

pub(crate) struct CanvasBinding {
    observer: web_sys::ResizeObserver,
    _observer_cb: Closure<dyn FnMut(js_sys::Array)>,
    cached_size: Rc<Cell<Size>>,
    cached_dpr: Rc<Cell<f32>>,
    ctx2d: Option<web_sys::CanvasRenderingContext2d>,
}

impl Drop for CanvasBinding {
    fn drop(&mut self) {
        self.observer.disconnect();
    }
}

#[inline]
fn sanitize_positive_f32(v: f32) -> f32 {
    if v.is_finite() { v.max(1.0) } else { 1.0 }
}

#[inline]
fn sanitize_canvas_px(logical: f32, dpr: f32) -> u32 {
    let prod = (logical * dpr).round();
    if prod.is_finite() {
        prod.clamp(1.0, f32::from(u16::MAX)) as u32
    } else {
        1
    }
}

fn measure_window_dpr() -> f32 {
    sanitize_positive_f32(
        web_sys::window()
            .map(|w| w.device_pixel_ratio() as f32)
            .unwrap_or(1.0),
    )
}

impl CanvasBinding {
    pub(crate) fn new(canvas: web_sys::HtmlCanvasElement, on_resize: Rc<dyn Fn()>) -> Option<Self> {
        let cached_size = Rc::new(Cell::new(Size::new(0.0, 0.0)));
        let cached_dpr = Rc::new(Cell::new(measure_window_dpr()));
        let ctx2d = canvas
            .get_context("2d")
            .ok()
            .flatten()
            .and_then(|o| o.dyn_into::<web_sys::CanvasRenderingContext2d>().ok());

        let (obs_size, obs_dpr) = (Rc::clone(&cached_size), Rc::clone(&cached_dpr));
        let observer_cb = Closure::wrap(Box::new(move |entries: js_sys::Array| {
            // [Perf Why]: Read `ResizeObserverEntry.contentRect` to avoid forced reflow (`W5`).
            if let Ok(entry) = entries.get(0).dyn_into::<web_sys::ResizeObserverEntry>() {
                let rect = entry.content_rect();
                obs_size.set(Size::new(
                    sanitize_positive_f32(rect.width() as f32),
                    sanitize_positive_f32(rect.height() as f32),
                ));
            }
            obs_dpr.set(measure_window_dpr());
            on_resize();
        }) as Box<dyn FnMut(js_sys::Array)>);
        let observer = web_sys::ResizeObserver::new(observer_cb.as_ref().unchecked_ref()).ok()?;
        observer.observe(canvas.as_ref());

        Some(Self {
            observer,
            _observer_cb: observer_cb,
            cached_size,
            cached_dpr,
            ctx2d,
        })
    }

    pub(crate) fn cached_dpr(&self) -> f32 {
        sanitize_positive_f32(self.cached_dpr.get())
    }

    pub(crate) fn ctx2d(&self) -> Option<web_sys::CanvasRenderingContext2d> {
        self.ctx2d.clone()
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
        sanitize_positive_f32(rect.width() as f32),
        sanitize_positive_f32(rect.height() as f32),
    )
}

pub(crate) fn render_canvas_commands(
    canvas: &web_sys::HtmlCanvasElement,
    cached_dpr: Option<f32>,
    cached_ctx2d: Option<web_sys::CanvasRenderingContext2d>,
    size: Size,
    commands: &[C],
) {
    let dpr = cached_dpr
        .map(sanitize_positive_f32)
        .unwrap_or_else(measure_window_dpr);
    let logical_w = sanitize_positive_f32(size.width);
    let logical_h = sanitize_positive_f32(size.height);
    let px_w = sanitize_canvas_px(logical_w, dpr);
    let px_h = sanitize_canvas_px(logical_h, dpr);
    if canvas.width() != px_w {
        canvas.set_width(px_w);
    }
    if canvas.height() != px_h {
        canvas.set_height(px_h);
    }
    let Some(ctx2d) = cached_ctx2d.or_else(|| {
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
    match try_exec_stream(&ctx2d, commands, backing_scale) {
        StreamExecOutcome::Executed => {}
        StreamExecOutcome::NotEncoded => replay_canvas_commands(&ctx2d, commands, backing_scale),
        StreamExecOutcome::ExecFailed => {
            ctx2d.restore();
            drop(ctx2d.set_transform(1.0, 0.0, 0.0, 1.0, 0.0, 0.0));
            ctx2d.clear_rect(0.0, 0.0, f64::from(px_w), f64::from(px_h));
            ctx2d.save();
            drop(ctx2d.scale(scale_x, scale_y));
            replay_canvas_commands(&ctx2d, commands, backing_scale);
        }
    }
    ctx2d.restore();
}

fn replay_canvas_commands(
    ctx2d: &web_sys::CanvasRenderingContext2d,
    commands: &[C],
    backing_scale: (f32, f32),
) {
    let mut clip_depth = 0_usize;
    for cmd in commands {
        execute_command(ctx2d, cmd, backing_scale, &mut clip_depth);
    }
    while clip_depth > 0 {
        ctx2d.restore();
        clip_depth -= 1;
    }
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
