//! Interleaved `<canvas>` text, image, and clip-rect primitive helpers.

use super::{CanvasEmitCtx, CanvasEmitState};
use crate::view_tree::ViewTreeInner;
use crate::view_tree::clip_shape::transform_rect_aabb;
use crate::view_tree::clip_shape::{ClipState, intersect_clip_states};
use krui_scene::{DrawPrimitive, PaintScene, ResolvedClipPath};
use krui_style::LayoutRect;
use krui_style::{Affine2, CssFilterEffect, LineHeight, TextStyle};
use krui_ui_types::{CanvasCommand, CanvasFillRule, CanvasTextAlign, PathSegment};
use std::sync::Arc;

pub(super) fn emit_interleaved_primitive_cmd(
    state: &mut CanvasEmitState,
    inner: &mut ViewTreeInner,
    cmd: &CanvasCommand,
    ctx: CanvasEmitCtx,
    scene: &mut PaintScene,
) {
    state.flush_batch(
        ctx.world_rect,
        ctx.clip,
        ctx.effective_transform,
        ctx.effective_opacity,
        scene,
    );
    let eff_clip = intersect_active_rect_clips(ctx.clip, ctx.canvas_origin, &state.clips);
    let complex_layers = push_complex_canvas_clip_layers(&state.clips, ctx, eff_clip, scene);
    let prim_tx = ctx.canvas_origin * state.local_tx;
    match cmd {
        CanvasCommand::DrawText {
            text,
            x,
            y,
            font_size,
            font_weight,
            color,
            align,
        } => push_canvas_text_primitive(
            inner,
            CanvasTextDrawSpec {
                text,
                x: *x,
                y: *y,
                font_size: *font_size,
                font_weight: *font_weight,
                color: *color,
                align: *align,
                world_tx: prim_tx,
                clip: eff_clip,
                opacity: ctx.effective_opacity,
            },
            scene,
        ),
        CanvasCommand::DrawImage {
            source,
            src_rect,
            dst_rect,
            alpha,
        } => {
            let safe_alpha = if alpha.is_finite() {
                alpha.clamp(0.0, 1.0)
            } else {
                0.0
            };
            push_canvas_image_primitive(
                source,
                *src_rect,
                *dst_rect,
                (
                    prim_tx,
                    eff_clip,
                    (ctx.effective_opacity * safe_alpha).clamp(0.0, 1.0),
                ),
                scene,
            );
        }
        CanvasCommand::FillRect { .. }
        | CanvasCommand::StrokeRect { .. }
        | CanvasCommand::FillCircle { .. }
        | CanvasCommand::StrokeLine { .. }
        | CanvasCommand::FillPath { .. }
        | CanvasCommand::StrokePath { .. }
        | CanvasCommand::SetTransform(_)
        | CanvasCommand::PushClip { .. }
        | CanvasCommand::PopClip
        | CanvasCommand::FillGradient { .. }
        | CanvasCommand::FillRectsBatch { .. }
        | CanvasCommand::StrokePolyline { .. }
        | CanvasCommand::StrokeSegmentsBatch { .. }
        | CanvasCommand::DrawMarkersBatch { .. } => {}
    }
    for _ in 0..complex_layers {
        scene.primitives.push(DrawPrimitive::PopLayer);
    }
}

fn push_complex_canvas_clip_layers(
    clips: &[(Affine2, Vec<PathSegment>, CanvasFillRule)],
    ctx: CanvasEmitCtx,
    eff_clip: ClipState,
    scene: &mut PaintScene,
) -> usize {
    let mut complex_layers = 0_usize;
    let layer_bounds = transform_rect_aabb(ctx.effective_transform, ctx.world_rect);
    for (clip_tx, segs, fill_rule) in clips {
        let combined = ctx.canvas_origin * *clip_tx;
        let is_axis_rect = combined.b.abs() <= 1e-4
            && combined.c.abs() <= 1e-4
            && extract_axis_rect_from_segments(segs).is_some();
        if !is_axis_rect {
            let clip_rule = match fill_rule {
                CanvasFillRule::NonZero => krui_style::ClipFillRule::NonZero,
                CanvasFillRule::EvenOdd => krui_style::ClipFillRule::EvenOdd,
            };
            let clip_arc = scene.intern_clip(eff_clip.rect, eff_clip.radii);
            scene.primitives.push(DrawPrimitive::PushLayer {
                bounds: layer_bounds,
                clip: clip_arc,
                opacity: 1.0,
                extras: Some(Arc::new(krui_scene::LayerExtras {
                    local_clip: None,
                    clip_path: Some(ResolvedClipPath {
                        fill_rule: clip_rule,
                        segments: Arc::from(segs.as_slice()),
                        transform: combined,
                    }),
                    perspective: None,
                    filter: CssFilterEffect::IDENTITY,
                })),
            });
            complex_layers += 1;
        }
    }
    complex_layers
}

