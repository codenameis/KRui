//! Stateful `<canvas>` command execution (`SetTransform`, `PushClip`, `PopClip`,
//! `FillGradient`) for `TinySkiaRenderer` and offscreen clipped-canvas rasterization.

use super::tiny_skia_batch::{
    render_markers_batch_skia as markers_b, render_polyline_skia as poly_b,
    render_rects_batch as rects_b, render_segments_batch as segs_b,
};
use super::tiny_skia_clip_cache::ClipMaskCache;
use super::tiny_skia_prim::{
    SkiaPaintCtx, build_skia_gradient_shader, build_skia_path, build_skia_round_rect,
    fill_skia_path, fill_skia_path_with_rule, stroke_skia_path_styled, to_skia_transform,
};
use krui_style::{Affine2, Color, LayoutRect};
use krui_ui_types::{
    CanvasCommand, CanvasFillRule, CanvasGradient, CanvasLineCap, CanvasLineJoin, PathSegment,
};

const MAX_CANVAS_CLIP_DEPTH: usize = 32;

#[derive(Clone, Copy)]
pub(super) struct SkiaCanvasTransform {
    pub(super) transform: Affine2,
    pub(super) scale: f32,
    pub(super) scale_tx: Affine2,
    pub(super) tile_origin: (i32, i32),
    pub(super) opacity: f32,
}

/// Renders a `CanvasBatch` command stream onto `pixmap`, tracking local transforms and nested `PushClip`/`PopClip`.
pub(super) fn render_canvas_batch_skia(
    pixmap: &mut tiny_skia::Pixmap,
    mask_cache: &mut ClipMaskCache,
    viewport: LayoutRect,
    (clip, clip_radius, clip_radii): (Option<LayoutRect>, f32, [f32; 4]),
    tx: SkiaCanvasTransform,
    commands: &[CanvasCommand],
) -> (usize, usize) {
    let SkiaCanvasTransform {
        transform,
        scale,
        scale_tx,
        tile_origin,
        opacity,
    } = tx;
    if !opacity.is_finite() || opacity <= 0.0 {
        return (0, 0);
    }
    let base_tx = scale_tx * (transform * Affine2::translation(viewport.x, viewport.y));
    let base_mask = mask_cache.get_or_build_4_offset(
        (pixmap.width(), pixmap.height()),
        tile_origin,
        clip,
        (clip_radius, clip_radii),
        scale,
    );
    render_canvas_with_base_mask(pixmap, base_tx, opacity, base_mask, commands);
    (commands.len() * 8, commands.len() * 12)
}

/// Rasterizes a local `<canvas>` vector/clip batch to a straight-RGBA8 `DecodedImage` for Wgpu `PushClip` parity.
#[cfg(feature = "gpu")]
pub(crate) fn rasterize_canvas_batch_to_decoded(
    viewport: LayoutRect,
    surface_scale: f32,
    commands: &[CanvasCommand],
) -> Option<krui_ui_types::DecodedImage> {
    if !viewport.width.is_finite()
        || !viewport.height.is_finite()
        || viewport.width <= 0.0
        || viewport.height <= 0.0
    {
        return None;
    }
    let scale = crate::radii::sanitize_scale(surface_scale);
    let pw = ((viewport.width * scale).ceil() as u32).clamp(1, 4096);
    let ph = ((viewport.height * scale).ceil() as u32).clamp(1, 4096);
    let mut pixmap = tiny_skia::Pixmap::new(pw, ph)?;
    let sx = pw as f32 / viewport.width.max(1e-3);
    let sy = ph as f32 / viewport.height.max(1e-3);
    let base_tx = Affine2::scale(sx, sy);
    render_canvas_with_base_mask(&mut pixmap, base_tx, 1.0, None, commands);
    let straight = unpremultiply_rgba8(pixmap.data());
    krui_ui_types::DecodedImage::from_rgba8(pw, ph, straight).ok()
}

