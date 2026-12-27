//! Container `self_only` fast-patch and `Aff(2)` subtree transform reprojection.

use super::{PaintSlot, ScrollContainerSlot, SlotPatchCommit};
use crate::scene::{DrawPrimitive, PaintScene};
use crate::view_tree::paint::{
    emit_node_self_box_primitives, emit_node_self_content_primitives, node_needs_group_opacity,
    prepare_node_paint_frame, NodePaintFrame,
};
use crate::view_tree::paint_scene::damage_tracker::bounds_of_primitives_px;
use crate::view_tree::style_bridge::perspective_geom::{
    compute_node_3d_mat, planar_has_perspective,
};
use crate::view_tree::style_bridge::stacking_env::{creates_stacking_context, StackingNodeRole};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_style::{Affine2, DamageRect};
use std::collections::HashMap;

pub(super) struct PreparedSlotPatch {
    pub(super) vid: NodeId,
    pub(super) old_start: usize,
    pub(super) old_patch_len: usize,
    pub(super) old_self_len: usize,
    pub(super) old_subtree_len: usize,
    pub(super) is_self_only: bool,
    pub(super) new_self_len: usize,
    pub(super) new_subtree_len: usize,
    pub(super) patched: Vec<DrawPrimitive>,
    pub(super) dirty_bounds: DamageRect,
    pub(super) new_self_bounds: DamageRect,
    pub(super) updated_affine: Option<Affine2>,
    pub(super) invalidated_child_span: Option<(usize, usize)>,
}

fn slice_has_no_layers(prims: &[DrawPrimitive]) -> bool {
    !prims
        .iter()
        .any(|p| matches!(p, DrawPrimitive::PushLayer { .. } | DrawPrimitive::PopLayer))
}

fn frame_allows_slot_patch(
    inner: &ViewTreeInner,
    vid: NodeId,
    frame: &NodePaintFrame,
    slot: &PaintSlot,
) -> bool {
    let Some(node) = inner.node(vid) else {
        return false;
    };
    let now_sc = creates_stacking_context(
        node,
        &frame.effective_paint,
        if node.parent.is_none() {
            StackingNodeRole::RootOrTopLayer
        } else {
            StackingNodeRole::for_child(slot.env.parent_is_flex_or_grid)
        },
    );
    if now_sc != slot.mode.is_sc()
        || node_needs_group_opacity(inner, frame)
        || !frame.effective_paint.filter.is_identity()
        || frame.effective_paint.clip_path.is_some()
        || !frame.effective_paint.standalone_transform.backface_visible
        || frame.effective_paint.standalone_transform.preserve_3d
        || planar_has_perspective(compute_node_3d_mat(
            slot.env.parent_3d,
            slot.env.affine,
            &frame.effective_paint,
            frame.world_rect,
        ))
    {
        return false;
    }
    if slot.mode.self_only() {
        frame.child_len > 0
            && (frame.effective_opacity - slot.base_opacity).abs() <= 1e-4
            && frame.next_inherited_text_color == slot.base_inherited_text_color
            && !frame.layout.clips_overflow()
            && !frame.layout.is_scroll_container()
    } else {
        frame.child_len == 0
    }
}

fn emit_self_into_scratch(
    inner: &mut ViewTreeInner,
    frame: &NodePaintFrame,
    slot: &PaintSlot,
    scratch: &mut PaintScene,
) -> bool {
    if frame.self_visible {
        emit_node_self_box_primitives(frame, scratch);
        if slot.mode.includes_content() {
            emit_node_self_content_primitives(inner, frame, scratch);
        }
    }
    slice_has_no_layers(&scratch.primitives)
}

fn reproject_primitive(
    prim: &DrawPrimitive,
    delta: Affine2,
    expected_clip: Option<krui_layout::LayoutRect>,
) -> Option<DrawPrimitive> {
    let mut cloned = prim.clone();
    match &mut cloned {
        DrawPrimitive::StyledBox {
            clip, transform, ..
        }
        | DrawPrimitive::TextGlyphs {
            clip, transform, ..
        }
        | DrawPrimitive::CanvasBatch {
            clip, transform, ..
        }
        | DrawPrimitive::Image {
            clip, transform, ..
        } => {
            if *clip != expected_clip {
                return None;
            }
            *transform = delta * *transform;
            Some(cloned)
        }
        DrawPrimitive::PushLayer { .. } | DrawPrimitive::PopLayer => None,
    }
}

