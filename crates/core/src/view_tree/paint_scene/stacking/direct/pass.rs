//! Non-stacking subtree emission, local clip layers, and retained slot capture.

use super::{DirectChildPass, DirectStepQueues, emit_direct_children};
use crate::view_tree::clip_shape::{ClipLayerMode, LocalClipLayer, compute_child_clip_layer};
use crate::view_tree::paint::{
    NodePaintFrame, emit_node_self_box_primitives, emit_node_self_content_primitives,
    prepare_node_paint_frame,
};
use crate::view_tree::paint_scene::stacking::{
    HoistedClipWrap, StackEnv, is_flex_or_grid, node_is_scroll_and_clip,
};
use crate::view_tree::pointer_vars::is_pseudo_before_node;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_scene::{DrawPrimitive, PaintScene};
use krui_style::LayoutRect;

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

pub(super) fn next_env_for_frame(
    inner: &ViewTreeInner,
    frame: &NodePaintFrame,
    env: StackEnv,
) -> DirectChildEnv {
    let (is_scroll, clips_self) = node_is_scroll_and_clip(&frame.layout);
    let next_scroll = if is_scroll {
        (
            frame.scroll.inherited.0 + frame.scroll.self_offset.0,
            frame.scroll.inherited.1 + frame.scroll.self_offset.1,
        )
    } else {
        frame.scroll.inherited
    };
    let next_non_scroll = if inner.dirty.has_compositor_non_scroll_for(frame.node_id) {
        Some(krui_scene::LayerId(frame.node_id.index))
    } else {
        env.non_scroll_compositor_layer
    };
    let compositor_layer = if inner.dirty.has_compositor_scroll_for(frame.node_id) {
        Some(krui_scene::LayerId::scroll_content(frame.node_id.index))
    } else if inner.dirty.has_compositor_non_scroll_for(frame.node_id) {
        Some(krui_scene::LayerId(frame.node_id.index))
    } else {
        env.compositor_layer
    };
    let promote_for_compositor = next_non_scroll.is_some() || env.compositor_layer.is_some();
    let clip_mode = if !clips_self {
        ClipLayerMode::PassThrough
    } else if promote_for_compositor {
        ClipLayerMode::ForcePromote
    } else {
        ClipLayerMode::FlatOrPromote
    };
    let (next_clip, local_clip, clip_bounds) = compute_child_clip_layer(
        clip_mode,
        frame.world_rect,
        &frame.effective_paint,
        &frame.layout,
        frame.effective_transform,
        frame.clip,
    );
    let owner_layer = if inner.dirty.has_compositor_non_scroll_for(frame.node_id) {
        Some(krui_scene::LayerId(frame.node_id.index))
    } else {
        env.compositor_layer
    };
    let hoisted_clip = local_clip.map_or(env.hoisted_clip, |lc| {
        env.hoisted_clip.with_pushed(HoistedClipWrap {
            bounds: clip_bounds.unwrap_or(frame.draw_rect),
            outer_clip: frame.clip,
            local_clip: lc,
            owner_layer,
        })
    });
    let child_env = StackEnv {
        scroll: next_scroll,
        clip: next_clip,
        hoisted_clip,
        affine: frame.effective_transform,
        hit_non_scroll_affine: krui_style::Affine2::IDENTITY,
        opacity: frame.effective_opacity,
        inherited_color: frame.next_inherited_text_color,
        parent_is_flex_or_grid: is_flex_or_grid(frame.layout.display),
        in_layer_or_perspective: env.in_layer_or_perspective || local_clip.is_some(),
        compositor_layer,
        non_scroll_compositor_layer: next_non_scroll,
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
            let (child_env, _, _, _) = next_env_for_frame(inner, frame, env);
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
            let c_start = scene.primitives.len();
            emit_node_self_content_primitives(inner, frame, scene);
            inner
                .dirty
                .tag_compositor_scroll_range(frame.node_id, c_start, scene);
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
    inner.dirty.record_compositor_base_affine(
        frame.node_id,
        frame.effective_transform,
        frame.scroll.inherited,
    );
    let (child_env, local_clip, clip_bounds, is_scroll) = next_env_for_frame(inner, frame, env);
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
            let c_start = scene.primitives.len();
            emit_node_self_content_primitives(inner, frame, scene);
            inner
                .dirty
                .tag_compositor_scroll_range(frame.node_id, c_start, scene);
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
    let allow_scroll_relocate = inner.dirty.culled_subtrees_count() == culled_before;
    let can_slot = frame.child_len > 0
        && local_clip.is_none()
        && !is_scroll
        && !leading_before
        && queues_clean
        && allow_scroll_relocate;
    finish_direct_non_sc_capture(
        inner,
        frame,
        &env,
        (start_len, self_end_len),
        (can_slot, queues_clean, allow_scroll_relocate),
        scene,
    );
}

fn finish_direct_non_sc_capture(
    inner: &mut ViewTreeInner,
    frame: &NodePaintFrame,
    env: &StackEnv,
    (start_len, self_end_len): (usize, usize),
    (can_slot, queues_clean, allow_scroll_relocate): (bool, bool, bool),
    scene: &mut PaintScene,
) {
    if can_slot {
        record_direct_container_slot(inner, frame, env, (start_len, self_end_len), scene);
    }
    inner
        .dirty
        .tag_compositor_self_range(frame.node_id, start_len, scene);
    inner
        .dirty
        .tag_compositor_layer_range(env.compositor_layer, start_len, scene);
    crate::view_tree::paint_scene::retained_cache::finish_subtree_capture(
        inner,
        env,
        crate::view_tree::paint_scene::retained_cache::SubtreeCaptureSpan {
            node_id: frame.node_id,
            kind:
                crate::view_tree::paint_scene::retained_cache::CaptureEntryKind::NonStackingSubtree,
            start_len,
            queues_clean,
            allow_scroll_relocate,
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
    let clip_arc = scene.intern_clip(frame.clip.rect, frame.clip.radii);
    scene.primitives.push(DrawPrimitive::PushLayer {
        bounds: clip_bounds.unwrap_or(frame.draw_rect),
        clip: clip_arc,
        opacity: 1.0,
        extras: Some(std::sync::Arc::new(krui_scene::LayerExtras {
            local_clip: Some(lc),
            ..krui_scene::LayerExtras::default()
        })),
    });
}

fn record_direct_container_slot(
    inner: &mut ViewTreeInner,
    frame: &NodePaintFrame,
    env: &StackEnv,
    (start_len, self_end_len): (usize, usize),
    scene: &mut PaintScene,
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
