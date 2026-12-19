//! Stateful `<canvas>` command execution (`SetTransform`, `PushClip`, `PopClip`,
//! `FillGradient`) for `TinySkiaRenderer` and offscreen clipped-canvas rasterization.

use super::tiny_skia_clip_cache::ClipMaskCache;
use super::tiny_skia_prim::{build_skia_gradient_shader, build_skia_path, to_skia_transform};
use super::tiny_skia_shapes::render_canvas_cmd_skia;
use krui_core::{CanvasCommand, CanvasFillRule, CanvasGradient};
use krui_layout::LayoutRect;
use krui_style::Affine2;

#[derive(Clone, Copy)]
pub(super) struct SkiaCanvasTransform {
    pub(super) transform: Affine2,
    pub(super) scale: f32,
    pub(super) scale_tx: Affine2,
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
        opacity,
    } = tx;
    if opacity <= 0.0 {
        return (0, 0);
    }
    let base_tx = scale_tx * (transform * Affine2::translation(viewport.x, viewport.y));
    let base_mask = mask_cache.get_or_build_4(
        (pixmap.width(), pixmap.height()),
        clip,
        clip_radius,
        clip_radii,
        scale,
    );
    render_canvas_with_base_mask(pixmap, base_tx, opacity, base_mask, commands);
    (commands.len() * 8, commands.len() * 12)
}

/// Rasterizes a local `<canvas>` vector/clip batch to a straight-RGBA8 `DecodedImage` for Wgpu `PushClip` parity.
#[cfg_attr(
    not(feature = "gpu"),
    expect(
        dead_code,
        reason = "Used only when the `gpu` feature enables Wgpu compositing"
    )
)]
pub(crate) fn rasterize_canvas_batch_to_decoded(
    viewport: LayoutRect,
    surface_scale: f32,
    commands: &[CanvasCommand],
) -> Option<krui_core::DecodedImage> {
    let scale = surface_scale.clamp(1.0, 4.0);
    let pw = ((viewport.width * scale).ceil() as u32).clamp(1, 4096);
    let ph = ((viewport.height * scale).ceil() as u32).clamp(1, 4096);
    let mut pixmap = tiny_skia::Pixmap::new(pw, ph)?;
    let base_tx = Affine2::scale(scale, scale);
    render_canvas_with_base_mask(&mut pixmap, base_tx, 1.0, None, commands);
    let straight = unpremultiply_rgba8(pixmap.data());
    krui_core::DecodedImage::from_rgba8(pw, ph, straight).ok()
}

fn render_canvas_with_base_mask(
    pixmap: &mut tiny_skia::Pixmap,
    base_tx: Affine2,
    opacity: f32,
    base_mask: Option<&tiny_skia::Mask>,
    commands: &[CanvasCommand],
) {
    let mut local_tx = Affine2::IDENTITY;
    // [Perf Why]: Borrow `base_mask` directly so icons without `PushClip` avoid a 1MB Mask clone.
    let mut pushed_clips: Vec<Option<tiny_skia::Mask>> = Vec::new();
    for cmd in commands {
        let eff_skia_tx = to_skia_transform(base_tx * local_tx);
        let active_mask = match pushed_clips.last() {
            Some(top) => top.as_ref(),
            None => base_mask,
        };
        match cmd {
            CanvasCommand::SetTransform(m) => local_tx = *m,
            CanvasCommand::PushClip {
                segments,
                fill_rule,
            } => {
                let next_mask = intersect_skia_path_mask(
                    (pixmap.width(), pixmap.height()),
                    active_mask,
                    segments,
                    *fill_rule,
                    eff_skia_tx,
                );
                pushed_clips.push(next_mask);
            }
            CanvasCommand::PopClip => {
                pushed_clips.pop();
            }
            CanvasCommand::FillGradient {
                segments,
                fill_rule,
                gradient,
                alpha,
            } => {
                fill_canvas_gradient_skia(
                    pixmap,
                    (segments, *fill_rule),
                    gradient,
                    opacity * *alpha,
                    eff_skia_tx,
                    active_mask,
                );
            }
            CanvasCommand::DrawText { .. } | CanvasCommand::DrawImage { .. } => {}
            _ => render_canvas_cmd_skia(pixmap, cmd, eff_skia_tx, opacity, active_mask),
        }
    }
}

fn intersect_skia_path_mask(
    (w, h): (u32, u32),
    prev_mask: Option<&tiny_skia::Mask>,
    segments: &[krui_core::PathSegment],
    fill_rule: CanvasFillRule,
    skia_tx: tiny_skia::Transform,
) -> Option<tiny_skia::Mask> {
    let mut next = match prev_mask {
        Some(m) => m.clone(),
        None => {
            let mut m = tiny_skia::Mask::new(w, h)?;
            m.clear();
            if let Some(path) = build_skia_path(segments) {
                m.fill_path(&path, to_skia_rule(fill_rule), true, skia_tx);
            }
            return Some(m);
        }
    };
    match build_skia_path(segments) {
        Some(path) => next.intersect_path(&path, to_skia_rule(fill_rule), true, skia_tx),
        None => next.clear(),
    }
    Some(next)
}

fn fill_canvas_gradient_skia(
    pixmap: &mut tiny_skia::Pixmap,
    (segments, fill_rule): (&[krui_core::PathSegment], CanvasFillRule),
    gradient: &CanvasGradient,
    opacity: f32,
    skia_tx: tiny_skia::Transform,
    mask: Option<&tiny_skia::Mask>,
) {
    if opacity <= 0.0 || gradient.stops().is_empty() {
        return;
    }
    let Some(path) = build_skia_path(segments) else {
        return;
    };
    let Some(shader) = build_skia_gradient_shader(gradient, opacity) else {
        return;
    };
    let paint = tiny_skia::Paint {
        shader,
        anti_alias: true,
        ..Default::default()
    };
    pixmap.fill_path(&path, &paint, to_skia_rule(fill_rule), skia_tx, mask);
}

fn to_skia_rule(rule: CanvasFillRule) -> tiny_skia::FillRule {
    match rule {
        CanvasFillRule::NonZero => tiny_skia::FillRule::Winding,
        CanvasFillRule::EvenOdd => tiny_skia::FillRule::EvenOdd,
    }
}

#[cfg_attr(
    not(feature = "gpu"),
    expect(
        dead_code,
        reason = "Used only when the `gpu` feature enables Wgpu compositing"
    )
)]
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