#[derive(Clone, Copy)]
pub(super) struct PatchViewportPx {
    pub(super) scale: f32,
    pub(super) phys_w: u32,
    pub(super) phys_h: u32,
}

struct SlotPatchTarget<'a> {
    vid: NodeId,
    slot: &'a PaintSlot,
    frame: &'a NodePaintFrame,
    vp: PatchViewportPx,
}

pub(super) fn try_prepare_slot_patch(
    inner: &mut ViewTreeInner,
    scene: &PaintScene,
    vid: NodeId,
    slot: &PaintSlot,
    scratch: &mut PaintScene,
    vp: PatchViewportPx,
) -> Option<PreparedSlotPatch> {
    scratch.primitives.clear();
    let frame = prepare_node_paint_frame(inner, vid, &slot.env, false)?;
    if !frame_allows_slot_patch(inner, vid, &frame, slot) {
        return None;
    }
    let target = SlotPatchTarget {
        vid,
        slot,
        frame: &frame,
        vp,
    };
    if !slot.mode.self_only() || frame.effective_transform == slot.base_affine {
        return prepare_self_slot_patch(inner, scene, target, scratch);
    }
    prepare_aff2_subtree_patch(inner, scene, target, scratch)
}

fn prepare_self_slot_patch(
    inner: &mut ViewTreeInner,
    scene: &PaintScene,
    target: SlotPatchTarget<'_>,
    scratch: &mut PaintScene,
) -> Option<PreparedSlotPatch> {
    let SlotPatchTarget {
        vid,
        slot,
        frame,
        vp: PatchViewportPx {
            scale,
            phys_w,
            phys_h,
        },
    } = target;
    if slot.len == 0
        || slot.start + slot.len > scene.primitives.len()
        || !emit_self_into_scratch(inner, frame, slot, scratch)
    {
        return None;
    }
    let new_bounds = bounds_of_primitives_px(&scratch.primitives, scale, phys_w, phys_h);
    let dirty_bounds = union_non_empty(slot.old_bounds_px, new_bounds);
    let new_len = scratch.primitives.len();
    let (new_subtree_len, updated_affine) = if slot.mode.self_only() {
        (
            slot.subtree_len
                .saturating_add(new_len)
                .saturating_sub(slot.len),
            None,
        )
    } else {
        (new_len, Some(frame.effective_transform))
    };
    Some(PreparedSlotPatch {
        vid,
        old_start: slot.start,
        old_patch_len: slot.len,
        old_self_len: slot.len,
        old_subtree_len: slot.subtree_len,
        is_self_only: slot.mode.self_only(),
        new_self_len: new_len,
        new_subtree_len,
        patched: std::mem::take(&mut scratch.primitives),
        dirty_bounds,
        new_self_bounds: new_bounds,
        updated_affine,
        invalidated_child_span: None,
    })
}

