//! Per-node paint-frame preparation and self box/content emission helpers for `paint.rs`.

use super::{
    NodePaintFrame, NodeScrollState, NodeTextFlags, compute_frame_inherited_text_color,
    node_has_text_or_input, paint_has_base_box_visuals,
};
use crate::view_tree::clip_shape::{ClipState, NodeClipScope, resolve_node_visibility};
use crate::view_tree::paint_box_layers::{emit_base_and_shadow_boxes, emit_extra_box_layers};
use crate::view_tree::paint_canvas::emit_node_indicator_or_canvas_primitives;
use crate::view_tree::paint_text::{NodeTextEmitSpec, emit_node_text_primitives};
use crate::view_tree::style_bridge::stacking_env::StackEnv;
use crate::view_tree::{A11yId, NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_scene::PaintScene;
use krui_style::LayoutRect;
use krui_style::{Affine2, Color, DisplayMode, PositionMode};
use std::rc::Rc;

pub(in crate::view_tree::paint_scene) fn prepare_node_paint_frame(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    env: &StackEnv,
    ignore_parent_clip: bool,
) -> Option<NodePaintFrame> {
    let (scroll_offset, clip_state, parent_affine, parent_opacity, inherited_text_color) = (
        env.scroll,
        env.clip,
        env.affine,
        env.opacity,
        env.inherited_color,
    );
    if crate::view_tree::semantics::is_node_semantically_hidden(inner, node_id) {
        return None;
    }
    let n = inner.node(node_id)?;
    if n.is_anchor() || n.style.layout.display == DisplayMode::None {
        return None;
    }
    let vis_hidden = n.is_visibility_hidden();
    let (scroll_offset, clip) = if n.style.layout.position == PositionMode::Fixed {
        ((0.0, 0.0), ClipState::NONE)
    } else if ignore_parent_clip {
        (scroll_offset, ClipState::NONE)
    } else {
        (scroll_offset, clip_state)
    };
    let (has_text, showing_placeholder) = node_has_text_or_input(inner, node_id, n);
    let mut world_rect = n.world_rect;
    world_rect.x -= scroll_offset.0;
    world_rect.y -= scroll_offset.1;
    let (world_rect, sticky_delta) = crate::view_tree::sticky_pos::resolve_sticky_world_rect(
        inner,
        node_id,
        scroll_offset,
        world_rect,
    );
    let child_scroll_offset = (
        scroll_offset.0 - sticky_delta.0,
        scroll_offset.1 - sticky_delta.1,
    );
    let (layout, role, raw_child_len) = (n.style.layout, n.role, n.children.len());
    let is_focused =
        inner.a11y_engine.focused_id() == Some(A11yId::from(node_id).0) && !n.is_disabled();
    let raw_paint = n.style.paint;
    let cv_skipped =
        crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(inner, node_id);
    let child_len = if cv_skipped { 0 } else { raw_child_len };
    let (effective_paint, next_inherited_text_color, effective_opacity, effective_transform) =
        compute_paint_and_transform(
            inner,
            node_id,
            raw_paint,
            world_rect,
            parent_affine,
            (parent_opacity, inherited_text_color),
        )?;
    let in_compositor_anim =
        env.compositor_layer.is_some() || inner.dirty.has_compositor_anim_for(node_id);
    finish_node_paint_frame(
        inner,
        FinishPaintFrameInput {
            node_id,
            layout,
            role,
            child_len,
            world_rect,
            clip,
            scroll_offset: child_scroll_offset,
            flags: NodeTextFlags::EMPTY
                .with(
                    NodeTextFlags::HAS_TEXT,
                    has_text && !vis_hidden && !cv_skipped,
                )
                .with(
                    NodeTextFlags::SHOWING_PLACEHOLDER,
                    showing_placeholder && !cv_skipped,
                )
                .with(NodeTextFlags::IS_FOCUSED, is_focused && !cv_skipped),
            vis_hidden,
            in_compositor_anim,
            effective_paint,
            effective_transform,
            effective_opacity,
            next_inherited_text_color,
        },
    )
}

struct FinishPaintFrameInput {
    node_id: NodeId,
    layout: krui_style::LayoutStyle,
    role: SemanticRole,
    child_len: usize,
    world_rect: LayoutRect,
    clip: ClipState,
    scroll_offset: (f32, f32),
    flags: NodeTextFlags,
    vis_hidden: bool,
    in_compositor_anim: bool,
    effective_paint: krui_style::PaintStyle,
    effective_transform: Affine2,
    effective_opacity: f32,
    next_inherited_text_color: Option<Color>,
}

fn finish_node_paint_frame(
    inner: &mut ViewTreeInner,
    input: FinishPaintFrameInput,
) -> Option<NodePaintFrame> {
    let FinishPaintFrameInput {
        node_id,
        layout,
        role,
        child_len,
        world_rect,
        clip,
        scroll_offset,
        flags,
        vis_hidden,
        in_compositor_anim,
        effective_paint,
        effective_transform,
        effective_opacity,
        next_inherited_text_color,
    } = input;
    let clip_scope = if layout.clips_overflow() {
        NodeClipScope::ClipsSelf
    } else if child_len == 0 {
        NodeClipScope::UnclippedLeaf
    } else {
        NodeClipScope::UnclippedWithChildren
    };
    let vis_clip = if in_compositor_anim { None } else { clip.rect };
    let Some((draw_rect, self_visible)) = resolve_node_visibility(
        clip_scope,
        world_rect,
        vis_clip,
        effective_transform,
        &effective_paint,
    ) else {
        inner.dirty.record_culled_subtree();
        return None;
    };
    let radial_gradient = crate::view_tree::pointer_vars::resolve_radial_gradient_for_node(
        inner,
        node_id,
        world_rect,
        &effective_paint,
    );
    let conic_gradient = crate::view_tree::pointer_vars::resolve_conic_gradient_for_node(
        inner,
        node_id,
        world_rect,
        &effective_paint,
    );
    let scroll_pair = inner.scroll(node_id).map_or(((0.0, 0.0), 0.0), |s| {
        ((s.scroll_x, s.scroll_y), s.cached_max_scroll_y)
    });
    Some(NodePaintFrame {
        node_id,
        layout,
        effective_paint,
        role,
        world_rect,
        draw_rect,
        self_visible: self_visible && !vis_hidden,
        child_len,
        scroll: NodeScrollState {
            inherited: scroll_offset,
            self_offset: scroll_pair.0,
            max_scroll_y: scroll_pair.1,
        },
        flags,
        clip,
        radial_gradient,
        conic_gradient,
        effective_transform,
        effective_opacity,
        next_inherited_text_color,
    })
}

fn compute_paint_and_transform(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    raw_paint: krui_style::PaintStyle,
    world_rect: LayoutRect,
    parent_affine: Affine2,
    (parent_opacity, inherited_text_color): (f32, Option<Color>),
) -> Option<(krui_style::PaintStyle, Option<Color>, f32, Affine2)> {
    let mut effective_paint = inner.resolve_transitioned_node_paint(node_id, raw_paint);
    if inner.style.propagated_canvas_node() == Some(node_id)
        && effective_paint.background_gradient.is_none()
        && effective_paint.radial_gradient.is_none()
        && effective_paint.conic_gradient.is_none()
    {
        effective_paint.background_color = Color::TRANSPARENT;
    }
    let next_inherited =
        compute_frame_inherited_text_color(&mut effective_paint, inherited_text_color);
    let p_op = if parent_opacity.is_finite() {
        parent_opacity
    } else {
        1.0
    };
    let n_op = if effective_paint.opacity.is_finite() {
        effective_paint.opacity
    } else {
        1.0
    };
    let effective_opacity = (p_op * n_op).clamp(0.0, 1.0);
    if effective_opacity <= 0.0 {
        return None;
    }
    let effective_transform = parent_affine * node_local_affine(&effective_paint, world_rect);
    Some((
        effective_paint,
        next_inherited,
        effective_opacity,
        effective_transform,
    ))
}

fn node_local_affine(paint: &krui_style::PaintStyle, r: LayoutRect) -> Affine2 {
    paint.effective_affine_for_rect(r.x, r.y, r.width, r.height)
}

pub(in crate::view_tree::paint_scene) fn emit_node_self_box_primitives(
    f: &NodePaintFrame,
    scene: &mut PaintScene,
) {
    emit_base_and_shadow_boxes(
        f,
        paint_has_base_box_visuals(&f.effective_paint, &f.layout),
        scene,
    );
    emit_extra_box_layers(f, scene);
}

pub(in crate::view_tree::paint_scene) fn emit_node_self_content_primitives(
    inner: &mut ViewTreeInner,
    f: &NodePaintFrame,
    scene: &mut PaintScene,
) {
    if crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(inner, f.node_id) {
        return;
    }
    let (has_text, showing_placeholder, is_focused) = (
        f.flags.has_text(),
        f.flags.showing_placeholder(),
        f.flags.is_focused(),
    );
    if has_text {
        let tc = if showing_placeholder {
            let base = f
                .effective_paint
                .placeholder_color
                .unwrap_or(f.effective_paint.text_color);
            let op = f.effective_paint.placeholder_opacity.clamp(0.0, 1.0);
            Color {
                a: ((base.a as f32) * op).round() as u8,
                ..base
            }
        } else {
            f.effective_paint.text_color
        };
        if let Some(style) = inner.node(f.node_id).map(|n| Rc::clone(&n.style)) {
            emit_node_text_primitives(
                inner,
                NodeTextEmitSpec {
                    node_id: f.node_id,
                    style: &style,
                    effective_paint: &f.effective_paint,
                    role: f.role,
                    world_rect: f.world_rect,
                    showing_placeholder,
                    is_focused,
                    text_color: tc,
                    outer_clip_state: f.clip,
                    effective_transform: f.effective_transform,
                    effective_opacity: f.effective_opacity,
                },
                scene,
            );
        }
    }
    emit_node_indicator_or_canvas_primitives(inner, f, f.role == SemanticRole::Canvas, scene);
}

pub(in crate::view_tree::paint_scene) fn node_has_indicator_or_replaced_content(
    inner: &ViewTreeInner,
    f: &NodePaintFrame,
) -> bool {
    f.role == SemanticRole::Canvas
        || inner.media(f.node_id).is_some()
        || inner.dom.sparse().canvases.contains_key(&f.node_id)
        || inner.dom.sparse().controls.contains_key(&f.node_id)
        || inner.dom.sparse().text_edits.contains_key(&f.node_id)
}
