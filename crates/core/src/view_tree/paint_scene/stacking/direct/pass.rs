//! Non-stacking subtree emission, local clip layers, and retained slot capture.

use super::{emit_direct_children, DirectChildPass, DirectStepQueues};
use crate::scene::{DrawPrimitive, PaintScene};
use crate::view_tree::clip_shape::{compute_child_clip_layer, LocalClipLayer};
use crate::view_tree::paint::{
    emit_node_self_box_primitives, emit_node_self_content_primitives, prepare_node_paint_frame,
    NodePaintFrame,
};
use crate::view_tree::paint_scene::stacking::{
    is_flex_or_grid, node_is_scroll_and_clip, HoistedClipWrap, StackEnv,
};
use crate::view_tree::pointer_vars::is_pseudo_before_node;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_layout::LayoutRect;

pub(super) fn emit_positioned_non_sc_direct(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    env: StackEnv,
    scene: &mut PaintScene,
) {
    let Some(frame) = prepare_node_paint_frame(inner, nid, &env, false) else {
        return;
    };
    let mut dummy = DirectStepQueues::default();
    emit_direct_non_sc_subtree(inner, &frame, env, &mut dummy, scene, true);
}

type DirectChildEnv = (StackEnv, Option<LocalClipLayer>, Option<LayoutRect>, bool);

pub(super) fn next_env_for_frame(frame: &NodePaintFrame, env: StackEnv) -> DirectChildEnv {
    let (is_scroll, clips_self) = node_is_scroll_and_clip(&frame.layout);
    let next_scroll = if is_scroll {
        (
            frame.scroll.inherited.0 + frame.scroll.self_offset.0,
            frame.scroll.inherited.1 + frame.scroll.self_offset.1,
        )
    } else {
        frame.scroll.inherited
    };
    let (next_clip, local_clip, clip_bounds) = compute_child_clip_layer(
        clips_self,
        frame.world_rect,
        &frame.effective_paint,
        &frame.layout,
        frame.effective_transform,
        frame.clip,
    );
    let hoisted_clip = local_clip.map_or(env.hoisted_clip, |lc| {
        env.hoisted_clip.with_pushed(HoistedClipWrap {
            bounds: clip_bounds.unwrap_or(frame.draw_rect),
            outer_clip: frame.clip,
            local_clip: lc,
        })
    });
    let child_env = StackEnv {
        scroll: next_scroll,
        clip: next_clip,
        hoisted_clip,
        affine: frame.effective_transform,
        opacity: frame.effective_opacity,
        inherited_color: frame.next_inherited_text_color,
        parent_is_flex_or_grid: is_flex_or_grid(frame.layout.display),
        in_layer_or_perspective: env.in_layer_or_perspective || local_clip.is_some(),
        ..env
    };
    (child_env, local_clip, clip_bounds, is_scroll)
}

