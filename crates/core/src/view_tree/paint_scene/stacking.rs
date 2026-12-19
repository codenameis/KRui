//! W3C CSS 2.2 Appendix E 7-step Stacking Context painting.
//! Reverse hit-testing lives in `stacking/hit.rs`; Top-Layer overlays in `stacking/toplayer.rs`;
//! deferred negative `z-index` collection in `stacking/defer.rs`; direct emission in `stacking/direct.rs`.

use super::paint_3d::{self, Sc3dEnter};
mod defer;
mod direct;
pub(super) mod hit;
mod toplayer;

pub(crate) use hit::hit_test_stacked_scene;
use toplayer::emit_top_layer_pass;
pub(crate) use toplayer::is_top_layer_node;

use crate::scene::{DrawPrimitive, PaintScene};
use crate::view_tree::clip_path_resolve::resolve_clip_path;
use crate::view_tree::clip_shape::{compute_child_clip_layer, ClipState, LocalClipLayer};
use crate::view_tree::node::ElementNode;
use crate::view_tree::paint::{
    emit_node_self_box_primitives, emit_node_self_content_primitives,
    node_has_indicator_or_replaced_content, prepare_node_paint_frame, NodePaintFrame,
};
use crate::view_tree::semantics::is_node_semantically_hidden;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::{
    Affine2, Color, CssFilterEffect, DisplayMode, Mat4, PaintStyle, PositionMode, Transform2D,
};

#[derive(Clone, Copy)]
pub(super) struct HoistedClipWrap {
    pub(super) bounds: LayoutRect,
    pub(super) outer_clip: ClipState,
    pub(super) local_clip: LocalClipLayer,
}

#[derive(Clone, Copy)]
pub(crate) struct SceneFastFlags {
    pub(crate) any_top_layer: bool,
    pub(crate) any_neg_z: bool,
}

impl SceneFastFlags {
    pub(crate) const ALL: Self = Self {
        any_top_layer: true,
        any_neg_z: true,
    };
}

#[derive(Clone, Copy)]
pub(crate) struct StackEnv {
    pub(super) scroll: (f32, f32),
    pub(super) clip: ClipState,
    pub(super) hoisted_clip: Option<HoistedClipWrap>,
    pub(super) affine: Affine2,
    pub(crate) opacity: f32,
    pub(super) inherited_color: Option<Color>,
    pub(crate) parent_is_flex_or_grid: bool,
    pub(super) scene_flags: SceneFastFlags,
    pub(super) parent_3d: Option<Mat4>,
}

impl StackEnv {
    pub(super) fn top_layer(scroll: (f32, f32), affine: Affine2) -> Self {
        Self {
            scroll,
            clip: ClipState::NONE,
            hoisted_clip: None,
            affine,
            opacity: 1.0,
            inherited_color: None,
            parent_is_flex_or_grid: false,
            scene_flags: SceneFastFlags::ALL,
            parent_3d: None,
        }
    }
}