struct CanvasTextDrawSpec<'a> {
    text: &'a str,
    x: f32,
    y: f32,
    font_size: f32,
    font_weight: u16,
    color: krui_style::Color,
    align: CanvasTextAlign,
    world_tx: Affine2,
    clip: ClipState,
    opacity: f32,
}

fn push_canvas_text_primitive(
    inner: &mut ViewTreeInner,
    spec: CanvasTextDrawSpec<'_>,
    scene: &mut PaintScene,
) {
    let CanvasTextDrawSpec {
        text,
        x,
        y,
        font_size,
        font_weight,
        color,
        align,
        world_tx,
        clip,
        opacity,
    } = spec;
    if text.is_empty() || !(opacity.is_finite() && opacity > 0.0) {
        return;
    }
    let scale = inner.style.scale_factor().clamp(1.0, 4.0);
    let style = TextStyle {
        font_size,
        font_weight,
        line_height: LineHeight::Factor(1.2),
        ..TextStyle::default()
    };
    let shaped = inner
        .text_engine
        .shape_styled_text(text, &style, None, scale);
    if shaped.glyphs.is_empty() {
        return;
    }
    let align_dx = match align {
        CanvasTextAlign::Left => 0.0,
        CanvasTextAlign::Center => -shaped.measured_width * 0.5,
        CanvasTextAlign::Right => -shaped.measured_width,
    };
    let (glyphs, glyph_source) = crate::view_tree::node::build_scene_glyph_run(&shaped.glyphs);
    let clip_arc = scene.intern_clip(clip.rect, clip.radii);
    scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x: 0.0,
        origin_y: 0.0,
        clip: clip_arc,
        transform: world_tx * Affine2::translation(x + align_dx, y),
        opacity,
        color,
        glyphs,
        glyph_source,
    });
}

fn push_canvas_image_primitive(
    source: &krui_ui_types::ImageSource,
    src_rect: Option<[f32; 4]>,
    dst_rect: LayoutRect,
    (world_tx, clip, opacity): (Affine2, ClipState, f32),
    scene: &mut PaintScene,
) {
    if opacity <= 0.0 || dst_rect.width <= 0.0 || dst_rect.height <= 0.0 {
        return;
    }
    let uv_rect = match src_rect {
        Some([sx, sy, sw, sh]) => {
            let (iw, ih) = source.intrinsic_dimensions();
            let (w, h) = (iw.max(1) as f32, ih.max(1) as f32);
            [
                (sx / w).clamp(0.0, 1.0),
                (sy / h).clamp(0.0, 1.0),
                ((sx + sw) / w).clamp(0.0, 1.0),
                ((sy + sh) / h).clamp(0.0, 1.0),
            ]
        }
        None => [0.0, 0.0, 1.0, 1.0],
    };
    let clip_arc = scene.intern_clip(clip.rect, clip.radii);
    scene.primitives.push(DrawPrimitive::Image {
        rect: dst_rect,
        clip: clip_arc,
        transform: world_tx,
        opacity,
        payload: Arc::new(krui_scene::ImagePayload {
            source: source.clone(),
            uv_rect,
            border_radius: 0.0,
        }),
    });
}

pub(super) fn intersect_active_rect_clips(
    base: ClipState,
    canvas_origin: Affine2,
    clips: &[(Affine2, Vec<PathSegment>, CanvasFillRule)],
) -> ClipState {
    let mut cur = base;
    for (tx, segs, _) in clips {
        let combined = canvas_origin * *tx;
        if combined.b.abs() > 1e-4 || combined.c.abs() > 1e-4 {
            continue;
        }
        if let Some(rect) = extract_axis_rect_from_segments(segs) {
            let aabb = transform_rect_aabb(combined, rect);
            cur = intersect_clip_states(cur, aabb, [0.0; 4]);
        }
    }
    cur
}

pub(super) fn extract_axis_rect_from_segments(segs: &[PathSegment]) -> Option<LayoutRect> {
    if segs.len() != 5 {
        return None;
    }
    let (
        PathSegment::MoveTo(x0, y0),
        PathSegment::LineTo(x1, y1),
        PathSegment::LineTo(x2, y2),
        PathSegment::LineTo(x3, y3),
        PathSegment::Close,
    ) = (segs[0], segs[1], segs[2], segs[3], segs[4])
    else {
        return None;
    };
    if (y0 - y1).abs() > 1e-3
        || (x1 - x2).abs() > 1e-3
        || (y2 - y3).abs() > 1e-3
        || (x3 - x0).abs() > 1e-3
    {
        return None;
    }
    Some(LayoutRect {
        x: x0.min(x2),
        y: y0.min(y2),
        width: (x2 - x0).abs(),
        height: (y2 - y0).abs(),
    })
}
