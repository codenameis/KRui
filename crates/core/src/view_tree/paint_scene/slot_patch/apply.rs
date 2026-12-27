//! Scroll-slot thumb recording and incremental `PaintSlot` fast-patching execution.

use super::reproject::{
    commit_fast_patch_entries, try_prepare_slot_patch, PatchViewportPx, PreparedSlotPatch,
};
use super::{ScrollBgFlags, ScrollContainerRecord};
use crate::scene::PaintScene;
use crate::view_tree::clip_shape::{ClipState, LocalClipLayer};
use crate::view_tree::paint::{emit_scrollbar_thumb, NodePaintFrame, ScrollbarThumbSpec};
use crate::view_tree::ViewTreeInner;
use krui_style::DamageRect;

pub(crate) struct ScrollSlotCapture {
    pub(crate) child_clip: ClipState,
    pub(crate) local_clip: Option<LocalClipLayer>,
    pub(crate) prim_start: usize,
    pub(crate) in_layer_or_perspective: bool,
}

pub(crate) fn record_scroll_slot_and_thumb(
    inner: &mut ViewTreeInner,
    frame: &NodePaintFrame,
    capture: ScrollSlotCapture,
    scene: &mut PaintScene,
) {
    emit_scrollbar_thumb(
        scene,
        ScrollbarThumbSpec {
            world_rect: frame.world_rect,
            scroll_y: frame.scroll.self_offset.1,
            max_scroll_y: frame.scroll.max_scroll_y,
            clip: frame.clip,
            effective_transform: frame.effective_transform,
            effective_opacity: frame.effective_opacity,
            scrollbar_width: frame.layout.scrollbar_width,
            scrollbar_color: frame.effective_paint.scrollbar_color,
        },
    );
    let prim_end = scene.primitives.len();
    inner.dirty.record_scroll_container(ScrollContainerRecord {
        node_id: frame.node_id,
        next_clip: capture.child_clip,
        local_clip: capture.local_clip,
        world_rect: frame.world_rect,
        affine: frame.effective_transform,
        opacity: frame.effective_opacity,
        bg_flags: ScrollBgFlags::from_paint(&frame.effective_paint, frame.effective_opacity),
        prim_range: (capture.prim_start, prim_end),
        scrollbar_width: frame.layout.scrollbar_width,
        scale: inner.style.scale_factor(),
        viewport: (scene.width, scene.height),
        in_layer_or_perspective: capture.in_layer_or_perspective,
    });
}

pub(in crate::view_tree::paint_scene) fn try_fast_patch_nodes(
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
    let mut staged: Vec<PreparedSlotPatch> = Vec::with_capacity(nodes.len());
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
        let Some(prepared) = try_prepare_slot_patch(
            inner,
            scene,
            vid,
            &slot,
            &mut scratch,
            PatchViewportPx {
                scale,
                phys_w,
                phys_h,
            },
        ) else {
            ok = false;
            break;
        };
        if !prepared.dirty_bounds.is_empty() {
            dirty_rects.push(prepared.dirty_bounds);
        }
        staged.push(prepared);
    }
    inner.dirty.restore_scratch_scene(scratch);
    inner.dirty.restore_dirty_paint_only_nodes(nodes);
    if !ok {
        return None;
    }
    if !commit_fast_patch_entries(inner, scene, staged, scale, (phys_w, phys_h)) {
        return None;
    }
    let (max_rects, split_ratio) = match inner.dirty.damage_mode() {
        krui_style::DamageTrackingMode::BoundingRects {
            split_area_ratio_x10,
            max_rects_per_commit,
        } => (max_rects_per_commit.max(1) as usize, split_area_ratio_x10),
        krui_style::DamageTrackingMode::DirtyFlagOnly => (1, 15),
    };
    crate::view_tree::paint_scene::damage_tracker::merge_damage_rects(
        &mut dirty_rects,
        max_rects,
        split_ratio,
    );
    Some(dirty_rects)
}