pub(super) fn emit_direct_non_sc_subtree(
    inner: &mut ViewTreeInner,
    frame: &NodePaintFrame,
    env: StackEnv,
    queues: &mut DirectStepQueues,
    scene: &mut PaintScene,
    emit_inflow: bool,
) {
    if !emit_inflow {
        if frame.child_len > 0 {
            let (child_env, _, _, _) = next_env_for_frame(frame, env);
            emit_direct_children(
                inner,
                frame.node_id,
                child_env,
                DirectChildPass::CollectHoistedOnly,
                queues,
                scene,
            );
        }
        return;
    }
    if crate::view_tree::paint_scene::retained_cache::try_replay_cached_subtree(
        inner,
        frame.node_id,
        &env,
        false,
        scene,
    ) {
        return;
    }
    emit_direct_non_sc_uncached(inner, frame, env, queues, scene);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DirectContentOrder {
    SelfFirst,
    LeadingBefore,
}

struct DirectSelfSlotFlags {
    start_len: usize,
    local_clip: bool,
    is_scroll: bool,
    order: DirectContentOrder,
}

fn emit_direct_self_and_slot(
    inner: &mut ViewTreeInner,
    frame: &NodePaintFrame,
    env: &StackEnv,
    slot: DirectSelfSlotFlags,
    scene: &mut PaintScene,
) -> usize {
    let DirectSelfSlotFlags {
        start_len,
        local_clip,
        is_scroll,
        order,
    } = slot;
    let leading_before = order == DirectContentOrder::LeadingBefore;
    if frame.self_visible {
        emit_node_self_box_primitives(frame, scene);
        if !leading_before && !local_clip {
            emit_node_self_content_primitives(inner, frame, scene);
        }
    }
    let self_end_len = scene.primitives.len();
    if frame.child_len == 0 && !local_clip && !is_scroll {
        crate::view_tree::paint_scene::retained_cache::record_node_slot_if_active(
            inner,
            frame,
            env,
            crate::view_tree::paint_scene::retained_cache::NodeSlotSpan {
                start_len,
                self_end_len,
                end_len: self_end_len,
                is_sc: false,
                self_includes_content: !leading_before,
            },
            scene,
        );
    }
    self_end_len
}

fn emit_direct_non_sc_uncached(
    inner: &mut ViewTreeInner,
    frame: &NodePaintFrame,
    env: StackEnv,
    queues: &mut DirectStepQueues,
    scene: &mut PaintScene,
) {
    let (child_env, local_clip, clip_bounds, is_scroll) = next_env_for_frame(frame, env);
    let start_len = scene.primitives.len();
    let (z0_before, zp_before) = (queues.zero_pos.len(), queues.pos.len());
    let reusable =
        !crate::view_tree::paint_scene::retained_cache::node_is_cache_hostile(inner, frame.node_id);
    inner.dirty.push_capture_scope(reusable);

    let leading_before = frame.child_len > 0
        && inner
            .node(frame.node_id)
            .and_then(|n| n.children.first().copied())
            .is_some_and(|c| is_pseudo_before_node(inner, c));
    let self_end_len = emit_direct_self_and_slot(
        inner,
        frame,
        &env,
        DirectSelfSlotFlags {
            start_len,
            local_clip: local_clip.is_some(),
            is_scroll,
            order: if leading_before {
                DirectContentOrder::LeadingBefore
            } else {
                DirectContentOrder::SelfFirst
            },
        },
        scene,
    );
    if let Some(lc) = local_clip {
        push_local_clip_layer(scene, frame, clip_bounds, lc);
        if frame.self_visible && !leading_before {
            emit_node_self_content_primitives(inner, frame, scene);
        }
    }
    let culled_before = inner.dirty.culled_subtrees_count();
    if frame.child_len > 0 {
        emit_direct_children(
            inner,
            frame.node_id,
            child_env,
            DirectChildPass::InFlow {
                sc_self: leading_before.then_some(frame),
            },
            queues,
            scene,
        );
    }
    if local_clip.is_some() {
        scene.primitives.push(DrawPrimitive::PopLayer);
    }
    if is_scroll {
        crate::view_tree::paint_scene::slot_patch::record_scroll_slot_and_thumb(
            inner,
            frame,
            crate::view_tree::paint_scene::slot_patch::ScrollSlotCapture {
                child_clip: child_env.clip,
                local_clip,
                prim_start: start_len,
                in_layer_or_perspective: env.in_layer_or_perspective || env.parent_3d.is_some(),
            },
            scene,
        );
    }
    let queues_clean = queues.zero_pos.len() == z0_before && queues.pos.len() == zp_before;
    let can_slot = frame.child_len > 0
        && local_clip.is_none()
        && !is_scroll
        && !leading_before
        && queues_clean
        && inner.dirty.culled_subtrees_count() == culled_before;
    finish_direct_non_sc_capture(
        inner,
        frame,
        &env,
        (start_len, self_end_len),
        (can_slot, queues_clean),
        scene,
    );
}

fn finish_direct_non_sc_capture(
    inner: &mut ViewTreeInner,
    frame: &NodePaintFrame,
    env: &StackEnv,
    (start_len, self_end_len): (usize, usize),
    (can_slot, queues_clean): (bool, bool),
    scene: &mut PaintScene,
) {
    if can_slot {
        record_direct_container_slot(inner, frame, env, (start_len, self_end_len), scene);
    }
    crate::view_tree::paint_scene::retained_cache::finish_subtree_capture(
        inner,
        env,
        crate::view_tree::paint_scene::retained_cache::SubtreeCaptureSpan {
            node_id: frame.node_id,
            kind:
                crate::view_tree::paint_scene::retained_cache::CaptureEntryKind::NonStackingSubtree,
            start_len,
            queues_clean,
        },
        scene,
    );
}

fn push_local_clip_layer(
    scene: &mut PaintScene,
    frame: &NodePaintFrame,
    clip_bounds: Option<LayoutRect>,
    lc: LocalClipLayer,
) {
    scene.primitives.push(DrawPrimitive::PushLayer {
        bounds: clip_bounds.unwrap_or(frame.draw_rect),
        clip: frame.clip.rect,
        clip_radius: frame.clip.max_radius(),
        clip_radii: frame.clip.radii,
        local_clip: Some(lc),
        clip_path: None,
        perspective: None,
        opacity: 1.0,
        filter: krui_style::CssFilterEffect::IDENTITY,
    });
}

fn record_direct_container_slot(
    inner: &mut ViewTreeInner,
    frame: &NodePaintFrame,
    env: &StackEnv,
    (start_len, self_end_len): (usize, usize),
    scene: &PaintScene,
) {
    crate::view_tree::paint_scene::retained_cache::record_node_slot_if_active(
        inner,
        frame,
        env,
        crate::view_tree::paint_scene::retained_cache::NodeSlotSpan {
            start_len,
            self_end_len,
            end_len: scene.primitives.len(),
            is_sc: false,
            self_includes_content: true,
        },
        scene,
    );
}
