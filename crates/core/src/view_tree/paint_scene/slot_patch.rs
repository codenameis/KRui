//! `PaintSlot` incremental fast-patch table, scroll-shift safety eligibility, and slot patching.

mod reproject;

use self::reproject::{
    commit_fast_patch_entries, shift_paint_slots, shift_scroll_slots, try_prepare_slot_patch,
    PreparedSlotPatch,
};
use crate::scene::{DrawPrimitive, PaintScene};
use crate::view_tree::clip_shape::{ClipState, LocalClipLayer};
use crate::view_tree::paint::{emit_scrollbar_thumb, NodePaintFrame};
use crate::view_tree::paint_scene::damage_tracker::bounds_of_primitives_px;
use crate::view_tree::stacking::StackEnv;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color, DamageRect, ScrollbarWidth};
use std::collections::HashMap;

#[derive(Clone, Copy, Default)]
pub(crate) struct SlotModeFlags(u8);

impl SlotModeFlags {
    pub(crate) const EMPTY: Self = Self(0);
    pub(crate) const SELF_ONLY: Self = Self(1 << 0);
    pub(crate) const INCLUDES_CONTENT: Self = Self(1 << 1);
    pub(crate) const IS_SC: Self = Self(1 << 2);

    #[inline]
    pub(crate) const fn with(self, flag: Self, enabled: bool) -> Self {
        if enabled {
            Self(self.0 | flag.0)
        } else {
            self
        }
    }

    #[inline]
    pub(crate) const fn self_only(self) -> bool {
        (self.0 & Self::SELF_ONLY.0) != 0
    }

    #[inline]
    pub(crate) const fn includes_content(self) -> bool {
        (self.0 & Self::INCLUDES_CONTENT.0) != 0
    }

    #[inline]
    pub(crate) const fn is_sc(self) -> bool {
        (self.0 & Self::IS_SC.0) != 0
    }
}

#[derive(Clone, Copy)]
pub(crate) struct PaintSlot {
    pub(crate) start: usize,
    pub(crate) len: usize,
    pub(crate) subtree_len: usize,
    pub(crate) base_affine: Affine2,
    pub(crate) base_opacity: f32,
    pub(crate) base_inherited_text_color: Option<Color>,
    pub(crate) mode: SlotModeFlags,
    pub(crate) env: StackEnv,
    pub(crate) old_bounds_px: DamageRect,
}

#[derive(Clone, Copy)]
pub(crate) struct SlotPatchCommit {
    pub(crate) vid: NodeId,
    pub(crate) new_start: usize,
    pub(crate) new_len: usize,
    pub(crate) new_subtree_len: usize,
    pub(crate) new_bounds: DamageRect,
    pub(crate) updated_affine: Option<Affine2>,
    pub(crate) invalidated_child_span: Option<(usize, usize)>,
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
    pub(crate) subtree_len: usize,
    pub(crate) base_affine: Affine2,
    pub(crate) base_opacity: f32,
    pub(crate) base_inherited_text_color: Option<Color>,
    pub(crate) mode: SlotModeFlags,
    pub(crate) env: StackEnv,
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
        updated: &[SlotPatchCommit],
    ) {
        for c in updated {
            if let Some((cs, ce)) = c.invalidated_child_span {
                self.slots
                    .retain(|&id, s| id == c.vid || s.start < cs || s.start >= ce);
                self.scroll_slots
                    .retain(|&id, s| id == c.vid || s.prim_start < cs || s.prim_start >= ce);
            }
        }
        if !splices.is_empty() {
            shift_paint_slots(&mut self.slots, splices, updated);
            shift_scroll_slots(&mut self.scroll_slots, splices);
        }
        for c in updated {
            if let Some(slot) = self.slots.get_mut(&c.vid) {
                slot.start = c.new_start;
                slot.len = c.new_len;
                slot.subtree_len = c.new_subtree_len;
                slot.old_bounds_px = c.new_bounds;
                if let Some(af) = c.updated_affine {
                    slot.base_affine = af;
                }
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
            subtree_len,
            base_affine,
            base_opacity,
            base_inherited_text_color,
            mode,
            env,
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
                subtree_len,
                base_affine,
                base_opacity,
                base_inherited_text_color,
                mode,
                env,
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
            (vid, &slot),
            &mut scratch,
            (scale, phys_w, phys_h),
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
    crate::view_tree::paint_scene::damage_tracker::merge_damage_rects(&mut dirty_rects, 32);
    Some(dirty_rects)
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
