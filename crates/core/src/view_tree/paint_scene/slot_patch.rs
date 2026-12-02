//! `PaintSlot` incremental fast-patch table, scroll-shift safety eligibility, and slot patching.

use crate::scene::{DrawPrimitive, PaintScene};
use crate::view_tree::clip_shape::{ClipState, LocalClipLayer};
use crate::view_tree::paint::{
    emit_node_self_box_primitives, emit_node_self_content_primitives, emit_scrollbar_thumb,
    prepare_node_paint_frame, NodePaintFrame,
};
use crate::view_tree::paint_scene::damage_tracker::bounds_of_primitives_px;
use crate::view_tree::stacking::{creates_stacking_context, StackEnv};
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

    pub(crate) fn update_slot_bounds(&mut self, id: NodeId, new_bounds: DamageRect) {
        if let Some(slot) = self.slots.get_mut(&id) {
            slot.old_bounds_px = new_bounds;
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

    #[expect(
        clippy::too_many_arguments,
        reason = "Internal slot capture passes primitive slice and metrics directly"
    )]
    pub(crate) fn record_slot(
        &mut self,
        node_id: NodeId,
        start: usize,
        len: usize,
        env: StackEnv,
        is_sc: bool,
        slice: &[DrawPrimitive],
        scale: f32,
        vp: (u32, u32),
    ) {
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

    #[expect(
        clippy::too_many_arguments,
        reason = "Internal helper records rectangular scroll clip metadata directly"
    )]
    pub(crate) fn record_scroll_container(
        &mut self,
        node_id: NodeId,
        next_clip: ClipState,
        local_clip: Option<LocalClipLayer>,
        world_rect: LayoutRect,
        affine: Affine2,
        opacity: f32,
        (has_gradient, has_filter_or_blur, opaque_solid_bg): (bool, bool, bool),
        prim_range: (usize, usize),
        scrollbar_width: ScrollbarWidth,
        scale: f32,
        vp: (u32, u32),
    ) {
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
    inner.dirty.record_scroll_container(
        frame.node_id,
        (child_clip, local_clip),
        (
            frame.world_rect,
            frame.effective_transform,
            frame.effective_opacity,
        ),
        (has_grad, has_fb, opaque_solid_bg),
        (prim_start, prim_end),
        (
            frame.layout.scrollbar_width,
            inner.style.scale_factor(),
            (scene.width, scene.height),
        ),
    );
}

type StagedPatch = (NodeId, usize, usize, Vec<DrawPrimitive>, DamageRect);

fn commit_fast_patch_entries(
    inner: &mut ViewTreeInner,
    scene: &mut PaintScene,
    staged: Vec<StagedPatch>,
    scale: f32,
    (phys_w, phys_h): (u32, u32),
) {
    for (vid, start, len, patched, new_bounds) in staged {
        scene.primitives[start..start + len].clone_from_slice(&patched);
        inner.dirty.patch_slot_and_damage(
            vid,
            start,
            &patched,
            new_bounds,
            scale,
            (phys_w, phys_h),
        );
        if let Some(node) = inner.node_mut(vid) {
            node.set_subtree_paint_dirty(false);
        }
    }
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
    commit_fast_patch_entries(inner, scene, staged, scale, (phys_w, phys_h));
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
    let Some(frame) = prepare_node_paint_frame(
        inner,
        vid,
        slot.env.scroll,
        slot.env.clip,
        slot.env.affine,
        (slot.env.opacity, slot.env.inherited_color),
        false,
    ) else {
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
        false,
        false,
        slot.env.parent_is_flex_or_grid,
    );
    if now_sc != slot.is_sc {
        return false;
    }
    if frame.self_visible {
        emit_node_self_box_primitives(&frame, scratch);
        emit_node_self_content_primitives(inner, &frame, scratch);
    }
    if scratch.primitives.len() != slot.len {
        return false;
    }
    !scratch
        .primitives
        .iter()
        .any(|p| matches!(p, DrawPrimitive::PushLayer { .. } | DrawPrimitive::PopLayer))
}
