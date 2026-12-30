//! Cache hostility checks, subtree replay/capture, viewport culling, and paint-slot recording.

use super::SubtreeEnvKey;
use crate::view_tree::clip_shape::{intersect_rects, transform_rect_aabb};
use crate::view_tree::node::ElementNode;
use crate::view_tree::paint::NodePaintFrame;
use crate::view_tree::paint_scene::slot_patch::{PaintSlotRecord, SlotModeFlags};
use crate::view_tree::style_bridge::stacking_env::{StackEnv, is_top_layer_node};
use crate::view_tree::{A11yId, NodeId, ViewTreeInner};
use krui_scene::PaintScene;
use krui_style::{Affine2, DisplayMode, LayoutRect, PositionMode};
use krui_ui_types::CanvasRedrawMode;

pub(crate) fn node_is_cache_hostile(inner: &ViewTreeInner, id: NodeId) -> bool {
    let Some(node) = inner.node(id) else {
        return true;
    };
    if !node.alive()
        || node.is_anchor()
        || node.has_fixed_or_top_layer_descendant()
        || node.style.layout.display == DisplayMode::None
        || matches!(
            node.style.layout.position,
            PositionMode::Fixed | PositionMode::Sticky
        )
        || is_top_layer_node(inner, id)
        || inner.a11y_engine.focused_id() == Some(A11yId::from(id).0)
        || inner.dom.sparse().active_transitions.contains_key(&id)
        || inner.style.has_keyframe_node(id)
        || inner.dirty.has_compositor_anim_for(id)
    {
        return true;
    }
    inner.dom.sparse().canvases.get(&id).is_some_and(|c| {
        matches!(
            c.canvas_mode,
            CanvasRedrawMode::PerFrame | CanvasRedrawMode::Token(_)
        )
    })
}

pub(crate) fn try_replay_cached_subtree(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    env: &StackEnv,
    is_sc_entry: bool,
    scene: &mut PaintScene,
) -> bool {
    let Some(node) = inner.node(node_id) else {
        return false;
    };
    if node.is_subtree_paint_dirty()
        || node.has_fixed_or_top_layer_descendant()
        || node.children.is_empty()
    {
        return false;
    }
    let Some(env_key) = SubtreeEnvKey::from_env(inner, env, is_sc_entry) else {
        return false;
    };
    if node_is_cache_hostile(inner, node_id) {
        inner.dirty.mark_current_capture_unreusable();
        return false;
    }
    let Some((slice, cached_scroll)) = inner
        .dirty
        .try_get_cached_subtree(node_id, &env_key, env.scroll)
    else {
        return false;
    };
    let dx = cached_scroll.0 - env.scroll.0;
    let dy = cached_scroll.1 - env.scroll.1;
    let start = scene.primitives.len();
    scene.primitives.extend_from_slice(slice);
    if dx != 0.0 || dy != 0.0 {
        let new_clip = scene.intern_clip(env.clip.rect, env.clip.radii);
        for p in &mut scene.primitives[start..] {
            p.shift_for_scroll_replay(dx, dy, new_clip.clone());
        }
    }
    inner
        .dirty
        .tag_compositor_layer_range(env.compositor_layer, start, scene);
    inner.dirty.record_cached_subtree_replay();
    true
}

#[derive(Clone, Copy)]
pub(crate) enum CaptureEntryKind {
    StackingContext,
    NonStackingSubtree,
}

#[derive(Clone, Copy)]
pub(crate) struct SubtreeCaptureSpan {
    pub(crate) node_id: NodeId,
    pub(crate) kind: CaptureEntryKind,
    pub(crate) start_len: usize,
    pub(crate) queues_clean: bool,
    pub(crate) allow_scroll_relocate: bool,
}

pub(crate) fn finish_subtree_capture(
    inner: &mut ViewTreeInner,
    env: &StackEnv,
    capture: SubtreeCaptureSpan,
    scene: &PaintScene,
) {
    let scope_reusable = inner.dirty.pop_capture_scope();
    let child_len = inner.node(capture.node_id).map_or(0, |n| n.children.len());
    if let Some(node) = inner.node_mut(capture.node_id) {
        node.set_subtree_paint_dirty(false);
    }
    if child_len == 0 || !capture.queues_clean || !scope_reusable {
        inner.dirty.remove_cached_node(capture.node_id);
        if !capture.queues_clean {
            inner.dirty.mark_current_capture_unreusable();
        }
        return;
    }
    let is_sc_entry = matches!(capture.kind, CaptureEntryKind::StackingContext);
    if let Some(env_key) = SubtreeEnvKey::from_env(inner, env, is_sc_entry) {
        let slice = &scene.primitives[capture.start_len..];
        inner.dirty.insert_cached_subtree(
            capture.node_id,
            env_key,
            env.scroll,
            slice,
            capture.allow_scroll_relocate,
        );
    } else {
        inner.dirty.remove_cached_node(capture.node_id);
    }
}