fn prepare_aff2_subtree_patch(
    inner: &mut ViewTreeInner,
    scene: &PaintScene,
    target: SlotPatchTarget<'_>,
    scratch: &mut PaintScene,
) -> Option<PreparedSlotPatch> {
    let SlotPatchTarget {
        vid,
        slot,
        frame,
        vp: PatchViewportPx {
            scale,
            phys_w,
            phys_h,
        },
    } = target;
    if slot.subtree_len == 0
        || slot.subtree_len < slot.len
        || slot.start + slot.subtree_len > scene.primitives.len()
        || slot.env.parent_3d.is_some()
    {
        return None;
    }
    let delta = if frame.effective_transform.is_exact_translation()
        && slot.base_affine.is_exact_translation()
    {
        Affine2::translation(
            frame.effective_transform.tx - slot.base_affine.tx,
            frame.effective_transform.ty - slot.base_affine.ty,
        )
    } else {
        frame.effective_transform * slot.base_affine.inverse()?
    };
    if !emit_self_into_scratch(inner, frame, slot, scratch) {
        return None;
    }
    let new_self_len = scratch.primitives.len();
    let new_self_bounds = bounds_of_primitives_px(&scratch.primitives, scale, phys_w, phys_h);
    let child_begin = slot.start + slot.len;
    let child_end = slot.start + slot.subtree_len;
    for p in &scene.primitives[child_begin..child_end] {
        scratch
            .primitives
            .push(reproject_primitive(p, delta, slot.env.clip.rect)?);
    }
    let old_sub_bounds = bounds_of_primitives_px(
        &scene.primitives[slot.start..child_end],
        scale,
        phys_w,
        phys_h,
    );
    let new_sub_bounds = bounds_of_primitives_px(&scratch.primitives, scale, phys_w, phys_h);
    let total_len = scratch.primitives.len();
    Some(PreparedSlotPatch {
        vid,
        old_start: slot.start,
        old_patch_len: slot.subtree_len,
        old_self_len: slot.len,
        old_subtree_len: slot.subtree_len,
        is_self_only: false,
        new_self_len,
        new_subtree_len: total_len,
        patched: std::mem::take(&mut scratch.primitives),
        dirty_bounds: union_non_empty(old_sub_bounds, new_sub_bounds),
        new_self_bounds,
        updated_affine: Some(frame.effective_transform),
        invalidated_child_span: (child_end > child_begin).then_some((child_begin, child_end)),
    })
}

fn union_non_empty(a: DamageRect, b: DamageRect) -> DamageRect {
    if a.is_empty() {
        b
    } else if b.is_empty() {
        a
    } else {
        a.union(b)
    }
}

pub(super) fn commit_fast_patch_entries(
    inner: &mut ViewTreeInner,
    scene: &mut PaintScene,
    mut staged: Vec<PreparedSlotPatch>,
    scale: f32,
    (phys_w, phys_h): (u32, u32),
) -> bool {
    staged.sort_by_key(|entry| (entry.old_start, entry.old_patch_len));
    for pair in staged.windows(2) {
        if pair[0].old_start + pair[0].old_patch_len > pair[1].old_start {
            return false;
        }
    }
    let mut shift = 0_isize;
    let mut splices = Vec::new();
    let mut updated = Vec::with_capacity(staged.len());
    let mut meta = Vec::with_capacity(staged.len());
    for mut entry in staged {
        let cur_start = entry.old_start.saturating_add_signed(shift);
        let new_len = entry.patched.len();
        inner.dirty.splice_damage_snapshot_range(
            (cur_start, entry.old_patch_len),
            &entry.patched,
            scale,
            (phys_w, phys_h),
        );
        if new_len == entry.old_patch_len {
            scene.primitives[cur_start..cur_start + entry.old_patch_len]
                .swap_with_slice(&mut entry.patched);
        } else {
            scene
                .primitives
                .splice(cur_start..cur_start + entry.old_patch_len, entry.patched);
            shift += new_len as isize - entry.old_patch_len as isize;
            splices.push((entry.old_start, entry.old_patch_len, new_len));
        }
        meta.push((
            entry.old_start,
            entry.old_self_len,
            entry.old_subtree_len,
            entry.is_self_only,
        ));
        updated.push(SlotPatchCommit {
            vid: entry.vid,
            new_start: cur_start,
            new_len: entry.new_self_len,
            new_subtree_len: entry.new_subtree_len,
            new_bounds: entry.new_self_bounds,
            updated_affine: entry.updated_affine,
            invalidated_child_span: entry.invalidated_child_span,
        });
        if let Some(node) = inner.node_mut(entry.vid) {
            node.set_subtree_paint_dirty(false);
        }
        inner.dirty.remove_cached_node(entry.vid);
    }
    if !splices.is_empty() {
        for (commit, &(orig_start, orig_self_len, orig_subtree_len, is_self_only)) in
            updated.iter_mut().zip(meta.iter())
        {
            if is_self_only && commit.invalidated_child_span.is_none() {
                let mut child_delta = 0_isize;
                for &(s_start, s_old_len, s_new_len) in &splices {
                    if s_start >= orig_start + orig_self_len
                        && s_start + s_old_len <= orig_start + orig_subtree_len
                    {
                        child_delta += s_new_len as isize - s_old_len as isize;
                    }
                }
                commit.new_subtree_len = commit.new_subtree_len.saturating_add_signed(child_delta);
            }
        }
    }
    inner
        .dirty
        .commit_spliced_slots(&splices, &updated, scene, scale);
    true
}