enum PushedClipMask {
    Active(tiny_skia::Mask),
    Empty,
}

struct SkiaCanvasState<'a> {
    base_tx: Affine2,
    local_tx: Affine2,
    opacity: f32,
    base_mask: Option<&'a tiny_skia::Mask>,
    // [Perf Why]: Borrow `base_mask` directly so icons without `PushClip` avoid a 1MB Mask clone.
    pushed_clips: Vec<PushedClipMask>,
}

impl SkiaCanvasState<'_> {
    fn skia_tx(&self) -> tiny_skia::Transform {
        to_skia_transform(self.base_tx * self.local_tx)
    }

    fn draw(&self, f: impl FnOnce(SkiaPaintCtx<'_>)) {
        self.with_ctx(1.0, f);
    }

    fn with_ctx(&self, alpha: f32, f: impl FnOnce(SkiaPaintCtx<'_>)) {
        let mask = match self.pushed_clips.last() {
            Some(PushedClipMask::Active(m)) => Some(m),
            Some(PushedClipMask::Empty) => return,
            None => self.base_mask,
        };
        f(SkiaPaintCtx {
            opacity: self.opacity * alpha,
            tx: self.skia_tx(),
            mask,
        });
    }

    fn push_clip(
        &mut self,
        dims: (u32, u32),
        segments: &[krui_ui_types::PathSegment],
        fill_rule: CanvasFillRule,
    ) {
        if self.pushed_clips.len() >= MAX_CANVAS_CLIP_DEPTH {
            self.pushed_clips.push(PushedClipMask::Empty);
            return;
        }
        let prev = match self.pushed_clips.last() {
            Some(PushedClipMask::Empty) => {
                self.pushed_clips.push(PushedClipMask::Empty);
                return;
            }
            Some(PushedClipMask::Active(m)) => Some(m),
            None => self.base_mask,
        };
        let next = intersect_skia_path_mask(dims, prev, segments, fill_rule, self.skia_tx())
            .map_or(PushedClipMask::Empty, PushedClipMask::Active);
        self.pushed_clips.push(next);
    }

    fn pop_clip(&mut self) {
        self.pushed_clips.pop();
    }
}

fn dispatch_skia_cmd(s: &mut SkiaCanvasState<'_>, pm: &mut tiny_skia::Pixmap, cmd: &CanvasCommand) {
    use CanvasCommand as C;
    match *cmd {
        C::SetTransform(m) => s.local_tx = m,
        C::PushClip {
            ref segments,
            fill_rule,
        } => s.push_clip((pm.width(), pm.height()), segments, fill_rule),
        C::PopClip => s.pop_clip(),
        C::FillRect {
            x,
            y,
            w,
            h,
            radius: r,
            color,
        } => s.draw(|c| draw_fill_rect(pm, (x, y, w, h, r), color, c)),
        C::StrokeRect {
            x,
            y,
            w,
            h,
            line_width: lw,
            color,
        } => s.draw(|c| draw_stroke_rect(pm, (x, y, w, h), lw, color, c)),
        C::FillCircle {
            cx,
            cy,
            radius: r,
            color,
        } => s.draw(|c| draw_fill_circle(pm, (cx, cy, r), color, c)),
        C::StrokeLine {
            x1,
            y1,
            x2,
            y2,
            line_width: lw,
            line_cap: cap,
            color,
        } => s.draw(|c| draw_stroke_line(pm, (x1, y1, x2, y2), (lw, cap), color, c)),
        C::FillPath {
            segments: ref sg,
            fill_rule: fr,
            color,
        } => s.draw(|c| draw_fill_path(pm, sg, fr, color, c)),
        C::StrokePath {
            segments: ref sg,
            line_width: lw,
            line_cap: cap,
            line_join: jn,
            color,
        } => s.draw(|c| draw_stroke_path(pm, sg, (lw, cap, jn), color, c)),
        C::FillGradient {
            segments: ref sg,
            fill_rule: fr,
            gradient: ref g,
            alpha,
        } => s.with_ctx(alpha, |c| fill_grad_skia(pm, (sg, fr), g, c)),
        C::FillRectsBatch { ref rects } => s.draw(|c| rects_b(pm, rects, c)),
        C::StrokeSegmentsBatch {
            segments: ref sg,
            line_width: lw,
            line_cap: cap,
        } => s.draw(|c| segs_b(pm, sg, (lw, cap), c)),
        C::StrokePolyline {
            points: ref pts,
            line_width: lw,
            line_cap: cap,
            line_join: jn,
            ref paint,
            ref dash,
            dash_offset: off,
        } => s.draw(|c| poly_b(pm, pts, (lw, cap, jn), paint, (dash, off), c)),
        C::DrawMarkersBatch {
            shape,
            markers: ref m,
        } => s.draw(|c| markers_b(pm, shape, m, c)),
        C::DrawText { .. } | C::DrawImage { .. } => {}
    }
}

fn render_canvas_with_base_mask(
    pixmap: &mut tiny_skia::Pixmap,
    base_tx: Affine2,
    opacity: f32,
    base_mask: Option<&tiny_skia::Mask>,
    commands: &[CanvasCommand],
) {
    let mut state = SkiaCanvasState {
        base_tx,
        local_tx: Affine2::IDENTITY,
        opacity,
        base_mask,
        pushed_clips: Vec::new(),
    };
    for cmd in commands {
        dispatch_skia_cmd(&mut state, pixmap, cmd);
    }
}

fn intersect_skia_path_mask(
    (w, h): (u32, u32),
    prev_mask: Option<&tiny_skia::Mask>,
    segments: &[krui_ui_types::PathSegment],
    fill_rule: CanvasFillRule,
    skia_tx: tiny_skia::Transform,
) -> Option<tiny_skia::Mask> {
    let path = build_skia_path(segments)?;
    let next = match prev_mask {
        Some(m) => {
            let mut cloned = m.clone();
            cloned.intersect_path(&path, to_skia_rule(fill_rule), true, skia_tx);
            cloned
        }
        None => {
            let mut m = tiny_skia::Mask::new(w, h)?;
            m.clear();
            m.fill_path(&path, to_skia_rule(fill_rule), true, skia_tx);
            m
        }
    };
    Some(next)
}

fn draw_fill_rect(
    pm: &mut tiny_skia::Pixmap,
    (x, y, w, h, radius): (f32, f32, f32, f32, f32),
    color: Color,
    c: SkiaPaintCtx<'_>,
) {
    if w > 0.0
        && h > 0.0
        && let Some(p) = build_skia_round_rect(x, y, w, h, radius)
    {
        fill_skia_path(pm, &p, color, c.opacity, c.tx, c.mask);
    }
}

fn draw_stroke_rect(
    pm: &mut tiny_skia::Pixmap,
    (x, y, w, h): (f32, f32, f32, f32),
    line_width: f32,
    color: Color,
    c: SkiaPaintCtx<'_>,
) {
    if w > 0.0
        && h > 0.0
        && line_width > 0.0
        && let Some(r) = tiny_skia::Rect::from_xywh(x, y, w, h)
    {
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

fn draw_fill_circle(
    pm: &mut tiny_skia::Pixmap,
    (cx, cy, radius): (f32, f32, f32),
    color: Color,
    c: SkiaPaintCtx<'_>,
) {
    if radius > 0.0
        && let Some(p) = tiny_skia::PathBuilder::from_circle(cx, cy, radius)
    {
        fill_skia_path(pm, &p, color, c.opacity, c.tx, c.mask);
    }
}

fn draw_stroke_line(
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

fn draw_fill_path(
    pm: &mut tiny_skia::Pixmap,
    segments: &[PathSegment],
    fill_rule: CanvasFillRule,
    color: Color,
    c: SkiaPaintCtx<'_>,
) {
    if let Some(p) = build_skia_path(segments) {
        fill_skia_path_with_rule(pm, &p, color, to_skia_rule(fill_rule), c);
    }
}

fn draw_stroke_path(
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

fn fill_grad_skia(
    pixmap: &mut tiny_skia::Pixmap,
    (segments, fill_rule): (&[krui_ui_types::PathSegment], CanvasFillRule),
    gradient: &CanvasGradient,
    c: SkiaPaintCtx<'_>,
) {
    if c.opacity <= 0.0 || gradient.stops().is_empty() {
        return;
    }
    let Some(path) = build_skia_path(segments) else {
        return;
    };
    let Some(shader) = build_skia_gradient_shader(gradient, c.opacity) else {
        return;
    };
    let paint = tiny_skia::Paint {
        shader,
        anti_alias: true,
        ..Default::default()
    };
    pixmap.fill_path(&path, &paint, to_skia_rule(fill_rule), c.tx, c.mask);
}

fn to_skia_rule(rule: CanvasFillRule) -> tiny_skia::FillRule {
    match rule {
        CanvasFillRule::NonZero => tiny_skia::FillRule::Winding,
        CanvasFillRule::EvenOdd => tiny_skia::FillRule::EvenOdd,
    }
}

#[cfg(feature = "gpu")]
fn unpremultiply_rgba8(pm: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pm.len());
    for px in pm.as_chunks::<4>().0 {
        let a = px[3];
        if a == 0 || a == 255 {
            out.extend_from_slice(px);
        } else {
            let af = 255.0 / a as f32;
            out.push((px[0] as f32 * af).round().clamp(0.0, 255.0) as u8);
            out.push((px[1] as f32 * af).round().clamp(0.0, 255.0) as u8);
            out.push((px[2] as f32 * af).round().clamp(0.0, 255.0) as u8);
            out.push(a);
        }
    }
    out
}

#[cfg(all(test, feature = "gpu"))]
mod tests {
    use super::*;

    #[test]
    fn empty_pushed_clip_never_unclips_and_pop_restores_drawing() {
        let mut pixmap = tiny_skia::Pixmap::new(16, 16).expect("pixmap");
        pixmap.fill(tiny_skia::Color::WHITE);
        let cmds = [
            CanvasCommand::PushClip {
                segments: Vec::new(),
                fill_rule: CanvasFillRule::NonZero,
            },
            CanvasCommand::FillRect {
                x: 0.0,
                y: 0.0,
                w: 16.0,
                h: 8.0,
                radius: 0.0,
                color: krui_style::Color::rgb(255, 0, 0),
            },
            CanvasCommand::PopClip,
            CanvasCommand::FillRect {
                x: 0.0,
                y: 8.0,
                w: 16.0,
                h: 8.0,
                radius: 0.0,
                color: krui_style::Color::rgb(0, 0, 255),
            },
        ];
        render_canvas_with_base_mask(&mut pixmap, Affine2::IDENTITY, 1.0, None, &cmds);
        let top = (2 * 16 + 2) * 4;
        let bot = (10 * 16 + 2) * 4;
        let data = pixmap.data();
        assert_eq!(&data[top..top + 4], &[255, 255, 255, 255]);
        assert_eq!(&data[bot..bot + 4], &[0, 0, 255, 255]);
    }

    #[test]
    fn rasterize_canvas_batch_rejects_non_positive_and_non_finite_viewport() {
        for (w, h) in [
            (0.0, 20.0),
            (20.0, -1.0),
            (f32::NAN, 20.0),
            (20.0, f32::INFINITY),
        ] {
            assert!(
                rasterize_canvas_batch_to_decoded(
                    LayoutRect {
                        x: 0.0,
                        y: 0.0,
                        width: w,
                        height: h,
                    },
                    1.0,
                    &[],
                )
                .is_none()
            );
        }
    }
}
