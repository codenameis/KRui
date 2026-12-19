//! Direct (non-negative-`z-index`) Stacking Context body emission split out of [`super`].

use super::{
    creates_stacking_context, emit_stacking_context, emit_with_hoisted_clip, is_flex_or_grid,
    is_top_layer_node, node_is_scroll_and_clip, HoistedClipWrap, StackEnv, StackingNodeRole,
};
use crate::scene::{DrawPrimitive, PaintScene};
use crate::view_tree::clip_shape::{compute_child_clip_layer, LocalClipLayer};
use crate::view_tree::paint::{
    emit_node_self_box_primitives, emit_node_self_content_primitives, prepare_node_paint_frame,
    NodePaintFrame,
};
use crate::view_tree::pointer_vars::is_pseudo_before_node;
use crate::view_tree::semantics::is_node_semantically_hidden;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::{DisplayMode, PositionMode};

#[derive(Default)]
struct DirectStepQueues {
    zero_pos: Vec<(NodeId, StackEnv, bool)>,
    pos: Vec<(NodeId, i32, StackEnv)>,
}

#[derive(Clone, Copy)]
enum DirectChildPass<'a> {
    InFlow { sc_self: Option<&'a NodePaintFrame> },
    CollectHoistedOnly,
}

pub(super) fn emit_sc_body_direct(
    inner: &mut ViewTreeInner,
    sc_frame: &NodePaintFrame,
    child_env: StackEnv,
    scene: &mut PaintScene,
) {
    let mut queues = DirectStepQueues::default();
    emit_direct_children(
        inner,
        sc_frame.node_id,
        child_env,
        DirectChildPass::InFlow {
            sc_self: Some(sc_frame),
        },
        &mut queues,
        scene,
    );
    for (nid, mut env, is_sc) in queues.zero_pos {
        let wrap = env.hoisted_clip.take();
        emit_with_hoisted_clip(wrap, scene, |s| {
            if is_sc {
                emit_stacking_context(inner, nid, env, false, s);
            } else {
                emit_positioned_non_sc_direct(inner, nid, env, s);
            }
        });
    }
    if !queues.pos.is_empty() {
        queues.pos.sort_by_key(|c| c.1);
        for (nid, _, mut env) in queues.pos {
            let wrap = env.hoisted_clip.take();
            emit_with_hoisted_clip(wrap, scene, |s| {
                emit_stacking_context(inner, nid, env, false, s);
            });
        }
    }
}

fn emit_direct_children(
    inner: &mut ViewTreeInner,
    parent_id: NodeId,
    env: StackEnv,
    pass: DirectChildPass<'_>,
    queues: &mut DirectStepQueues,
    scene: &mut PaintScene,
) {
    let sc_self = match pass {
        DirectChildPass::InFlow { sc_self } => sc_self,
        DirectChildPass::CollectHoistedOnly => None,
    };
    let emit_inflow = matches!(pass, DirectChildPass::InFlow { .. });
    let child_len = inner.node(parent_id).map_or(0, |n| n.children.len());
    let mut emitted_self = sc_self.is_none();
    for i in 0..child_len {
        let Some(cid) = inner
            .node(parent_id)
            .and_then(|n| n.children.get(i).copied())
        else {
            break;
        };
        if !emitted_self && !is_pseudo_before_node(inner, cid) {
            if let Some(f) = sc_self.filter(|f| f.self_visible) {
                emit_node_self_content_primitives(inner, f, scene);
            }
            emitted_self = true;
        }
        visit_direct_child(inner, cid, env, queues, scene, emit_inflow);
    }
    if !emitted_self {
        if let Some(f) = sc_self.filter(|f| f.self_visible) {
            emit_node_self_content_primitives(inner, f, scene);
        }
    }
}

fn visit_direct_child(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    env: StackEnv,
    queues: &mut DirectStepQueues,
    scene: &mut PaintScene,
    emit_inflow: bool,
) {
    if env.scene_flags.any_top_layer && is_top_layer_node(inner, nid) {
        return;
    }
    if is_node_semantically_hidden(inner, nid) {
        return;
    }
    if crate::view_tree::paint_scene::retained_cache::subtree_culled_by_viewport(inner, nid, &env) {
        inner.dirty.record_culled_subtree();
        return;
    }
    let Some((is_contents, has_kids)) = inner.node(nid).map(|n| {
        (
            !n.is_anchor() && n.style.layout.display == DisplayMode::Contents,
            !n.children.is_empty(),
        )
    }) else {
        return;
    };
    if is_contents {
        if has_kids {
            let child_pass = if emit_inflow {
                DirectChildPass::InFlow { sc_self: None }
            } else {
                DirectChildPass::CollectHoistedOnly
            };
            emit_direct_children(inner, nid, env, child_pass, queues, scene);
        }
        return;
    }
    let Some(frame) = prepare_node_paint_frame(inner, nid, &env, false) else {
        return;
    };
    let Some(n) = inner.node(nid) else { return };
    if creates_stacking_context(
        n,
        &frame.effective_paint,
        StackingNodeRole::for_child(env.parent_is_flex_or_grid),
    ) {
        if n.style.layout.has_z_index && n.style.layout.z_index > 0 {
            queues.pos.push((nid, n.style.layout.z_index, env));
        } else {
            queues.zero_pos.push((nid, env, true));
        }
    } else if n.style.layout.position != PositionMode::Static {
        queues.zero_pos.push((nid, env, false));
        let next_env = next_env_for_frame(&frame, env).0;
        if frame.child_len > 0 {
            emit_direct_children(
                inner,
                nid,
                next_env,
                DirectChildPass::CollectHoistedOnly,
                queues,
                scene,
            );
        }
    } else {
        emit_direct_non_sc_subtree(inner, &frame, env, queues, scene, emit_inflow);
    }
}

fn emit_positioned_non_sc_direct(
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

fn next_env_for_frame(frame: &NodePaintFrame, env: StackEnv) -> DirectChildEnv {
    let (is_scroll, clips_self) = node_is_scroll_and_clip(&frame.layout);
    let next_scroll = if is_scroll {
        (
            frame.scroll.0 .0 + frame.scroll.1 .0,
            frame.scroll.0 .1 + frame.scroll.1 .1,
        )
    } else {
        frame.scroll.0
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
        Some(HoistedClipWrap {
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
        ..env
    };
    (child_env, local_clip, clip_bounds, is_scroll)
}

fn emit_direct_non_sc_subtree(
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

fn emit_direct_self_and_slot(
    inner: &mut ViewTreeInner,
    frame: &NodePaintFrame,
    env: &StackEnv,
    start_len: usize,
    (local_clip, is_scroll, leading_before): (bool, bool, bool),
    scene: &mut PaintScene,
) -> usize {
    if frame.self_visible {
        emit_node_self_box_primitives(frame, scene);
        if !leading_before {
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
        start_len,
        (local_clip.is_some(), is_scroll, leading_before),
        scene,
    );
    if let Some(lc) = local_clip {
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
            child_env.clip,
            local_clip,
            start_len,
            scene,
        );
    }
    let queues_clean = queues.zero_pos.len() == z0_before && queues.pos.len() == zp_before;
    if frame.child_len > 0
        && local_clip.is_none()
        && !is_scroll
        && !leading_before
        && queues_clean
        && inner.dirty.culled_subtrees_count() == culled_before
    {
        record_direct_container_slot(inner, frame, &env, (start_len, self_end_len), scene);
    }
    crate::view_tree::paint_scene::retained_cache::finish_subtree_capture(
        inner,
        &env,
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
