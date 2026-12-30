//! W3C CSS 2.2 Appendix E 7-step Stacking Context painting.
//! Reverse hit-testing lives in `stacking/hit.rs`; Top-Layer overlays in `stacking/toplayer.rs`;
//! deferred negative `z-index` collection in `stacking/defer.rs`; direct emission in `stacking/direct.rs`.

use super::paint_3d::{self, Sc3dEnter};
mod defer;
mod direct;
mod toplayer;

pub(crate) use crate::view_tree::style_bridge::stacking_env::{
    HoistedClipStack, HoistedClipWrap, SceneFastFlags, StackEnv, StackingNodeRole,
    creates_stacking_context, is_flex_or_grid, is_top_layer_node, node_is_scroll_and_clip,
};
use toplayer::emit_top_layer_pass;

use crate::view_tree::clip_path_resolve::resolve_clip_path;
use crate::view_tree::clip_shape::{ClipLayerMode, ClipState, compute_child_clip_layer};
use crate::view_tree::paint::{
    NodePaintFrame, emit_node_self_box_primitives, emit_node_self_content_primitives,
    node_has_indicator_or_replaced_content, prepare_node_paint_frame,
};
use crate::view_tree::semantics::is_node_semantically_hidden;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_scene::{DrawPrimitive, PaintScene};
use krui_style::{Affine2, DisplayMode, Mat4, PositionMode};

pub(super) fn emit_with_hoisted_clip(
    stack: HoistedClipStack,
    scene: &mut PaintScene,
    emit: impl FnOnce(&mut PaintScene),
) {
    let mut pushed = 0_usize;
    for w in stack.iter_outer_to_inner() {
        let clip_arc = scene.intern_clip(w.outer_clip.rect, w.outer_clip.radii);
        let push_idx = scene.primitives.len();
        scene.primitives.push(DrawPrimitive::PushLayer {
            bounds: w.bounds,
            clip: clip_arc,
            opacity: 1.0,
            extras: Some(std::sync::Arc::new(krui_scene::LayerExtras {
                local_clip: Some(w.local_clip),
                ..krui_scene::LayerExtras::default()
            })),
        });
        if let Some(lid) = w.owner_layer {
            if scene.prim_layer_ids.len() <= push_idx {
                scene.prim_layer_ids.resize(push_idx + 1, None);
            }
            scene.prim_layer_ids[push_idx] = Some(lid);
        }
        pushed += 1;
    }
    emit(scene);
    for _ in 0..pushed {
        scene.primitives.push(DrawPrimitive::PopLayer);
    }
}

fn scan_scene_fast_flags(inner: &ViewTreeInner) -> SceneFastFlags {
    SceneFastFlags {
        any_top_layer: !inner.dom.open_popovers().is_empty() || inner.dirty.has_live_dialogs(),
        any_neg_z: inner.dirty.has_live_neg_z(),
    }
}

/// Emits all document nodes and Top-Layer overlays into `scene` in W3C CSS stacking order.
pub(crate) fn emit_stacked_paint_scene(
    inner: &mut ViewTreeInner,
    viewport: (u32, u32),
    scene: &mut PaintScene,
) {
    let flags = scan_scene_fast_flags(inner);
    let root_env = StackEnv {
        scroll: (0.0, 0.0),
        clip: ClipState::NONE,
        hoisted_clip: HoistedClipStack::EMPTY,
        affine: Affine2::IDENTITY,
        hit_non_scroll_affine: Affine2::IDENTITY,
        hit_non_scroll_parent_3d: None,
        opacity: 1.0,
        inherited_color: None,
        parent_is_flex_or_grid: false,
        scene_flags: flags,
        parent_3d: None,
        in_layer_or_perspective: false,
        compositor_layer: None,
        non_scroll_compositor_layer: None,
    };
    let root_len = inner.dom.roots().len();
    for i in 0..root_len {
        let Some(&root_id) = inner.dom.roots().get(i) else {
            break;
        };
        if !flags.any_top_layer || !is_top_layer_node(inner, root_id) {
            emit_stacking_context(inner, root_id, root_env, false, scene);
        }
    }
    if flags.any_top_layer {
        emit_top_layer_pass(inner, viewport, scene);
    }
}

pub(super) fn apply_fixed_compositor_env(env: &mut StackEnv) {
    env.compositor_layer = match env.non_scroll_compositor_layer {
        Some(lid) => Some(lid.with_fixed_no_scroll()),
        None if env.compositor_layer.is_some() => Some(krui_scene::LayerId::FIXED_UNANIMATED),
        None => None,
    };
    env.non_scroll_compositor_layer = env.compositor_layer;
    env.hoisted_clip = HoistedClipStack::EMPTY;
    env.parent_3d = None;
}

