//! `PaintSlot` incremental fast-patch table, scroll-shift safety eligibility, and slot patching.

use crate::scene::{DrawPrimitive, PaintScene, ScrollShiftHint};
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
        has_gradient: bool,
        has_filter_or_blur: bool,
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
    scene: &mut PaintScene,
) {
    let has_grad = frame.effective_paint.background_gradient.is_some()
        || frame.effective_paint.radial_gradient.is_some()
        || frame.effective_paint.conic_gradient.is_some();
    let has_fb =
        frame.effective_paint.backdrop_blur_px > 0.0 || !frame.effective_paint.filter.is_identity();
    inner.incremental.paint_slots.record_scroll_container(
        frame.node_id,
        child_clip,
        local_clip,
        frame.world_rect,
        frame.effective_transform,
        frame.effective_opacity,
        has_grad,
        has_fb,
        frame.layout.scrollbar_width,
        inner.scale_factor,
        (scene.width, scene.height),
    );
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
}

pub(super) fn try_fast_patch_nodes(
    inner: &mut ViewTreeInner,
    scene: &mut PaintScene,
    scale: f32,
    phys_w: u32,
    phys_h: u32,
) -> Option<Vec<DamageRect>> {
    let nodes = inner.incremental.dirty_paint_only_nodes.clone();
    if nodes.is_empty() {
        return None;
    }
    let mut staged: Vec<(NodeId, usize, usize, Vec<DrawPrimitive>, DamageRect)> =
        Vec::with_capacity(nodes.len());
    let mut dirty_rects: Vec<DamageRect> = Vec::with_capacity(nodes.len());
    let mut scratch = inner
        .incremental
        .scratch_scene
        .take()
        .unwrap_or_else(|| PaintScene::new(scene.width, scene.height, scene.clear_color));
    scratch.width = scene.width;
    scratch.height = scene.height;
    scratch.clear_color = scene.clear_color;
    scratch.scale_factor = scene.scale_factor;

    let mut ok = true;
    for vid in nodes {
        let Some(slot) = inner.incremental.paint_slots.slots.get(&vid).copied() else {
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
    inner.incremental.scratch_scene = Some(scratch);
    if !ok {
        return None;
    }

    for (vid, start, len, patched, new_bounds) in staged {
        scene.primitives[start..start + len].clone_from_slice(&patched);
        if let Some(slot) = inner.incremental.paint_slots.slots.get_mut(&vid) {
            slot.old_bounds_px = new_bounds;
        }
        let _ = inner
            .damage_tracker
            .patch_snapshot_range(start, &patched, scale, phys_w, phys_h);
        inner.incremental.perf_stats.slot_fast_patches += 1;
        if let Some(node) = inner.node_mut(vid) {
            node.set_subtree_paint_dirty(false);
        }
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

pub(super) fn compute_safe_scroll_shift(
    inner: &ViewTreeInner,
    scale: f32,
) -> Option<(ScrollShiftHint, Vec<DamageRect>)> {
    if inner.incremental.live_dialog_count > 0
        || !inner.open_popovers.is_empty()
        || inner.overlay.select_popup.is_some()
        || inner.incremental.tooltip_drawn_last_frame
    {
        return None;
    }
    let (sc_id, dx_log, dy_log) = inner.incremental.pending_scroll_shift?;
    let node = inner.node(sc_id)?;
    if node.has_fixed_or_top_layer_descendant() || node.has_unbounded_visual() {
        return None;
    }
    let sc_slot = inner.incremental.paint_slots.scroll_slots.get(&sc_id)?;
    if !sc_slot.eligible {
        return None;
    }
    let dx_f = dx_log * scale;
    let dy_f = dy_log * scale;
    if (dx_f - dx_f.round()).abs() > 0.05 || (dy_f - dy_f.round()).abs() > 0.05 {
        return None;
    }
    let dx_px = dx_f.round() as i32;
    let dy_px = dy_f.round() as i32;
    if (dx_px == 0) == (dy_px == 0) {
        return None;
    }
    let clip = sc_slot.clip_rect_px;
    if dx_px.unsigned_abs() >= clip.width || dy_px.unsigned_abs() >= clip.height {
        return None;
    }
    let mut rects = Vec::with_capacity(2);
    let aa_pad: u32 = 2;
    if dy_px < 0 {
        let strip_h = (dy_px.unsigned_abs() + aa_pad).min(clip.height);
        rects.push(DamageRect::new(
            clip.x,
            clip.y + clip.height - strip_h,
            clip.width,
            strip_h,
        ));
    } else if dy_px > 0 {
        let strip_h = (dy_px.unsigned_abs() + aa_pad).min(clip.height);
        rects.push(DamageRect::new(clip.x, clip.y, clip.width, strip_h));
    } else if dx_px < 0 {
        let strip_w = (dx_px.unsigned_abs() + aa_pad).min(clip.width);
        rects.push(DamageRect::new(
            clip.x + clip.width - strip_w,
            clip.y,
            strip_w,
            clip.height,
        ));
    } else {
        let strip_w = (dx_px.unsigned_abs() + aa_pad).min(clip.width);
        rects.push(DamageRect::new(clip.x, clip.y, strip_w, clip.height));
    }
    if let Some(sb) = sc_slot.scrollbar_strip_px {
        if !sb.is_empty() {
            rects.push(sb);
        }
    }
    Some((
        ScrollShiftHint {
            clip_rect_px: clip,
            dx_px,
            dy_px,
        },
        rects,
    ))
}
