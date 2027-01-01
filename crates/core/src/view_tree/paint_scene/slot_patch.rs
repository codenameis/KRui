//! `PaintSlot` incremental fast-patch table, scroll-shift safety eligibility, and slot patching.

mod apply;
mod reproject;
pub(crate) use self::apply::{ScrollSlotCapture, record_scroll_slot_and_thumb};
pub(super) use self::apply::{SlotPatchScratch, try_fast_patch_nodes};

use self::reproject::{shift_paint_slots, shift_scroll_slots};
use crate::view_tree::NodeId;
use crate::view_tree::clip_shape::{ClipState, LocalClipLayer};
use crate::view_tree::paint_scene::damage_tracker::bounds_of_primitives_px;
use crate::view_tree::style_bridge::stacking_env::StackEnv;
use krui_scene::{DrawPrimitive, PaintScene};
use krui_style::LayoutRect;
use krui_style::{Affine2, Color, ScrollbarWidth};
use krui_ui_types::DamageRect;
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
        if enabled { Self(self.0 | flag.0) } else { self }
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

#[derive(Clone, Copy, Default)]
pub(crate) struct ScrollBgFlags(u8);

impl ScrollBgFlags {
    const HAS_GRADIENT: u8 = 1 << 0;
    const HAS_FILTER_OR_BLUR: u8 = 1 << 1;
    const OPAQUE_SOLID_BG: u8 = 1 << 2;

    pub(super) fn from_paint(p: &krui_style::PaintStyle, effective_opacity: f32) -> Self {
        let has_grad = p.background_gradient.is_some()
            || p.radial_gradient.is_some()
            || p.conic_gradient.is_some();
        let has_fb =
            (p.backdrop_blur_px.is_finite() && p.backdrop_blur_px > 0.0) || !p.filter.is_identity();
        let opaque_solid_bg = p.background_color.a == 255
            && effective_opacity >= 0.999
            && !has_grad
            && !has_fb
            && p.border_radius <= 0.0
            && p.corner_radii == krui_style::CornerRadii::ZERO
            && p.border_width <= 0.0
            && p.outline_width <= 0.0
            && p.box_shadow.is_none()
            && p.secondary_shadow.is_none()
            && p.shadow_stack.is_empty();
        let mut bits = 0_u8;
        if has_grad {
            bits |= Self::HAS_GRADIENT;
        }
        if has_fb {
            bits |= Self::HAS_FILTER_OR_BLUR;
        }
        if opaque_solid_bg {
            bits |= Self::OPAQUE_SOLID_BG;
        }
        Self(bits)
    }

    pub(super) const fn has_gradient(self) -> bool {
        (self.0 & Self::HAS_GRADIENT) != 0
    }

    pub(super) const fn has_filter_or_blur(self) -> bool {
        (self.0 & Self::HAS_FILTER_OR_BLUR) != 0
    }

