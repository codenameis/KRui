//! Scroll-slot thumb recording and incremental `PaintSlot` fast-patching execution.

use super::reproject::{
    PatchViewportPx, PreparedSlotPatch, commit_fast_patch_entries, try_prepare_slot_patch,
};
use super::{ScrollBgFlags, ScrollContainerRecord};
use crate::view_tree::ViewTreeInner;
use crate::view_tree::clip_shape::{ClipState, LocalClipLayer};
use crate::view_tree::paint::{NodePaintFrame, ScrollbarThumbSpec, emit_scrollbar_thumb};
use krui_scene::PaintScene;
use krui_ui_types::DamageRect;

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

#[derive(Default)]
pub(crate) struct SlotPatchScratch {
    staged: Vec<PreparedSlotPatch>,
    dirty_rects: Vec<DamageRect>,
}

pub(in crate::view_tree::paint_scene) fn try_fast_patch_nodes(
    inner: &mut ViewTreeInner,
    scene: &mut PaintScene,
    scale: f32,
    phys_w: u32,
    phys_h: u32,
) -> Option<Vec<DamageRect>> {
    if !scene.prim_layer_ids.is_empty() || inner.dirty.has_compositor_anims() {
        return None;
    }
    let nodes = inner.dirty.take_dirty_paint_only_nodes();
    if nodes.is_empty() {
        inner.dirty.restore_dirty_paint_only_nodes(nodes);
        return None;
    }
    let mut patch_buf = inner.dirty.take_slot_patch_scratch();
    patch_buf.staged.clear();
    patch_buf.dirty_rects.clear();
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
            patch_buf.dirty_rects.push(prepared.dirty_bounds);
        }
        patch_buf.staged.push(prepared);
    }
    inner.dirty.restore_scratch_scene(scratch);
    inner.dirty.restore_dirty_paint_only_nodes(nodes);
    if !ok
        || !commit_fast_patch_entries(inner, scene, &mut patch_buf.staged, scale, (phys_w, phys_h))
    {
        patch_buf.staged.clear();
        patch_buf.dirty_rects.clear();
        inner.dirty.restore_slot_patch_scratch(patch_buf);
        return None;
    }
    let (max_rects, split_ratio) = match inner.dirty.damage_mode() {
        krui_ui_types::DamageTrackingMode::BoundingRects {
            split_area_ratio_x10,
            max_rects_per_commit,
        } => (max_rects_per_commit.max(1) as usize, split_area_ratio_x10),
        krui_ui_types::DamageTrackingMode::DirtyFlagOnly => (1, 15),
    };
    crate::view_tree::paint_scene::damage_tracker::merge_damage_rects(
        &mut patch_buf.dirty_rects,
        max_rects,
        split_ratio,
    );
    let out = patch_buf.dirty_rects.clone();
    patch_buf.staged.clear();
    patch_buf.dirty_rects.clear();
    inner.dirty.restore_slot_patch_scratch(patch_buf);
    Some(out)
}
