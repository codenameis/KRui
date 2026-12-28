//! Checkbox/radio/slider/range math helpers, activation callbacks, and control decoration indicators.

use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::focus_transition::FocusTransitionCallbacks;
use krui_scene::{DrawPrimitive, PaintScene};
use krui_signals::batch;
use krui_style::LayoutRect;
use krui_style::{Affine2, Color, PaintStyle, UA_SLIDER_TRACK_COLOR};
use krui_ui_types::CanvasContext2D;
use std::rc::Rc;
use std::sync::Arc;

pub(crate) const CHECKABLE_DEFAULT_SIZE_PX: f32 = 20.0;
pub(crate) const SLIDER_DEFAULT_MIN_WIDTH_PX: f32 = 120.0;
pub(crate) const SLIDER_DEFAULT_HEIGHT_PX: f32 = 24.0;
const SLIDER_TRACK_HEIGHT_PX: f32 = 6.0;
const SLIDER_THUMB_SIZE_PX: f32 = 14.0;
pub(super) const RANGE_DEFAULT_MAX: f32 = 100.0;
const RANGE_MIN_STEP: f32 = 0.000_001;
pub(super) const RANGE_DEFAULT_STEP: f32 = 1.0;

pub(crate) type CheckedCallback = (Rc<dyn Fn(bool)>, bool);
pub(crate) type StringValCallback = (Rc<dyn Fn(String)>, String);

#[derive(Default)]
pub(crate) struct ControlActivationCallbacks {
    pub(crate) focus_cbs: FocusTransitionCallbacks,
    pub(crate) checked_cbs: Vec<CheckedCallback>,
    pub(crate) input_cb: Option<StringValCallback>,
    pub(crate) change_cb: Option<StringValCallback>,
}

impl ControlActivationCallbacks {
    pub(crate) fn invoke(self) {
        self.focus_cbs.invoke();
        for (cb, val) in self.checked_cbs {
            batch(|| cb(val));
        }
        if let Some((cb, val)) = self.input_cb {
            batch(|| cb(val));
        }
        if let Some((cb, val)) = self.change_cb {
            batch(|| cb(val));
        }
    }
}

/// Normalizes `(min, max, step)` into finite, ordered bounds with a positive step.
pub(crate) fn sanitize_range_bounds((min, max, step): (f32, f32, f32)) -> (f32, f32, f32) {
    let lo = if min.is_finite() { min } else { 0.0 };
    let hi = if max.is_finite() {
        max.max(lo)
    } else {
        lo.max(RANGE_DEFAULT_MAX)
    };
    let st = if step.is_finite() && step > 0.0 {
        step.max(RANGE_MIN_STEP)
    } else {
        RANGE_DEFAULT_STEP
    };
    (lo, hi, st)
}

/// Quantizes `raw` to `(min, max, step)` and clamps to `[min, max]`.
pub(crate) fn quantize_range_value(raw: f32, bounds: (f32, f32, f32)) -> f32 {
    let (lo, hi, st) = sanitize_range_bounds(bounds);
    let (lo64, hi64, st64) = (f64::from(lo), f64::from(hi), f64::from(st));
    let safe_raw = if raw.is_finite() {
        f64::from(raw)
    } else {
        lo64
    };
    let clamped = safe_raw.clamp(lo64, hi64);
    let steps = ((clamped - lo64) / st64).round();
    (lo64 + steps * st64).clamp(lo64, hi64) as f32
}

/// Parses `text` as a range value, falling back to `min` if empty or invalid, and quantizes to `(min, max, step)`.
pub(crate) fn parse_and_clamp_range_value(text: &str, bounds: (f32, f32, f32)) -> f32 {
    let clean = sanitize_range_bounds(bounds);
    let raw = text
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .unwrap_or(clean.0);
    quantize_range_value(raw, clean)
}

/// Formats a quantized range `f32` value cleanly without trailing float noise.
pub(crate) fn format_range_value(val: f32) -> String {
    let rounded = (f64::from(val) * 1_000_000.0).round() / 1_000_000.0;
    if rounded.abs() < 1e15 && (rounded - rounded.round()).abs() < 1e-7 {
        format!("{}", rounded.round() as i64)
    } else {
        format!("{rounded}")
    }
}

#[derive(Clone, Copy)]
pub(crate) struct IndicatorLayer {
    pub(crate) clip: ClipState,
    pub(crate) transform: Affine2,
    pub(crate) opacity: f32,
}