fn sc_has_negative_z_descendant(inner: &ViewTreeInner, parent_id: NodeId, is_fg: bool) -> bool {
    if crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(inner, parent_id) {
        return false;
    }
    let Some(parent) = inner.node(parent_id) else {
        return false;
    };
    for &cid in &parent.children {
        if is_top_layer_node(inner, cid) || is_node_semantically_hidden(inner, cid) {
            continue;
        }
        let Some(n) = inner.node(cid) else { continue };
        if n.is_anchor() || n.style.layout.display == DisplayMode::Contents {
            if sc_has_negative_z_descendant(inner, cid, is_fg) {
                return true;
            }
            continue;
        }
        if n.style.layout.display == DisplayMode::None {
            continue;
        }
        let l = &n.style.layout;
        if l.has_z_index && l.z_index < 0 && (l.position != PositionMode::Static || is_fg) {
            return true;
        }
        let eff_paint = inner.active_transition_paint(cid, n.style.paint);
        let stops_here = matches!(l.position, PositionMode::Fixed | PositionMode::Sticky)
            || inner.dirty.has_compositor_opacity_for(cid)
            || creates_stacking_context(n, &eff_paint, StackingNodeRole::for_child(is_fg));
        if !stops_here
            && !n.children.is_empty()
            && !crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(inner, cid)
            && sc_has_negative_z_descendant(inner, cid, is_flex_or_grid(l.display))
        {
            return true;
        }
    }
    false
}

pub(super) fn emit_stacking_context(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    mut env: StackEnv,
    is_top_layer: bool,
    scene: &mut PaintScene,
) {
    if !is_top_layer
        && inner
            .node(node_id)
            .is_some_and(|n| n.style.layout.position == PositionMode::Fixed)
    {
        apply_fixed_compositor_env(&mut env);
    }
    if !is_top_layer && env.scene_flags.any_top_layer && is_top_layer_node(inner, node_id) {
        return;
    }
    if !is_top_layer
        && crate::view_tree::paint_scene::retained_cache::subtree_culled_by_viewport(
            inner, node_id, &env,
        )
    {
        inner.dirty.record_culled_subtree();
        return;
    }
    if !is_top_layer
        && crate::view_tree::paint_scene::retained_cache::try_replay_cached_subtree(
            inner, node_id, &env, true, scene,
        )
    {
        return;
    }
    let start_len = scene.primitives.len();
    let track_cache = !is_top_layer && !inner.dom.roots().contains(&node_id);
    if track_cache {
        let reusable =
            !crate::view_tree::paint_scene::retained_cache::node_is_cache_hostile(inner, node_id);
        inner.dirty.push_capture_scope(reusable);
    }
    let culled_before = inner.dirty.culled_subtrees_count();
    let Some(mut frame) = prepare_node_paint_frame(inner, node_id, &env, is_top_layer) else {
        if track_cache {
            let _ = inner.dirty.pop_capture_scope();
            inner.dirty.remove_cached_node(node_id);
        }
        return;
    };
    if !emit_sc_prepared_body(inner, &mut frame, env, is_top_layer, start_len, scene) {
        if track_cache {
            let _ = inner.dirty.pop_capture_scope();
            inner.dirty.remove_cached_node(node_id);
        }
        return;
    }
    inner
        .dirty
        .tag_compositor_self_range(node_id, start_len, scene);
    inner
        .dirty
        .tag_compositor_layer_range(env.compositor_layer, start_len, scene);
    if track_cache {
        crate::view_tree::paint_scene::retained_cache::finish_subtree_capture(
            inner,
            &env,
            crate::view_tree::paint_scene::retained_cache::SubtreeCaptureSpan {
                node_id,
                kind:
                    crate::view_tree::paint_scene::retained_cache::CaptureEntryKind::StackingContext,
                start_len,
                queues_clean: true,
                allow_scroll_relocate: inner.dirty.culled_subtrees_count() == culled_before,
            },
            scene,
        );
    }
}

fn emit_sc_prepared_body(
    inner: &mut ViewTreeInner,
    frame: &mut NodePaintFrame,
    env: StackEnv,
    is_top_layer: bool,
    start_len: usize,
    scene: &mut PaintScene,
) -> bool {
    let resolved_clip_path = frame
        .effective_paint
        .clip_path
        .map(|cp| resolve_clip_path(cp, frame.world_rect, frame.effective_transform));
    let pre_3d_affine = frame.effective_transform;
    let Sc3dEnter::Continue {
        child_3d,
        pushed_layer,
        is_projected,
    } = paint_3d::enter_stacking_context_3d(
        inner,
        frame,
        env,
        resolved_clip_path,
        emit_stacking_context,
        scene,
    )
    else {
        return false;
    };
    let compositor_base_affine = if is_projected {
        pre_3d_affine
    } else {
        frame.effective_transform
    };
    inner.dirty.record_compositor_base_affine(
        frame.node_id,
        compositor_base_affine,
        frame.scroll.inherited,
    );
    if frame.self_visible {
        emit_node_self_box_primitives(frame, scene);
    }
    let self_end_len = scene.primitives.len();
    if frame.child_len == 0 {
        if frame.self_visible {
            let c_start = scene.primitives.len();
            emit_node_self_content_primitives(inner, frame, scene);
            inner
                .dirty
                .tag_compositor_scroll_range(frame.node_id, c_start, scene);
        }
        if !is_top_layer && !pushed_layer {
            let end_len = scene.primitives.len();
            crate::view_tree::paint_scene::retained_cache::record_node_slot_if_active(
                inner,
                frame,
                &env,
                crate::view_tree::paint_scene::retained_cache::NodeSlotSpan {
                    start_len,
                    self_end_len: end_len,
                    end_len,
                    is_sc: true,
                    self_includes_content: true,
                },
                scene,
            );
        }
    } else {
        let culled_before = inner.dirty.culled_subtrees_count();
        let slot_eligible = {
            let mut body_env = env;
            body_env.in_layer_or_perspective |= pushed_layer;
            emit_sc_clipped_body(inner, frame, body_env, child_3d, start_len, scene)
        };
        if !is_top_layer
            && !pushed_layer
            && slot_eligible
            && inner.dirty.culled_subtrees_count() == culled_before
            && !crate::view_tree::semantics::is_node_semantically_hidden(inner, frame.node_id)
            && !sc_container_has_own_content(inner, frame)
        {
            crate::view_tree::paint_scene::retained_cache::record_node_slot_if_active(
                inner,
                frame,
                &env,
                crate::view_tree::paint_scene::retained_cache::NodeSlotSpan {
                    start_len,
                    self_end_len,
                    end_len: scene.primitives.len(),
                    is_sc: true,
                    self_includes_content: false,
                },
                scene,
            );
        }
    }
    if pushed_layer {
        scene.primitives.push(DrawPrimitive::PopLayer);
    }
    true
}

