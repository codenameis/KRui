//! `PaintSlot` incremental fast-patch table, scroll-shift safety eligibility, and slot patching.

use crate::scene::{DrawPrimitive, PaintScene};
use crate::view_tree::clip_shape::{ClipState, LocalClipLayer};
use crate::view_tree::paint::{
    emit_node_self_box_primitives, emit_node_self_content_primitives, emit_scrollbar_thumb,
    prepare_node_paint_frame, NodePaintFrame,
};
use crate::view_tree::paint_scene::damage_tracker::bounds_of_primitives_px;
use crate::view_tree::stacking::{creates_stacking_context, StackEnv, StackingNodeRole};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color, DamageRect, ScrollbarWidth};
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub(crate) struct PaintSlot {
    pub(crate) start: usize,
    pub(crate) len: usize,
    pub(crate) env: StackEnv,
    pub(crate) is_sc: bool,
    pub(crate) old_bounds_px: DamageRect,
}

#[derive(Clone, Copy)]
pub(crate) struct ScrollContainerSlot {
    pub(crate) clip_rect_px: DamageRect,
    pub(crate) scrollbar_strip_px: Option<DamageRect>,
    pub(crate) prim_start: usize,
    pub(crate) prim_end: usize,
    pub(crate) opaque_solid_bg: bool,
    pub(crate) eligible: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct PaintSlotRecord<'a> {
    pub(crate) node_id: NodeId,
    pub(crate) range: (usize, usize),
    pub(crate) env: StackEnv,
    pub(crate) is_sc: bool,
    pub(crate) slice: &'a [DrawPrimitive],
    pub(crate) scale: f32,
    pub(crate) viewport: (u32, u32),
}

#[derive(Clone, Copy)]
pub(crate) struct ScrollContainerRecord {
    pub(crate) node_id: NodeId,
    pub(crate) next_clip: ClipState,
    pub(crate) local_clip: Option<LocalClipLayer>,
    pub(crate) world_rect: LayoutRect,
    pub(crate) affine: Affine2,
    pub(crate) opacity: f32,
    pub(crate) flags: (bool, bool, bool),
    pub(crate) prim_range: (usize, usize),
    pub(crate) scrollbar_width: ScrollbarWidth,
    pub(crate) scale: f32,
    pub(crate) viewport: (u32, u32),
}

#[derive(Default)]
pub(crate) struct PaintSlotTable {
    slots: HashMap<NodeId, PaintSlot>,
    scroll_slots: HashMap<NodeId, ScrollContainerSlot>,
    last_sig: Option<(u32, u32, u32, Color, usize)>,
}

impl PaintSlotTable {
    pub(crate) fn clear(&mut self) {
        self.slots.clear();
        self.scroll_slots.clear();
        self.last_sig = None;
    }

    pub(crate) fn slot(&self, id: NodeId) -> Option<PaintSlot> {
        self.slots.get(&id).copied()
    }