pub(super) fn push_indicator_rect(
    scene: &mut PaintScene,
    rect: LayoutRect,
    layer: IndicatorLayer,
    color: Color,
    border_radius: f32,
) {
    let IndicatorLayer {
        clip,
        transform,
        opacity,
    } = layer;
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect,
        clip: clip.rect,
        clip_radius: clip.max_radius(),
        clip_radii: clip.radii,
        transform,
        opacity,
        background_color: color,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius,
        corner_radii: [border_radius; 4],
        box_shadow: None,
        backdrop_blur_px: 0.0,
    });
}

pub(super) fn emit_combo_chevron(
    world_rect: LayoutRect,
    clip: ClipState,
    tf: Affine2,
    op: f32,
    color: Color,
    scene: &mut PaintScene,
) {
    let (w, h) = (world_rect.width, world_rect.height);
    let cx = (w - 11.0).max(w * 0.5);
    let cy = h * 0.5;
    let mut ctx = CanvasContext2D::with_size(w, h);
    ctx.set_line_cap(krui_ui_types::CanvasLineCap::Round);
    ctx.set_line_join(krui_ui_types::CanvasLineJoin::Round);
    ctx.begin_path();
    ctx.move_to(cx - 3.5, cy - 1.5);
    ctx.line_to(cx, cy + 2.5);
    ctx.line_to(cx + 3.5, cy - 1.5);
    ctx.stroke_path(1.5, color);
    scene.primitives.push(DrawPrimitive::CanvasBatch {
        viewport: world_rect,
        clip: clip.rect,
        clip_radius: clip.max_radius(),
        clip_radii: clip.radii,
        transform: tf,
        opacity: op * 0.78,
        commands: Arc::from(ctx.into_commands()),
    });
}

pub(super) struct SliderEmitSpec<'a> {
    pub(super) text: &'a str,
    pub(super) bounds: (f32, f32, f32),
    pub(super) world_rect: LayoutRect,
    pub(super) layer: IndicatorLayer,
    pub(super) paint: &'a PaintStyle,
}

pub(crate) fn slider_track_bounds_x(rect: LayoutRect) -> (f32, f32) {
    let pad = (SLIDER_THUMB_SIZE_PX * 0.5).min(rect.width * 0.2);
    (rect.x + pad, (rect.width - pad * 2.0).max(2.0))
}

pub(super) fn emit_slider_primitives(spec: SliderEmitSpec<'_>, scene: &mut PaintScene) {
    let SliderEmitSpec {
        text,
        bounds,
        world_rect,
        layer,
        paint,
    } = spec;
    let clean = sanitize_range_bounds(bounds);
    let val = parse_and_clamp_range_value(text, clean);
    let span = (f64::from(clean.1) - f64::from(clean.0)).max(f64::from(RANGE_MIN_STEP));
    let ratio = ((f64::from(val) - f64::from(clean.0)) / span).clamp(0.0, 1.0) as f32;
    let (track_x, track_w) = slider_track_bounds_x(world_rect);
    let tr = SLIDER_TRACK_HEIGHT_PX * 0.5;
    let track_color = if paint.background_color.a > 0 {
        paint.background_color
    } else {
        UA_SLIDER_TRACK_COLOR
    };
    let accent = paint.resolve_accent_color();
    let track_rect = LayoutRect {
        x: track_x,
        y: world_rect.y + (world_rect.height - SLIDER_TRACK_HEIGHT_PX) * 0.5,
        width: track_w,
        height: SLIDER_TRACK_HEIGHT_PX,
    };
    push_indicator_rect(scene, track_rect, layer, track_color, tr);
    let fill_w = (track_w * ratio).max(0.0);
    if fill_w > 0.5 {
        let fill_rect = LayoutRect {
            width: fill_w,
            ..track_rect
        };
        push_indicator_rect(scene, fill_rect, layer, accent, tr);
    }
    let thumb_rect = LayoutRect {
        x: track_x + fill_w - SLIDER_THUMB_SIZE_PX * 0.5,
        y: world_rect.y + (world_rect.height - SLIDER_THUMB_SIZE_PX) * 0.5,
        width: SLIDER_THUMB_SIZE_PX,
        height: SLIDER_THUMB_SIZE_PX,
    };
    push_indicator_rect(scene, thumb_rect, layer, accent, SLIDER_THUMB_SIZE_PX * 0.5);
}
