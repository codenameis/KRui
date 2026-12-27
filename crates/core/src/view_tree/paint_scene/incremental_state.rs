//! `ViewTreeInner` dirty-tracking facade and `build_paint_scene_with_damage_into` orchestration.

use crate::scene::{FrameDamageOutput, PaintScene, SceneBuildPerfStats, SceneBuildPhaseTimings};
use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::paint::{emit_scrollbar_thumb, relayout_roots_if_dirty, ScrollbarThumbSpec};
use crate::view_tree::paint_canvas::refresh_dirty_canvases;
use crate::view_tree::paint_scene::scroll_shift_guard::compute_safe_scroll_shift;
use crate::view_tree::paint_scene::slot_patch::try_fast_patch_nodes;
use crate::view_tree::select_popup::emit_select_popup_overlay;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color};
use std::sync::Arc;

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
            || crate::view_tree::focus_pointer::has_active_hover_tooltip_target(self);
        self.dirty.mark_hover_tooltip_dirty(has_target);
    }

    pub(crate) fn mark_node_structure_dirty(&mut self, id: NodeId) {
        self.dirty.mark_node_structure_dirty(id);
        self.dom.mark_subtree_paint_dirty_ancestors(id);
    }

    pub(crate) fn mark_node_paint_only_dirty(&mut self, id: NodeId) {
        self.dirty.mark_node_paint_only_dirty(id);
        self.dom.mark_subtree_paint_dirty_ancestors(id);
    }

    pub(crate) fn mark_scroll_dirty(
        &mut self,
        id: NodeId,
        delta_scroll_x: f32,
        delta_scroll_y: f32,
    ) {
        self.dirty
            .mark_scroll_dirty(id, delta_scroll_x, delta_scroll_y);
        self.dom.mark_subtree_paint_dirty_ancestors(id);
    }

    pub(crate) fn mark_unbounded_visual_upward(&mut self, start: NodeId) {
        self.dom.mark_unbounded_visual_upward(start);
    }

    pub(crate) fn sync_node_stacking_counters(&mut self, id: NodeId) {
        self.sync_node_stacking_counters_inner(id);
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
        inner.style.reset_perf_counters();
        inner.text_engine.reset_perf_counters();
    }

    /// Installs a host-supplied monotonic microsecond clock for phase timing metrics.
    pub fn set_phase_clock(&mut self, clock: Option<Arc<dyn Fn() -> u64 + Send + Sync>>) {
        self.inner.borrow_mut().dirty.set_phase_clock(clock);
    }

    /// Returns the microsecond phase timings of the most recent scene build cycle.
    #[must_use]
    pub fn last_phase_timings(&self) -> SceneBuildPhaseTimings {
        self.inner.borrow().dirty.last_phase_timings()
    }

    /// Computes layout when dirty and incrementally updates `scene` in-place, returning
    /// `(did_relayout, FrameDamageOutput)` with scroll-blit hints and bounding damage rectangles.
    pub fn build_paint_scene_with_damage_into(
        &mut self,
        viewport_w: u32,
        viewport_h: u32,
        scene: &mut PaintScene,
    ) -> (bool, FrameDamageOutput) {
        let (did_relayout, layout_us, world_rect_us) =
            relayout_roots_if_dirty(&mut self.inner.borrow_mut(), viewport_w, viewport_h);
        refresh_dirty_canvases(self);

        let mut inner = self.inner.borrow_mut();
        let tp = inner.dirty.probe_now_us();
        let out = assemble_scene_damage(&mut inner, did_relayout, viewport_w, viewport_h, scene);
        let paint_us = inner.dirty.probe_elapsed_from(tp);
        let restyle_us = inner.dirty.take_pending_restyle_us();
        inner.dirty.set_last_phase_timings(SceneBuildPhaseTimings {
            restyle_us,
            layout_us,
            world_rect_us,
            paint_us,
        });
        drop(inner);
        self.drain_deferred_disposals();
        (did_relayout, out)
    }
}

fn assemble_scene_damage(
    inner: &mut ViewTreeInner,
    did_relayout: bool,
    viewport_w: u32,
    viewport_h: u32,
    scene: &mut PaintScene,
) -> FrameDamageOutput {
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
        return FrameDamageOutput::default();
    }

    if !did_relayout
        && !inner.dirty.is_scene_structure_dirty()
        && inner.dirty.has_dirty_paint_only_nodes()
        && same_sig
    {
        if let Some(fast_rects) = try_fast_patch_nodes(inner, scene, scale, phys_w, phys_h) {
            inner.clear_paint_dirty();
            return FrameDamageOutput {
                rects: fast_rects,
                scroll_shift: None,
                full_repaint: false,
            };
        }
    }

    let scroll_hint = if !did_relayout
        && !inner.dirty.is_scene_structure_dirty()
        && !inner.dirty.has_dirty_paint_only_nodes()
        && same_sig
    {
        compute_safe_scroll_shift(inner, scene, scale)
    } else {
        None
    };

    commit_rebuilt_scene_damage(
        inner,
        viewport_w,
        viewport_h,
        clear_color,
        scroll_hint,
        scene,
    )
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
    if let Some(sb) = emit_select_popup_overlay(inner, scene) {
        emit_scrollbar_thumb(
            scene,
            ScrollbarThumbSpec {
                world_rect: sb.popup_rect,
                scroll_y: sb.scroll_y,
                max_scroll_y: sb.max_scroll_y,
                clip: ClipState::NONE,
                effective_transform: Affine2::IDENTITY,
                effective_opacity: 1.0,
                scrollbar_width: sb.scrollbar_width,
                scrollbar_color: sb.scrollbar_color,
            },
        );
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn injected_phase_clock_drives_timings_and_clears_when_removed() {
        let ticks = Arc::new(AtomicU64::new(0));
        let ticks_cb = Arc::clone(&ticks);
        let mut tree = ViewTree::new();
        tree.set_phase_clock(Some(Arc::new(move || {
            ticks_cb.fetch_add(10, Ordering::Relaxed)
        })));
        let root = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_inline_style(root, "width: 40px; height: 20px;");
        let mut scene = PaintScene::new(100, 100, Color::TRANSPARENT);
        drop(tree.build_paint_scene_with_damage_into(100, 100, &mut scene));
        assert!(tree.last_phase_timings().paint_us > 0);

        tree.set_phase_clock(None);
        tree.set_inline_style(root, "width: 50px; height: 20px;");
        drop(tree.build_paint_scene_with_damage_into(100, 100, &mut scene));
        assert_eq!(tree.last_phase_timings().paint_us, 0);
    }
}