pub(super) fn emit_with_hoisted_clip(
    wrap: Option<HoistedClipWrap>,
    scene: &mut PaintScene,
    emit: impl FnOnce(&mut PaintScene),
) {
    if let Some(w) = wrap {
        scene.primitives.push(DrawPrimitive::PushLayer {
            bounds: w.bounds,
            clip: w.outer_clip.rect,
            clip_radius: w.outer_clip.max_radius(),
            clip_radii: w.outer_clip.radii,
            local_clip: Some(w.local_clip),
            clip_path: None,
            perspective: None,
            opacity: 1.0,
            filter: CssFilterEffect::IDENTITY,
        });
        emit(scene);
        scene.primitives.push(DrawPrimitive::PopLayer);
    } else {
        emit(scene);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StackingNodeRole {
    RootOrTopLayer,
    FlexOrGridChild,
    NormalChild,
}

impl StackingNodeRole {
    pub(crate) const fn for_child(parent_is_flex_or_grid: bool) -> Self {
        if parent_is_flex_or_grid {
            Self::FlexOrGridChild
        } else {
            Self::NormalChild
        }
    }
}

pub(crate) fn creates_stacking_context(
    n: &ElementNode,
    eff_paint: &PaintStyle,
    role: StackingNodeRole,
) -> bool {
    let l = &n.style.layout;
    role == StackingNodeRole::RootOrTopLayer
        || matches!(l.position, PositionMode::Fixed | PositionMode::Sticky)
        || (l.position != PositionMode::Static && l.has_z_index)
        || (role == StackingNodeRole::FlexOrGridChild && l.has_z_index)
        || eff_paint.opacity < 0.999
        || eff_paint.has_non_identity_transform()
        || eff_paint.standalone_transform.perspective_px.is_some()
        || eff_paint.standalone_transform.preserve_3d
        || eff_paint.clip_path.is_some()
        || eff_paint.backdrop_blur_px > 0.0
        || !eff_paint.filter.is_identity()
}

pub(crate) fn is_flex_or_grid(d: DisplayMode) -> bool {
    matches!(
        d,
        DisplayMode::Flex | DisplayMode::InlineFlex | DisplayMode::Grid | DisplayMode::InlineGrid
    )
}

pub(super) fn node_is_scroll_and_clip(layout: &krui_style::LayoutStyle) -> (bool, bool) {
    (layout.is_scroll_container(), layout.clips_overflow())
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
        hoisted_clip: None,
        affine: Affine2::IDENTITY,
        opacity: 1.0,
        inherited_color: None,
        parent_is_flex_or_grid: false,
        scene_flags: flags,
        parent_3d: None,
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

fn sc_has_negative_z_descendant(inner: &ViewTreeInner, parent_id: NodeId, is_fg: bool) -> bool {
    if crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(inner, parent_id) {
        return false;
    }
    let len = inner.node(parent_id).map_or(0, |n| n.children.len());
    for i in 0..len {
        let Some(cid) = inner
            .node(parent_id)
            .and_then(|n| n.children.get(i).copied())
        else {
            break;
        };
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
        let stops_here = matches!(l.position, PositionMode::Fixed | PositionMode::Sticky)
            || (l.position != PositionMode::Static && l.has_z_index)
            || (is_fg && l.has_z_index)
            || n.style.paint.opacity < 0.999
            || n.style.paint.transform != Transform2D::IDENTITY
            || n.style.paint.backdrop_blur_px > 0.0
            || !n.style.paint.filter.is_identity();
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
    env: StackEnv,
    is_top_layer: bool,
    scene: &mut PaintScene,
) {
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
    let Sc3dEnter::Continue {
        child_3d,
        pushed_layer,
    } = paint_3d::enter_stacking_context_3d(inner, frame, env, resolved_clip_path, scene)
    else {
        return false;
    };
    if frame.self_visible {
        emit_node_self_box_primitives(frame, scene);
    }
    let self_end_len = scene.primitives.len();
    if frame.child_len == 0 {
        if frame.self_visible {
            emit_node_self_content_primitives(inner, frame, scene);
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
        let slot_eligible = emit_sc_clipped_body(inner, frame, env, child_3d, start_len, scene);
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
    let (has_text, _, _) = frame.flags;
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
    let child_env = StackEnv {
        scroll: next_scroll,
        clip: next_clip,
        hoisted_clip: None,
        affine: frame.effective_transform,
        opacity: frame.effective_opacity,
        inherited_color: frame.next_inherited_text_color,
        parent_is_flex_or_grid: is_flex_or_grid(frame.layout.display),
        scene_flags: env.scene_flags,
        parent_3d: child_3d,
    };
    let has_neg_z = env.scene_flags.any_neg_z
        && sc_has_negative_z_descendant(inner, frame.node_id, child_env.parent_is_flex_or_grid);
    if has_neg_z {
        defer::emit_sc_body_deferred(inner, frame, child_env, scene);
    } else {
        direct::emit_sc_body_direct(inner, frame, child_env, scene);
    }
    if local_clip.is_some() {
        scene.primitives.push(DrawPrimitive::PopLayer);
    }
    if is_scroll {
        crate::view_tree::paint_scene::slot_patch::record_scroll_slot_and_thumb(
            inner, frame, next_clip, local_clip, start_len, scene,
        );
    }
    !is_scroll && local_clip.is_none() && !has_neg_z
}