/// Returns `true` if `node_id` and its entire subtree lie strictly outside the visible clipped viewport.
pub(crate) fn subtree_culled_by_viewport(
    inner: &ViewTreeInner,
    node_id: NodeId,
    env: &StackEnv,
) -> bool {
    if env.parent_3d.is_some()
        || env.compositor_layer.is_some()
        || inner.dirty.has_compositor_anim_for(node_id)
    {
        return false;
    }
    let aff_finite = env.affine.a.is_finite()
        && env.affine.b.is_finite()
        && env.affine.c.is_finite()
        && env.affine.d.is_finite()
        && env.affine.tx.is_finite()
        && env.affine.ty.is_finite();
    if !aff_finite {
        return false;
    }
    let Some(node) = inner.node(node_id) else {
        return false;
    };
    if !node.alive()
        || node.is_anchor()
        || node.has_fixed_or_top_layer_descendant()
        || node.has_unbounded_visual()
        || matches!(
            node.style.layout.position,
            PositionMode::Fixed | PositionMode::Sticky
        )
        || (env.scene_flags.any_top_layer && is_top_layer_node(inner, node_id))
    {
        return false;
    }
    let vp = inner.dirty.current_paint_viewport();
    let vis = match env.clip.rect {
        Some(c) => intersect_rects(vp, c),
        None => vp,
    };
    if vis.width <= 0.0 || vis.height <= 0.0 {
        return true;
    }
    let b = inner.subtree_visual_bounds(node_id);
    if b.width == 0.0 && b.height == 0.0 && b.x == 0.0 && b.y == 0.0 {
        return false;
    }
    let scrolled = LayoutRect {
        x: b.x - env.scroll.0,
        y: b.y - env.scroll.1,
        width: b.width,
        height: b.height,
    };
    let screen = if env.affine == Affine2::IDENTITY {
        scrolled
    } else {
        transform_rect_aabb(env.affine, scrolled)
    };
    screen.x + screen.width < vis.x - 2.0
        || screen.x > vis.x + vis.width + 2.0
        || screen.y + screen.height < vis.y - 2.0
        || screen.y > vis.y + vis.height + 2.0
}

#[derive(Clone, Copy)]
pub(crate) struct NodeSlotSpan {
    pub(crate) start_len: usize,
    pub(crate) self_end_len: usize,
    pub(crate) end_len: usize,
    pub(crate) is_sc: bool,
    pub(crate) self_includes_content: bool,
}

pub(crate) fn record_node_slot_if_active(
    inner: &mut ViewTreeInner,
    frame: &NodePaintFrame,
    env: &StackEnv,
    span: NodeSlotSpan,
    scene: &mut PaintScene,
) {
    inner
        .dirty
        .tag_compositor_self_range(frame.node_id, span.start_len, scene);
    inner
        .dirty
        .tag_compositor_layer_range(env.compositor_layer, span.start_len, scene);
    if env.compositor_layer.is_some() || inner.dirty.has_compositor_anim_for(frame.node_id) {
        return;
    }
    // [Perf Why]: Skip O(depth * N) slot-scan checks completely under DirtyFlagOnly (C2).
    if !inner.dirty.is_bounding_damage_mode() {
        return;
    }
    let NodeSlotSpan {
        start_len,
        self_end_len,
        end_len,
        is_sc,
        self_includes_content,
    } = span;
    if end_len < self_end_len
        || self_end_len < start_len
        || env.parent_3d.is_some()
        || env.in_layer_or_perspective
        || !env.hoisted_clip.is_empty()
        || frame.layout.clips_overflow()
        || frame.layout.is_scroll_container()
        || frame.effective_paint.clip_path.is_some()
    {
        return;
    }
    if frame.child_len > 0
        && inner
            .node(frame.node_id)
            .is_some_and(ElementNode::has_fixed_or_top_layer_descendant)
    {
        return;
    }
    let full_slice = &scene.primitives[start_len..end_len];
    if full_slice
        .iter()
        .any(krui_scene::DrawPrimitive::is_layer_op)
    {
        return;
    }
    if frame.child_len > 0 && full_slice.iter().any(|p| p.clip_rect() != env.clip.rect) {
        return;
    }
    let self_len = self_end_len - start_len;
    let subtree_len = end_len - start_len;
    if subtree_len == 0 {
        return;
    }
    inner.dirty.record_paint_slot_if_bounding(PaintSlotRecord {
        node_id: frame.node_id,
        range: (start_len, self_len),
        subtree_len,
        base_affine: frame.effective_transform,
        base_opacity: frame.effective_opacity,
        base_inherited_text_color: frame.next_inherited_text_color,
        mode: SlotModeFlags::EMPTY
            .with(SlotModeFlags::SELF_ONLY, frame.child_len > 0)
            .with(SlotModeFlags::INCLUDES_CONTENT, self_includes_content)
            .with(SlotModeFlags::IS_SC, is_sc),
        env: *env,
        slice: &scene.primitives[start_len..self_end_len],
        scale: inner.style.scale_factor(),
        viewport: (scene.width, scene.height),
    });
}
