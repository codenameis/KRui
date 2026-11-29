//! Native form control indicator primitives (checkbox, radio, slider, combobox chevron, progress).

use crate::scene::{CanvasContext2D, DrawPrimitive, PaintScene};
use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::content_box::content_box_rect;
use crate::view_tree::controls::{
    parse_and_clamp_range_value, SLIDER_THUMB_SIZE_PX, SLIDER_TRACK_HEIGHT_PX,
};
use crate::view_tree::paint::push_flat_box;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color, LayoutStyle, PaintStyle, UA_SLIDER_TRACK_COLOR};
use std::sync::Arc;

fn push_indicator_rect(
    scene: &mut PaintScene,
    rect: LayoutRect,
    clip: ClipState,
    transform: Affine2,
    opacity: f32,
    color: Color,
    radius: f32,
) {
    push_flat_box(
        scene,
        rect.x,
        rect.y,
        rect.width,
        rect.height,
        clip,
        transform,
        opacity,
        color,
        radius,
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
pub(crate) fn emit_control_indicator_primitives(
    inner: &ViewTreeInner,
    node_id: NodeId,
    world_rect: LayoutRect,
    layout: &LayoutStyle,
    clip: ClipState,
    tf: Affine2,
    op: f32,
    paint: &PaintStyle,
    scene: &mut PaintScene,
) {
    if paint.appearance_none {
        return;
    }
    let Some(node) = inner.node(node_id) else {
        return;
    };
    let cb = content_box_rect(world_rect, layout);
    let has_checked_bg = paint.background_color.a > 0;
    match node.role {
        SemanticRole::Checkbox if node.is_checked() => {
            let mark_color = if paint.author_accent_color || !has_checked_bg {
                push_indicator_rect(
                    scene,
                    world_rect,
                    clip,
                    tf,
                    op,
                    paint.resolve_accent_color(),
                    paint.effective_corner_radii().max_radius(),
                );
                paint.resolve_accent_foreground()
            } else {
                paint.text_color
            };
            emit_checkbox_indicator(world_rect, cb, clip, tf, op, mark_color, scene);
        }
        SemanticRole::RadioButton if node.is_checked() => {
            emit_radio_indicator(world_rect, cb, has_checked_bg, clip, tf, op, paint, scene);
        }
        SemanticRole::Slider => {
            let bounds = inner
                .control(node_id)
                .map_or((0.0, 100.0, 1.0), |c| c.range_bounds);
            emit_slider_primitives(&node.text, bounds, world_rect, clip, tf, op, paint, scene);
        }
        SemanticRole::ComboBox => {
            emit_combo_chevron(world_rect, clip, tf, op, paint.text_color, scene);
        }
        _ => emit_progress_indicator(inner, node_id, cb, clip, tf, op, paint, scene),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn emit_radio_indicator(
    world_rect: LayoutRect,
    cb: LayoutRect,
    has_checked_bg: bool,
    clip: ClipState,
    tf: Affine2,
    op: f32,
    paint: &PaintStyle,
    scene: &mut PaintScene,
) {
    let diam = (cb.width.min(cb.height) * 0.78).max(2.0);
    let rect = LayoutRect {
        x: cb.x + (cb.width - diam) * 0.5,
        y: cb.y + (cb.height - diam) * 0.5,
        width: diam,
        height: diam,
    };
    let dot_color = if has_checked_bg && paint.author_accent_color {
        push_indicator_rect(
            scene,
            world_rect,
            clip,
            tf,
            op,
            paint.resolve_accent_color(),
            paint.effective_corner_radii().max_radius(),
        );
        paint.resolve_accent_foreground()
    } else if !has_checked_bg || paint.author_accent_color {
        paint.resolve_accent_color()
    } else {
        paint.text_color
    };
    push_indicator_rect(scene, rect, clip, tf, op, dot_color, diam * 0.5);
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn emit_progress_indicator(
    inner: &ViewTreeInner,
    node_id: NodeId,
    cb: LayoutRect,
    clip: ClipState,
    tf: Affine2,
    op: f32,
    paint: &PaintStyle,
    scene: &mut PaintScene,
) {
    if let Some(ratio) = crate::view_tree::semantics::progress_fill_ratio(inner, node_id) {
        let fill_w = cb.width * ratio;
        if fill_w > 0.5 {
            let fill_rect = LayoutRect {
                width: fill_w,
                ..cb
            };
            push_indicator_rect(
                scene,
                fill_rect,
                clip,
                tf,
                op,
                paint.resolve_accent_color(),
                paint.effective_corner_radii().max_radius(),
            );
        }
    }
}

fn emit_checkbox_indicator(
    world_rect: LayoutRect,
    cb: LayoutRect,
    clip: ClipState,
    tf: Affine2,
    op: f32,
    color: Color,
    scene: &mut PaintScene,
) {
    let (w, h) = (world_rect.width, world_rect.height);
    let (ox, oy) = (cb.x - world_rect.x, cb.y - world_rect.y);
    let (cw, ch) = (cb.width.max(2.0), cb.height.max(2.0));
    let mut ctx = CanvasContext2D::with_size(w, h);
    ctx.set_line_cap(crate::scene::CanvasLineCap::Round);
    ctx.set_line_join(crate::scene::CanvasLineJoin::Round);
    ctx.begin_path();
    ctx.move_to(ox + cw * 0.14, oy + ch * 0.52);
    ctx.line_to(ox + cw * 0.40, oy + ch * 0.78);
    ctx.line_to(ox + cw * 0.86, oy + ch * 0.22);
    ctx.stroke_path((cw.min(ch) * 0.16).max(1.5), color);
    scene.primitives.push(DrawPrimitive::CanvasBatch {
        viewport: world_rect,
        clip: clip.rect,
        clip_radius: clip.max_radius(),
        clip_radii: clip.radii,
        transform: tf,
        opacity: op,
        commands: Arc::from(ctx.into_commands()),
    });
}

fn emit_combo_chevron(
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
    ctx.set_line_cap(crate::scene::CanvasLineCap::Round);
    ctx.set_line_join(crate::scene::CanvasLineJoin::Round);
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

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn emit_slider_primitives(
    text: &str,
    (min, max, step): (f32, f32, f32),
    world_rect: LayoutRect,
    clip: ClipState,
    tf: Affine2,
    op: f32,
    paint: &PaintStyle,
    scene: &mut PaintScene,
) {
    let val = parse_and_clamp_range_value(text, (min, max, step));
    let ratio = ((val - min) / (max.max(min) - min).max(0.000_001)).clamp(0.0, 1.0);
    let pad = (SLIDER_THUMB_SIZE_PX * 0.5).min(world_rect.width * 0.2);
    let track_x = world_rect.x + pad;
    let track_w = (world_rect.width - pad * 2.0).max(2.0);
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
    push_indicator_rect(scene, track_rect, clip, tf, op, track_color, tr);
    let fill_w = (track_w * ratio).max(0.0);
    if fill_w > 0.5 {
        let fill_rect = LayoutRect {
            width: fill_w,
            ..track_rect
        };
        push_indicator_rect(scene, fill_rect, clip, tf, op, accent, tr);
    }
    let thumb_rect = LayoutRect {
        x: track_x + fill_w - SLIDER_THUMB_SIZE_PX * 0.5,
        y: world_rect.y + (world_rect.height - SLIDER_THUMB_SIZE_PX) * 0.5,
        width: SLIDER_THUMB_SIZE_PX,
        height: SLIDER_THUMB_SIZE_PX,
    };
    push_indicator_rect(
        scene,
        thumb_rect,
        clip,
        tf,
        op,
        accent,
        SLIDER_THUMB_SIZE_PX * 0.5,
    );
}