pub(super) fn shift_paint_slots(
    slots: &mut HashMap<NodeId, PaintSlot>,
    splices: &[(usize, usize, usize)],
    updated: &[SlotPatchCommit],
) {
    for (slot_id, slot) in slots.iter_mut() {
        if updated.iter().any(|c| c.vid == *slot_id) {
            continue;
        }
        let mut start_shift = 0_isize;
        let mut subtree_shift = 0_isize;
        for &(old_start, old_len, new_len) in splices {
            let old_end = old_start + old_len;
            let delta = new_len as isize - old_len as isize;
            if old_end <= slot.start && (old_len > 0 || old_start < slot.start) {
                start_shift += delta;
            } else if slot.mode.self_only()
                && old_start >= slot.start + slot.len
                && old_end <= slot.start + slot.subtree_len
            {
                subtree_shift += delta;
            }
        }
        slot.start = slot.start.saturating_add_signed(start_shift);
        slot.subtree_len = slot.subtree_len.saturating_add_signed(subtree_shift);
    }
}

pub(super) fn shift_scroll_slots(
    scroll_slots: &mut HashMap<NodeId, ScrollContainerSlot>,
    splices: &[(usize, usize, usize)],
) {
    for sc_slot in scroll_slots.values_mut() {
        let mut start_shift = 0_isize;
        let mut end_shift = 0_isize;
        for &(old_start, old_len, new_len) in splices {
            let old_end = old_start + old_len;
            let delta = new_len as isize - old_len as isize;
            if old_end <= sc_slot.prim_start && (old_len > 0 || old_start < sc_slot.prim_start) {
                start_shift += delta;
                end_shift += delta;
            } else if old_start >= sc_slot.prim_start && old_end <= sc_slot.prim_end {
                end_shift += delta;
            }
        }
        sc_slot.prim_start = sc_slot.prim_start.saturating_add_signed(start_shift);
        sc_slot.prim_end = sc_slot.prim_end.saturating_add_signed(end_shift);
    }
}

#[cfg(test)]
mod tests {
    use crate::scene::{DrawPrimitive, PaintScene};
    use crate::view_tree::ViewTree;
    use krui_style::{Affine2, DamageTrackingMode, TransitionMask};