fn sc_container_has_own_content(inner: &ViewTreeInner, frame: &NodePaintFrame) -> bool {
    let leading_before = inner
        .node(frame.node_id)
        .and_then(|n| n.children.first().copied())
        .is_some_and(|c| crate::view_tree::pointer_vars::is_pseudo_before_node(inner, c));
    let has_text = frame.flags.has_text();
    leading_before || has_text || node_has_indicator_or_replaced_content(inner, frame)
}

fn emit_sc_clipped_body(
    inner: &mut ViewTreeInner,
    frame: &mut NodePaintFrame,
    env: StackEnv,
    child_3d: Option<Mat4>,
    start_len: usize,
    scene: &mut PaintScene,
) -> bool {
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
    let has_fixed_or_tl = frame.child_len > 0
        && inner
            .node(frame.node_id)
            .is_some_and(crate::view_tree::node::ElementNode::has_fixed_or_top_layer_descendant);
    let clip_owner_layer = if inner.dirty.has_compositor_non_scroll_for(frame.node_id) {
        Some(krui_scene::LayerId(frame.node_id.index))
    } else {
        env.compositor_layer
    };
    let sc_inflow_clip = local_clip
        .filter(|_| has_fixed_or_tl)
        .map(|lc| HoistedClipWrap {
            bounds: clip_bounds.unwrap_or(frame.draw_rect),
            outer_clip: frame.clip,
            local_clip: lc,
            owner_layer: clip_owner_layer,
        });
    if sc_inflow_clip.is_none()
        && let Some(lc) = local_clip
    {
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
    let child_hoisted_clip = sc_inflow_clip.map_or(HoistedClipStack::EMPTY, |w| {
        HoistedClipStack::EMPTY.with_pushed(w)
    });
    let child_env = StackEnv {
        scroll: next_scroll,
        clip: next_clip,
        hoisted_clip: child_hoisted_clip,
        affine: frame.effective_transform,
        hit_non_scroll_affine: Affine2::IDENTITY,
        hit_non_scroll_parent_3d: None,
        opacity: frame.effective_opacity,
        inherited_color: frame.next_inherited_text_color,
        parent_is_flex_or_grid: is_flex_or_grid(frame.layout.display),
        scene_flags: env.scene_flags,
        parent_3d: child_3d,
        in_layer_or_perspective: env.in_layer_or_perspective
            || local_clip.is_some()
            || (frame.effective_paint.filter.blur_px.is_finite()
                && frame.effective_paint.filter.blur_px > 0.0)
            || frame
                .effective_paint
                .standalone_transform
                .perspective_px
                .is_some(),
        compositor_layer,
        non_scroll_compositor_layer: next_non_scroll,
    };
    let has_neg_z = env.scene_flags.any_neg_z
        && sc_has_negative_z_descendant(inner, frame.node_id, child_env.parent_is_flex_or_grid);
    if has_neg_z {
        defer::emit_sc_body_deferred(inner, frame, child_env, sc_inflow_clip, scene);
    } else {
        direct::emit_sc_body_direct(inner, frame, child_env, sc_inflow_clip, scene);
    }
    if sc_inflow_clip.is_none() && local_clip.is_some() {
        scene.primitives.push(DrawPrimitive::PopLayer);
    }
    if is_scroll {
        crate::view_tree::paint_scene::slot_patch::record_scroll_slot_and_thumb(
            inner,
            frame,
            crate::view_tree::paint_scene::slot_patch::ScrollSlotCapture {
                child_clip: next_clip,
                local_clip,
                prim_start: start_len,
                in_layer_or_perspective: env.in_layer_or_perspective || env.parent_3d.is_some(),
            },
            scene,
        );
    }
    !is_scroll && local_clip.is_none() && !has_neg_z
}