    pub(crate) fn apply_splices(
        &mut self,
        splices: &[(usize, usize, usize)],
        updated: &[(NodeId, usize, usize, DamageRect)],
    ) {
        if !splices.is_empty() {
            for (slot_id, slot) in &mut self.slots {
                if updated.iter().any(|(vid, _, _, _)| vid == slot_id) {
                    continue;
                }
                let mut shift = 0_isize;
                for &(old_start, old_len, new_len) in splices {
                    let old_end = old_start + old_len;
                    if old_end <= slot.start && (old_len > 0 || old_start < slot.start) {
                        shift += new_len as isize - old_len as isize;
                    }
                }
                slot.start = slot.start.saturating_add_signed(shift);
            }
            for sc_slot in self.scroll_slots.values_mut() {
                let mut start_shift = 0_isize;
                let mut end_shift = 0_isize;
                for &(old_start, old_len, new_len) in splices {
                    let old_end = old_start + old_len;
                    let delta = new_len as isize - old_len as isize;
                    if old_end <= sc_slot.prim_start
                        && (old_len > 0 || old_start < sc_slot.prim_start)
                    {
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
        for &(vid, new_start, new_len, new_bounds) in updated {
            if let Some(slot) = self.slots.get_mut(&vid) {
                slot.start = new_start;
                slot.len = new_len;
                slot.old_bounds_px = new_bounds;
            }
        }
    }

    pub(crate) fn scroll_slot(&self, id: NodeId) -> Option<&ScrollContainerSlot> {
        self.scroll_slots.get(&id)
    }

    pub(crate) fn matches_scene(&self, vw: u32, vh: u32, scale: f32, scene: &PaintScene) -> bool {
        self.last_sig
            == Some((
                vw,
                vh,
                scale.to_bits(),
                scene.clear_color,
                scene.primitives.len(),
            ))
            && scene.width == vw
            && scene.height == vh
    }

    pub(crate) fn set_scene_sig(&mut self, vw: u32, vh: u32, scale: f32, scene: &PaintScene) {
        self.last_sig = Some((
            vw,
            vh,
            scale.to_bits(),
            scene.clear_color,
            scene.primitives.len(),
        ));
    }

    pub(crate) fn record_slot(&mut self, rec: PaintSlotRecord<'_>) {
        let PaintSlotRecord {
            node_id,
            range: (start, len),
            env,
            is_sc,
            slice,
            scale,
            viewport: vp,
        } = rec;
        let s = scale.clamp(1.0, 4.0);
        let phys_w = ((vp.0 as f32 * s).round() as u32).max(1);
        let phys_h = ((vp.1 as f32 * s).round() as u32).max(1);
        let old_bounds_px = bounds_of_primitives_px(slice, s, phys_w, phys_h);
        self.slots.insert(
            node_id,
            PaintSlot {
                start,
                len,
                env,
                is_sc,
                old_bounds_px,
            },
        );
    }

    pub(crate) fn record_scroll_container(&mut self, rec: ScrollContainerRecord) {
        let ScrollContainerRecord {
            node_id,
            next_clip,
            local_clip,
            world_rect,
            affine,
            opacity,
            flags: (has_gradient, has_filter_or_blur, opaque_solid_bg),
            prim_range,
            scrollbar_width,
            scale,
            viewport: vp,
        } = rec;
        let s = scale.clamp(1.0, 4.0);
        let phys_w = ((vp.0 as f32 * s).round() as u32).max(1);
        let phys_h = ((vp.1 as f32 * s).round() as u32).max(1);
        let vp_rect = LayoutRect {
            x: 0.0,
            y: 0.0,
            width: vp.0 as f32,
            height: vp.1 as f32,
        };
        let rect = next_clip.rect.unwrap_or(vp_rect);
        let cl = crate::view_tree::paint::intersect_rects(rect, vp_rect);
        let x0 = ((cl.x * s).round().max(0.0) as u32).min(phys_w);
        let y0 = ((cl.y * s).round().max(0.0) as u32).min(phys_h);
        let x1 = (((cl.x + cl.width) * s).round().max(0.0) as u32).min(phys_w);
        let y1 = (((cl.y + cl.height) * s).round().max(0.0) as u32).min(phys_h);
        let clip_rect_px = DamageRect::new(x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0));
        let eligible = local_clip.is_none()
            && next_clip.radii == [0.0; 4]
            && affine == Affine2::IDENTITY
            && opacity >= 0.999
            && !has_gradient
            && !has_filter_or_blur
            && !clip_rect_px.is_empty();
        let scrollbar_strip_px =
            if scrollbar_width == ScrollbarWidth::None || clip_rect_px.is_empty() {
                None
            } else {
                let sw = ((16.0 * s).ceil() as u32).min(clip_rect_px.width);
                let wr_right = (((world_rect.x + world_rect.width) * s).ceil() as u32).min(phys_w);
                let wr_left = wr_right.saturating_sub(sw);
                let sb_y0 = ((world_rect.y * s).floor().max(0.0) as u32).min(phys_h);
                let sb_y1 =
                    (((world_rect.y + world_rect.height) * s).ceil().max(0.0) as u32).min(phys_h);
                Some(DamageRect::new(
                    wr_left,
                    sb_y0,
                    wr_right.saturating_sub(wr_left),
                    sb_y1.saturating_sub(sb_y0),
                ))
            };
        self.scroll_slots.insert(
            node_id,
            ScrollContainerSlot {
                clip_rect_px,
                scrollbar_strip_px,
                prim_start: prim_range.0,
                prim_end: prim_range.1,
                opaque_solid_bg,
                eligible,
            },
        );
    }
}

pub(crate) fn record_scroll_slot_and_thumb(
    inner: &mut ViewTreeInner,
    frame: &NodePaintFrame,
    child_clip: ClipState,
    local_clip: Option<LocalClipLayer>,
    prim_start: usize,
    scene: &mut PaintScene,
) {
    emit_scrollbar_thumb(
        scene,
        frame.world_rect,
        frame.scroll.1 .1,
        frame.scroll.2,
        frame.clip,
        frame.effective_transform,
        frame.effective_opacity,
        frame.layout.scrollbar_width,
        frame.effective_paint.scrollbar_color,
    );
    let prim_end = scene.primitives.len();
    let p = &frame.effective_paint;
    let has_grad = p.background_gradient.is_some()
        || p.radial_gradient.is_some()
        || p.conic_gradient.is_some();
    let has_fb = p.backdrop_blur_px > 0.0 || !p.filter.is_identity();
    let opaque_solid_bg = p.background_color.a == 255
        && frame.effective_opacity >= 0.999
        && !has_grad
        && !has_fb
        && p.border_radius <= 0.0
        && p.corner_radii == krui_style::CornerRadii::ZERO
        && p.border_width <= 0.0
        && p.box_shadow.is_none()
        && p.secondary_shadow.is_none()
        && p.shadow_stack.is_empty();
    inner.dirty.record_scroll_container(ScrollContainerRecord {
        node_id: frame.node_id,
        next_clip: child_clip,
        local_clip,
        world_rect: frame.world_rect,
        affine: frame.effective_transform,
        opacity: frame.effective_opacity,
        flags: (has_grad, has_fb, opaque_solid_bg),
        prim_range: (prim_start, prim_end),
        scrollbar_width: frame.layout.scrollbar_width,
        scale: inner.style.scale_factor(),
        viewport: (scene.width, scene.height),
    });
}

type StagedPatch = (NodeId, usize, usize, Vec<DrawPrimitive>, DamageRect);

fn commit_fast_patch_entries(
    inner: &mut ViewTreeInner,
    scene: &mut PaintScene,
    mut staged: Vec<StagedPatch>,
    scale: f32,
    (phys_w, phys_h): (u32, u32),
) -> bool {
    staged.sort_by_key(|entry| (entry.1, entry.2));
    for pair in staged.windows(2) {
        let (_, s0, l0, _, _) = &pair[0];
        let (_, s1, _, _, _) = &pair[1];
        if s0 + l0 > *s1 {
            return false;
        }
    }
    let mut shift = 0_isize;
    let mut splices = Vec::new();
    let mut updated = Vec::with_capacity(staged.len());
    for (vid, old_start, old_len, patched, new_bounds) in staged {
        let cur_start = old_start.saturating_add_signed(shift);
        let new_len = patched.len();
        if new_len == old_len {
            scene.primitives[cur_start..cur_start + old_len].clone_from_slice(&patched);
        } else {
            scene
                .primitives
                .splice(cur_start..cur_start + old_len, patched.iter().cloned());
            shift += new_len as isize - old_len as isize;
            splices.push((old_start, old_len, new_len));
        }
        inner.dirty.splice_damage_snapshot_range(
            (cur_start, old_len),
            &patched,
            scale,
            (phys_w, phys_h),
        );
        updated.push((vid, cur_start, new_len, new_bounds));
        if let Some(node) = inner.node_mut(vid) {
            node.set_subtree_paint_dirty(false);
        }
    }
    inner
        .dirty
        .commit_spliced_slots(&splices, &updated, scene, scale);
    true
}

pub(super) fn try_fast_patch_nodes(
    inner: &mut ViewTreeInner,
    scene: &mut PaintScene,
    scale: f32,
    phys_w: u32,
    phys_h: u32,
) -> Option<Vec<DamageRect>> {
    let nodes = inner.dirty.take_dirty_paint_only_nodes();
    if nodes.is_empty() {
        inner.dirty.restore_dirty_paint_only_nodes(nodes);
        return None;
    }
    let mut staged: Vec<StagedPatch> = Vec::with_capacity(nodes.len());
    let mut dirty_rects: Vec<DamageRect> = Vec::with_capacity(nodes.len());
    let mut scratch = inner
        .dirty
        .take_scratch_scene(scene.width, scene.height, scene.clear_color);
    scratch.width = scene.width;
    scratch.height = scene.height;
    scratch.clear_color = scene.clear_color;
    scratch.scale_factor = scene.scale_factor;

    let mut ok = true;
    for &vid in &nodes {
        let Some(slot) = inner.dirty.paint_slot(vid) else {
            ok = false;
            break;
        };
        if slot.start + slot.len > scene.primitives.len() {
            ok = false;
            break;
        }
        if !matches_fast_patch_candidate(inner, vid, &slot, &mut scratch) {
            ok = false;
            break;
        }
        let new_bounds = bounds_of_primitives_px(&scratch.primitives, scale, phys_w, phys_h);
        let rect = if slot.old_bounds_px.is_empty() {
            new_bounds
        } else if new_bounds.is_empty() {
            slot.old_bounds_px
        } else {
            slot.old_bounds_px.union(new_bounds)
        };
        if !rect.is_empty() {
            dirty_rects.push(rect);
        }
        staged.push((
            vid,
            slot.start,
            slot.len,
            scratch.primitives.clone(),
            new_bounds,
        ));
    }
    inner.dirty.restore_scratch_scene(scratch);
    inner.dirty.restore_dirty_paint_only_nodes(nodes);
    if !ok {
        return None;
    }
    if !commit_fast_patch_entries(inner, scene, staged, scale, (phys_w, phys_h)) {
        return None;
    }
    crate::view_tree::paint_scene::damage_tracker::merge_damage_rects(&mut dirty_rects, 32);
    Some(dirty_rects)
}

fn matches_fast_patch_candidate(
    inner: &mut ViewTreeInner,
    vid: NodeId,
    slot: &PaintSlot,
    scratch: &mut PaintScene,
) -> bool {
    scratch.primitives.clear();
    let Some(frame) = prepare_node_paint_frame(inner, vid, &slot.env, false) else {
        return false;
    };
    if frame.child_len > 0 {
        return false;
    }
    let Some(node) = inner.node(vid) else {
        return false;
    };
    let now_sc = creates_stacking_context(
        node,
        &node.style.paint,
        StackingNodeRole::for_child(slot.env.parent_is_flex_or_grid),
    );
    if now_sc != slot.is_sc {
        return false;
    }
    if frame.self_visible {
        emit_node_self_box_primitives(&frame, scratch);
        emit_node_self_content_primitives(inner, &frame, scratch);
    }
    !scratch
        .primitives
        .iter()
        .any(|p| matches!(p, DrawPrimitive::PushLayer { .. } | DrawPrimitive::PopLayer))
}

#[cfg(test)]
mod tests {
    use crate::scene::PaintScene;
    use crate::view_tree::ViewTree;
    use krui_style::{Color, CompiledStyle, DamageTrackingMode, Dimension};

    fn make_input_style() -> CompiledStyle {
        let mut s = CompiledStyle::default();
        s.layout.width = Dimension::Px(180.0);
        s.layout.height = Dimension::Px(32.0);
        s.paint.background_color = Color::WHITE;
        s.paint.text_color = Color::BLACK;
        s
    }

    #[test]
    fn variable_length_fast_patch_handles_typing_ime_and_caret_blink() {
        let mut tree = ViewTree::new();
        tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 32,
        });
        let root = tree.create_compiled_node(
            None,
            "div",
            None,
            None,
            CompiledStyle::default(),
            false,
            false,
            false,
            false,
        );
        let inp = tree.create_compiled_node(
            Some(root),
            "input",
            None,
            None,
            make_input_style(),
            false,
            true,
            false,
            false,
        );
        let sibling = tree.create_compiled_node(
            Some(root),
            "div",
            None,
            None,
            make_input_style(),
            false,
            false,
            false,
            false,
        );
        let mut scene = PaintScene::new(400, 200, Color::TRANSPARENT);
        let _ = tree.build_paint_scene_with_damage_into(400, 200, &mut scene);
        assert!(tree.set_focus_to_node(inp));
        let _ = tree.build_paint_scene_with_damage_into(400, 200, &mut scene);
        tree.reset_perf_scene_stats();

        assert!(tree.ime_preedit("한", Some((0, 3))));
        let (relayout1, _) = tree.build_paint_scene_with_damage_into(400, 200, &mut scene);
        assert!(!relayout1);
        assert!(tree.perf_scene_stats().slot_fast_patches >= 1);

        let _ = tree.set_caret_visible(false);
        let (relayout2, _) = tree.build_paint_scene_with_damage_into(400, 200, &mut scene);
        assert!(!relayout2);
        assert!(tree.perf_scene_stats().slot_fast_patches >= 2);

        assert!(tree.ime_commit("한"));
        let _ = tree.build_paint_scene_with_damage_into(400, 200, &mut scene);
        let before_sib = tree.perf_scene_stats().slot_fast_patches;
        {
            let mut inner = tree.inner.borrow_mut();
            if let Some(n) = inner.node_mut(sibling) {
                std::rc::Rc::make_mut(&mut n.style).paint.background_color = Color {
                    r: 12,
                    g: 34,
                    b: 56,
                    a: 255,
                };
            }
            inner.mark_node_paint_only_dirty(sibling);
        }
        let _ = tree.build_paint_scene_with_damage_into(400, 200, &mut scene);
        assert!(tree.perf_scene_stats().slot_fast_patches > before_sib);
    }
}