    pub(super) const fn opaque_solid_bg(self) -> bool {
        (self.0 & Self::OPAQUE_SOLID_BG) != 0
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ScrollContainerRecord {
    pub(crate) node_id: NodeId,
    pub(crate) next_clip: ClipState,
    pub(crate) local_clip: Option<LocalClipLayer>,
    pub(crate) world_rect: LayoutRect,
    pub(crate) affine: Affine2,
    pub(crate) opacity: f32,
    pub(crate) bg_flags: ScrollBgFlags,
    pub(crate) prim_range: (usize, usize),
    pub(crate) scrollbar_width: ScrollbarWidth,
    pub(crate) scale: f32,
    pub(crate) viewport: (u32, u32),
    pub(crate) in_layer_or_perspective: bool,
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
            bg_flags,
            prim_range,
            scrollbar_width,
            scale,
            viewport: vp,
            in_layer_or_perspective,
        } = rec;
        let has_gradient = bg_flags.has_gradient();
        let has_filter_or_blur = bg_flags.has_filter_or_blur();
        let opaque_solid_bg = bg_flags.opaque_solid_bg();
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
        let cl = crate::view_tree::clip_shape::intersect_rects(rect, vp_rect);
        let x0 = ((cl.x * s).round().max(0.0) as u32).min(phys_w);
        let y0 = ((cl.y * s).round().max(0.0) as u32).min(phys_h);
        let x1 = (((cl.x + cl.width) * s).round().max(0.0) as u32).min(phys_w);
        let y1 = (((cl.y + cl.height) * s).round().max(0.0) as u32).min(phys_h);
        let clip_rect_px = DamageRect::new(x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0));
        let eligible = local_clip.is_none()
            && !in_layer_or_perspective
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

#[cfg(test)]
mod tests {
    use crate::view_tree::ViewTree;
    use krui_scene::PaintScene;
    use krui_style::{Color, CompiledStyle, Dimension};
    use krui_ui_types::DamageTrackingMode;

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
            crate::view_tree::ElementAttrs::default(),
            CompiledStyle::default(),
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let inp = tree.create_compiled_node(
            Some(root),
            "input",
            crate::view_tree::ElementAttrs::default(),
            make_input_style(),
            crate::view_tree::ElementRoleFlags::INPUT,
        );
        let sibling = tree.create_compiled_node(
            Some(root),
            "div",
            crate::view_tree::ElementAttrs::default(),
            make_input_style(),
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let mut scene = PaintScene::new(400, 200, Color::TRANSPARENT);
        drop(tree.build_paint_scene_with_damage_into(400, 200, &mut scene));
        assert!(tree.set_focus_to_node(inp));
        drop(tree.build_paint_scene_with_damage_into(400, 200, &mut scene));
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
        drop(tree.build_paint_scene_with_damage_into(400, 200, &mut scene));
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
        drop(tree.build_paint_scene_with_damage_into(400, 200, &mut scene));
        assert!(tree.perf_scene_stats().slot_fast_patches > before_sib);
    }

    #[test]
    fn concurrent_parent_and_child_variable_splice_preserves_subtree_len() {
        let mut tree = ViewTree::new();
        tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 32,
        });
        let mut p_style = CompiledStyle::default();
        p_style.layout.width = Dimension::Px(200.0);
        p_style.layout.height = Dimension::Px(100.0);
        p_style.paint.background_color = Color::WHITE;
        let parent = tree.create_compiled_node(
            None,
            "div",
            crate::view_tree::ElementAttrs::default(),
            p_style,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let child = tree.create_compiled_node(
            Some(parent),
            "input",
            crate::view_tree::ElementAttrs::default(),
            make_input_style(),
            crate::view_tree::ElementRoleFlags::INPUT,
        );
        let mut scene = PaintScene::new(400, 200, Color::TRANSPARENT);
        drop(tree.build_paint_scene_with_damage_into(400, 200, &mut scene));
        let before_child_slot = tree
            .inner
            .borrow()
            .dirty
            .paint_slot(child)
            .expect("child slot");
        let before_parent_slot = tree
            .inner
            .borrow()
            .dirty
            .paint_slot(parent)
            .expect("parent slot");
        assert!(before_parent_slot.mode.self_only());

        let make_shadow = |offset_y: f32, blur_radius: f32| krui_style::BoxShadow {
            offset_x: 0.0,
            offset_y,
            blur_radius,
            spread_radius: 0.0,
            color: Color::BLACK,
            inset: false,
        };
        {
            let mut inner = tree.inner.borrow_mut();
            if let Some(pn) = inner.node_mut(parent) {
                std::rc::Rc::make_mut(&mut pn.style).paint.box_shadow = Some(make_shadow(2.0, 4.0));
            }
            inner.mark_node_paint_only_dirty(parent);
            if let Some(cn) = inner.node_mut(child) {
                std::rc::Rc::make_mut(&mut cn.style).paint.box_shadow = Some(make_shadow(1.0, 3.0));
            }
            inner.mark_node_paint_only_dirty(child);
        }
        drop(tree.build_paint_scene_with_damage_into(400, 200, &mut scene));
        let after_parent_slot = tree
            .inner
            .borrow()
            .dirty
            .paint_slot(parent)
            .expect("parent slot after splice");
        let after_child_slot = tree
            .inner
            .borrow()
            .dirty
            .paint_slot(child)
            .expect("child slot after splice");
        assert!(
            after_parent_slot.start + after_parent_slot.subtree_len
                >= after_child_slot.start + after_child_slot.len,
            "parent subtree_len must still cover child after concurrent splices (before child len={})",
            before_child_slot.len
        );
    }
}
