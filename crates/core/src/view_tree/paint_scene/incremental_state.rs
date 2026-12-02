//! `ViewTreeInner` dirty-tracking facade and `build_paint_scene_with_damage_into` orchestration.

use crate::scene::{FrameDamageOutput, PaintScene, SceneBuildPerfStats};
use crate::view_tree::paint::relayout_roots_if_dirty;
use crate::view_tree::paint_canvas::refresh_dirty_canvases;
use crate::view_tree::paint_scene::retained_cache::sync_node_stacking_counters_inner;
use crate::view_tree::paint_scene::scroll_shift_guard::compute_safe_scroll_shift;
use crate::view_tree::paint_scene::slot_patch::try_fast_patch_nodes;
use crate::view_tree::select_popup_paint::emit_select_popup_overlay;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::Color;

impl ViewTreeInner {
    #[inline]
    pub(crate) fn subtree_visual_bounds(&self, id: NodeId) -> LayoutRect {
        self.dirty.subtree_visual_bounds(id)
    }

    #[inline]
    pub(crate) fn set_subtree_visual_bounds(&mut self, id: NodeId, bounds: LayoutRect) {
        self.dirty.set_subtree_visual_bounds(id, bounds);
    }

    #[inline]
    pub(crate) fn is_paint_dirty(&self) -> bool {
        self.dirty.is_paint_dirty()
    }

    pub(crate) fn clear_paint_dirty(&mut self) {
        self.dirty.clear_after_frame();
    }

    pub(crate) fn mark_dirty(&mut self) {
        self.dirty.mark_full_dirty();
    }

    pub(crate) fn mark_restyle_pending(&mut self) {
        self.style.mark_stylo_dirty();
        self.dirty.mark_restyle_paint_dirty();
    }

    pub(crate) fn mark_hover_state_changed(&mut self) {
        let has_target = self.dirty.tooltip_drawn_last_frame()
            || crate::view_tree::tooltip_paint::has_active_hover_tooltip_target(self);
        self.dirty.mark_hover_tooltip_dirty(has_target);
    }

    pub(crate) fn mark_node_structure_dirty(&mut self, id: NodeId) {
        self.dirty
            .mark_node_structure_dirty(id, self.dom.nodes_mut());
    }

    pub(crate) fn mark_node_paint_only_dirty(&mut self, id: NodeId) {
        self.dirty
            .mark_node_paint_only_dirty(id, self.dom.nodes_mut());
    }

    pub(crate) fn mark_scroll_dirty(
        &mut self,
        id: NodeId,
        delta_scroll_x: f32,
        delta_scroll_y: f32,
    ) {
        self.dirty
            .mark_scroll_dirty(id, delta_scroll_x, delta_scroll_y, self.dom.nodes_mut());
    }

    pub(crate) fn mark_unbounded_visual_upward(&mut self, start: NodeId) {
        let mut cur = Some(start);
        while let Some(id) = cur {
            let Some(n) = self.dom.nodes_mut().get_mut(id.index as usize) else {
                break;
            };
            if !n.alive() || n.id.generation != id.generation {
                break;
            }
            if n.has_unbounded_visual() {
                break;
            }
            n.flags.set(
                crate::view_tree::dom::sparse_tables::NodeFlags::HAS_UNBOUNDED_VISUAL,
                true,
            );
            cur = n.parent;
        }
    }

    pub(crate) fn sync_node_stacking_counters(&mut self, id: NodeId) {
        sync_node_stacking_counters_inner(self, id);
    }
}

impl ViewTree {
    /// Returns accumulated Stylo, shaping, culling, retained-cache, and fast-patch counters.
    #[must_use]
    pub fn perf_scene_stats(&self) -> SceneBuildPerfStats {
        let inner = self.inner.borrow();
        let sc = inner.style.stylo().perf_counters();
        let tc = inner.text_engine.perf_counters();
        let dc = inner.dirty.perf_stats();
        SceneBuildPerfStats {
            restyle_passes: sc.restyle_passes,
            text_shape_calls: tc.shape_calls,
            restyle_skipped_by_filter: sc.restyle_skipped_by_filter,
            lowering_cache_hits: sc.lowering_cache_hits,
            cached_subtree_replays: dc.cached_subtree_replays,
            slot_fast_patches: dc.slot_fast_patches,
            culled_subtrees: dc.culled_subtrees,
        }
    }

    /// Resets accumulated performance counters on `ViewTree`, Stylo bridge, and `TextEngine`.
    pub fn reset_perf_scene_stats(&mut self) {
        let mut inner = self.inner.borrow_mut();
        inner.dirty.reset_perf_stats();
        inner.style.stylo_mut().reset_perf_counters();
        inner.text_engine.reset_perf_counters();
    }