    #[test]
    fn container_hover_background_transition_hits_slot_fast_patch() {
        let mut tree = ViewTree::new();
        tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 32,
        });
        tree.add_author_stylesheet(
            r#"
            .btn {
                width: 140px; height: 40px;
                background-color: #203040;
                transition: background-color 200ms linear;
            }
            .btn:hover { background-color: #6080a0; }
            .lbl { width: 80px; height: 20px; color: #ffffff; }
            "#,
        );
        let root = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let btn = tree.create_element_node(
            Some(root),
            "button",
            None,
            None,
            crate::view_tree::ElementRoleFlags::BUTTON,
        );
        tree.set_element_classes(btn, &["btn"]);
        let lbl = tree.create_element_node(
            Some(btn),
            "span",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(lbl, &["lbl"]);
        tree.set_static_text(lbl, "Label");

        let mut scene = PaintScene::new(400, 300, krui_style::Color::WHITE);
        drop(tree.build_paint_scene_with_damage_into(400, 300, &mut scene));
        let base_patches = tree.perf_scene_stats().slot_fast_patches;
        assert!(tree.dispatch_pointer_move(40.0, 20.0));
        drop(tree.build_paint_scene_with_damage_into(400, 300, &mut scene));
        assert!(
            tree.active_transition_count() >= 1,
            "pointer hover over button must trigger background-color transition"
        );
        let after_hover = tree.perf_scene_stats().slot_fast_patches;
        assert!(
            after_hover > base_patches,
            "hover transition start must fast-patch container"
        );
        let _ = tree.tick_transitions(0.05);
        let (rebuilt, _) = tree.build_paint_scene_with_damage_into(400, 300, &mut scene);
        assert!(!rebuilt);
        assert!(tree.perf_scene_stats().slot_fast_patches > after_hover);
        let _ = TransitionMask::BG_COLOR;
    }

    fn prim_transform(p: &DrawPrimitive) -> Option<Affine2> {
        match p {
            DrawPrimitive::StyledBox { transform, .. }
            | DrawPrimitive::TextGlyphs { transform, .. }
            | DrawPrimitive::CanvasBatch { transform, .. }
            | DrawPrimitive::Image { transform, .. } => Some(*transform),
            DrawPrimitive::PushLayer { .. } | DrawPrimitive::PopLayer => None,
        }
    }

    #[test]
    fn aff2_container_transform_reprojection_matches_full_rebuild() {
        let setup_tree = || {
            let mut tree = ViewTree::new();
            tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
                split_area_ratio_x10: 15,
                max_rects_per_commit: 32,
            });
            tree.add_author_stylesheet(
                r#"
                .card {
                    width: 120px; height: 60px;
                    background-color: #102030;
                    transform: translate(0px, 0px) rotate(0deg) scale(1);
                    transition: transform 200ms linear;
                }
                .card.moved {
                    transform: translate(36px, 24px) rotate(22deg) scale(1.2);
                }
                .inner { width: 40px; height: 18px; background-color: #aabbcc; }
                "#,
            );
            let root = tree.create_element_node(
                None,
                "div",
                None,
                None,
                crate::view_tree::ElementRoleFlags::NONE,
            );
            let card = tree.create_element_node(
                Some(root),
                "div",
                None,
                None,
                crate::view_tree::ElementRoleFlags::NONE,
            );
            tree.set_element_classes(card, &["card"]);
            let inner_node = tree.create_element_node(
                Some(card),
                "div",
                None,
                None,
                crate::view_tree::ElementRoleFlags::NONE,
            );
            tree.set_element_classes(inner_node, &["inner"]);
            (tree, card)
        };

        let (mut tree, card) = setup_tree();
        let mut scene = PaintScene::new(400, 300, krui_style::Color::WHITE);
        drop(tree.build_paint_scene_with_damage_into(400, 300, &mut scene));
        tree.set_element_classes(card, &["card", "moved"]);
        drop(tree.build_paint_scene_with_damage_into(400, 300, &mut scene));
        let start_patches = tree.perf_scene_stats().slot_fast_patches;
        let _ = tree.tick_transitions(0.05);
        drop(tree.build_paint_scene_with_damage_into(400, 300, &mut scene));
        let _ = tree.tick_transitions(0.05);
        let (did_relayout, _) = tree.build_paint_scene_with_damage_into(400, 300, &mut scene);
        assert!(!did_relayout);
        assert!(
            tree.perf_scene_stats().slot_fast_patches > start_patches,
            "transform transition on SC container must use Aff(2) fast-patch"
        );

        let (mut oracle_tree, oracle_card) = setup_tree();
        oracle_tree.set_damage_tracking_mode(DamageTrackingMode::DirtyFlagOnly);
        let mut oracle = PaintScene::new(400, 300, krui_style::Color::WHITE);
        drop(oracle_tree.build_paint_scene_with_damage_into(400, 300, &mut oracle));
        oracle_tree.set_element_classes(oracle_card, &["card", "moved"]);
        drop(oracle_tree.build_paint_scene_with_damage_into(400, 300, &mut oracle));
        let _ = oracle_tree.tick_transitions(0.10);
        drop(oracle_tree.build_paint_scene_with_damage_into(400, 300, &mut oracle));

        assert_eq!(scene.primitives.len(), oracle.primitives.len());
        for (a, b) in scene.primitives.iter().zip(oracle.primitives.iter()) {
            let (Some(ta), Some(tb)) = (prim_transform(a), prim_transform(b)) else {
                continue;
            };
            assert!((ta.a - tb.a).abs() < 1e-3 && (ta.b - tb.b).abs() < 1e-3);
            assert!((ta.c - tb.c).abs() < 1e-3 && (ta.d - tb.d).abs() < 1e-3);
            assert!((ta.tx - tb.tx).abs() < 0.5 && (ta.ty - tb.ty).abs() < 0.5);
        }
    }

    #[test]
    fn culled_offscreen_child_in_identity_container_appears_after_transform_into_view() {
        let mut tree = ViewTree::new();
        tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 32,
        });
        tree.add_author_stylesheet(
            r#"
            .deck { position: relative; width: 400px; height: 200px; }
            .card {
                position: relative;
                width: 200px; height: 100px;
                background-color: #102030;
                transform: translate(0px, 0px);
            }
            .card.shifted { transform: translate(-250px, 0px); }
            .offscreen-child {
                position: absolute; left: 500px; top: 10px;
                width: 60px; height: 40px; background-color: #e05020;
            }
            "#,
        );
        let root = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(root, &["deck"]);
        let card = tree.create_element_node(
            Some(root),
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(card, &["card"]);
        let child = tree.create_element_node(
            Some(card),
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(child, &["offscreen-child"]);

        let mut scene = PaintScene::new(400, 300, krui_style::Color::WHITE);
        drop(tree.build_paint_scene_with_damage_into(400, 300, &mut scene));
        assert_eq!(scene.primitives.len(), 1);

        tree.set_element_classes(card, &["card", "shifted"]);
        drop(tree.build_paint_scene_with_damage_into(400, 300, &mut scene));
        assert_eq!(
            scene.primitives.len(),
            2,
            "offscreen culled child must be emitted once container translates it into viewport"
        );
    }

    #[test]
    fn backface_hidden_negative_scale_culls_instead_of_fast_patching() {
        let mut tree = ViewTree::new();
        tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 32,
        });
        tree.add_author_stylesheet(
            r#"
            .face {
                width: 100px; height: 60px;
                background-color: #306090;
                backface-visibility: hidden;
            }
            .face.flipped { transform: scale(-1, 1); }
            "#,
        );
        let root = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let face = tree.create_element_node(
            Some(root),
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(face, &["face"]);

        let mut scene = PaintScene::new(300, 200, krui_style::Color::WHITE);
        drop(tree.build_paint_scene_with_damage_into(300, 200, &mut scene));
        assert_eq!(scene.primitives.len(), 1);

        tree.set_element_classes(face, &["face", "flipped"]);
        drop(tree.build_paint_scene_with_damage_into(300, 200, &mut scene));
        assert!(
            scene.primitives.is_empty(),
            "backface-visibility: hidden element scaled negatively must cull cleanly"
        );
    }

    #[test]
    fn culled_offscreen_child_under_clean_panel_with_hostile_card_appears_after_transform_into_view(
    ) {
        let mut tree = ViewTree::new();
        tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 32,
        });
        tree.add_author_stylesheet(
            r#"
            .deck { position: relative; width: 400px; height: 200px; }
            .card {
                position: relative;
                width: 200px; height: 100px;
                background-color: #102030;
                transform: translate(0px, 0px);
            }
            .card.highlight { background-color: #204060; }
            .card.shifted { transform: translate(-250px, 0px); }
            .panel {
                position: relative;
                width: 180px; height: 80px;
                background-color: #183048;
            }
            .offscreen-child {
                position: absolute; left: 500px; top: 10px;
                width: 60px; height: 40px; background-color: #e05020;
            }
            "#,
        );
        let root = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(root, &["deck"]);
        let card = tree.create_element_node(
            Some(root),
            "button",
            None,
            None,
            crate::view_tree::ElementRoleFlags::BUTTON,
        );
        tree.set_element_classes(card, &["card"]);
        let panel = tree.create_element_node(
            Some(card),
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(panel, &["panel"]);
        let child = tree.create_element_node(
            Some(panel),
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(child, &["offscreen-child"]);

        let mut scene = PaintScene::new(400, 300, krui_style::Color::WHITE);
        drop(tree.build_paint_scene_with_damage_into(400, 300, &mut scene));
        assert_eq!(scene.primitives.len(), 2);

        assert!(tree.set_focus_to_node(card));
        tree.set_element_classes(card, &["card", "highlight"]);
        drop(tree.build_paint_scene_with_damage_into(400, 300, &mut scene));
        assert_eq!(scene.primitives.len(), 2);

        tree.set_element_classes(card, &["card", "highlight", "shifted"]);
        drop(tree.build_paint_scene_with_damage_into(400, 300, &mut scene));
        assert_eq!(
            scene.primitives.len(),
            3,
            "offscreen child under clean panel must not be dropped when hostile card pans into view"
        );
    }
}
