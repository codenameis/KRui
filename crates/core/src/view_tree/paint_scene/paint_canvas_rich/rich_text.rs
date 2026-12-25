//! Interleaved `<canvas>` text, image, and clip-rect primitive helpers.

use super::{CanvasEmitCtx, CanvasEmitState};
use crate::scene::{
    CanvasCommand, CanvasFillRule, CanvasTextAlign, DrawPrimitive, PaintScene, PathSegment,
};
use crate::view_tree::clip_shape::{intersect_clip_states, ClipState};
use crate::view_tree::hit_test::transform_rect_aabb;
use crate::view_tree::ViewTreeInner;
use krui_layout::LayoutRect;
use krui_style::{Affine2, LineHeight, TextStyle};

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
        } => push_canvas_image_primitive(
            source,
            *src_rect,
            *dst_rect,
            (prim_tx, eff_clip, ctx.effective_opacity * *alpha),
            scene,
        ),
        _ => {}
    }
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
    if text.is_empty() || opacity <= 0.0 {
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
    scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x: 0.0,
        origin_y: 0.0,
        clip: clip.rect,
        clip_radius: clip.max_radius(),
        clip_radii: clip.radii,
        transform: world_tx * Affine2::translation(x + align_dx, y),
        opacity,
        color,
        glyphs: shaped.glyphs,
    });
}

fn push_canvas_image_primitive(
    source: &crate::media::ImageSource,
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
    scene.primitives.push(DrawPrimitive::Image {
        rect: dst_rect,
        uv_rect,
        clip: clip.rect,
        clip_radius: clip.max_radius(),
        clip_radii: clip.radii,
        transform: world_tx,
        opacity,
        border_radius: 0.0,
        source: source.clone(),
    });
}

pub(super) fn intersect_active_rect_clips(
    base: ClipState,
    canvas_origin: Affine2,
    clips: &[(Affine2, Vec<PathSegment>, CanvasFillRule)],
) -> ClipState {
    let mut cur = base;
    for (tx, segs, _) in clips {
        if let Some(rect) = extract_axis_rect_from_segments(segs) {
            let aabb = transform_rect_aabb(canvas_origin * *tx, rect);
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