    /// Computes layout when dirty and incrementally updates `scene` in-place, returning
    /// `(did_relayout, FrameDamageOutput)` with scroll-blit hints and bounding damage rectangles.
    pub fn build_paint_scene_with_damage_into(
        &mut self,
        viewport_w: u32,
        viewport_h: u32,
        scene: &mut PaintScene,
    ) -> (bool, FrameDamageOutput) {
        let did_relayout =
            relayout_roots_if_dirty(&mut self.inner.borrow_mut(), viewport_w, viewport_h);
        refresh_dirty_canvases(self);

        let mut inner = self.inner.borrow_mut();
        let (clear_color, prop_node) = inner.style.resolve_canvas_clear_color();
        inner.style.set_propagated_canvas_node(prop_node);
        inner.dirty.set_current_paint_viewport(LayoutRect {
            x: 0.0,
            y: 0.0,
            width: viewport_w as f32,
            height: viewport_h as f32,
        });
        let scale = inner.style.scale_factor().clamp(1.0, 4.0);
        let phys_w = ((viewport_w as f32 * scale).round() as u32).max(1);
        let phys_h = ((viewport_h as f32 * scale).round() as u32).max(1);
        let same_sig = inner
            .dirty
            .matches_scene_sig(viewport_w, viewport_h, scale, scene)
            && scene.clear_color == clear_color;

        if !did_relayout
            && !inner.dirty.is_scene_structure_dirty()
            && !inner.dirty.has_dirty_paint_only_nodes()
            && inner.dirty.pending_scroll_shift().is_none()
            && same_sig
        {
            inner.clear_paint_dirty();
            return (false, FrameDamageOutput::default());
        }

        if !did_relayout
            && !inner.dirty.is_scene_structure_dirty()
            && inner.dirty.has_dirty_paint_only_nodes()
            && same_sig
        {
            if let Some(fast_rects) = try_fast_patch_nodes(&mut inner, scene, scale, phys_w, phys_h)
            {
                inner.clear_paint_dirty();
                return (
                    false,
                    FrameDamageOutput {
                        rects: fast_rects,
                        scroll_shift: None,
                        full_repaint: false,
                    },
                );
            }
        }

        let scroll_hint = if !did_relayout
            && !inner.dirty.is_scene_structure_dirty()
            && !inner.dirty.has_dirty_paint_only_nodes()
            && same_sig
        {
            compute_safe_scroll_shift(&inner, scene, scale)
        } else {
            None
        };

        let out = commit_rebuilt_scene_damage(
            &mut inner,
            viewport_w,
            viewport_h,
            clear_color,
            scroll_hint,
            scene,
        );
        (did_relayout, out)
    }
}

fn commit_rebuilt_scene_damage(
    inner: &mut ViewTreeInner,
    viewport_w: u32,
    viewport_h: u32,
    clear_color: Color,
    scroll_hint: Option<(crate::scene::ScrollShiftHint, Vec<krui_style::DamageRect>)>,
    scene: &mut PaintScene,
) -> FrameDamageOutput {
    rebuild_full_scene_into(inner, viewport_w, viewport_h, clear_color, scene);
    inner.clear_paint_dirty();
    let scale_now = inner.style.scale_factor();
    inner
        .dirty
        .commit_rebuilt_damage(viewport_w, viewport_h, scale_now, scene, scroll_hint)
}

pub(crate) fn finalize_stylo_node_dirty(
    inner: &mut ViewTreeInner,
    vid: NodeId,
    is_initial: bool,
    dmg: krui_stylo_bridge::StyloDamage,
    text_changed: bool,
    pseudo_changed: bool,
    prev_state: (bool, bool, bool),
) {
    let (prev_parent_is_fg, prev_sc, prev_group_op) = prev_state;
    let next_sc = crate::view_tree::paint_scene::retained_cache::node_creates_sc(
        inner,
        vid,
        prev_parent_is_fg,
    )
    .unwrap_or(false);
    let next_group_op = inner
        .node(vid)
        .is_some_and(|n| n.style.paint.opacity < 0.999);
    if !is_initial
        && dmg == krui_stylo_bridge::StyloDamage::Repaint
        && !text_changed
        && !pseudo_changed
        && prev_sc == next_sc
        && prev_group_op == next_group_op
        && !inner.dom.sparse().active_transitions.contains_key(&vid)
        && !inner.style.has_keyframe_node(vid)
    {
        inner.mark_node_paint_only_dirty(vid);
    } else {
        inner.mark_node_structure_dirty(vid);
    }
}

pub(crate) fn paint_needs_unbounded_upward(paint: &krui_style::PaintStyle) -> bool {
    paint.has_non_identity_transform()
        || paint.standalone_transform.perspective_px.is_some()
        || paint.standalone_transform.preserve_3d
        || paint.box_shadow.is_some()
        || paint.secondary_shadow.is_some()
        || paint.shadow_stack.has_visible()
        || paint.outline_width > 0.0
        || paint.filter.blur_px > 0.0
}

fn rebuild_full_scene_into(
    inner: &mut ViewTreeInner,
    viewport_w: u32,
    viewport_h: u32,
    clear_color: Color,
    scene: &mut PaintScene,
) {
    let scale = inner.style.scale_factor();
    inner
        .dirty
        .begin_frame_cache(viewport_w, viewport_h, scale, clear_color);
    inner.dirty.clear_paint_slots();
    scene.width = viewport_w;
    scene.height = viewport_h;
    scene.clear_color = clear_color;
    scene.scale_factor = scale;
    scene.primitives.clear();
    crate::view_tree::stacking::emit_stacked_paint_scene(inner, (viewport_w, viewport_h), scene);
    emit_select_popup_overlay(inner, scene);
    let before_tip = scene.primitives.len();
    crate::view_tree::tooltip_paint::emit_hover_tooltip_overlay(
        inner,
        (viewport_w as f32, viewport_h as f32),
        scene,
    );
    inner
        .dirty
        .set_tooltip_drawn_last_frame(scene.primitives.len() > before_tip);
}
