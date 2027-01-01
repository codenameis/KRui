//! Paint-slot splicing, damage commit, retained-cache delegation, and idle trimming.

use super::DirtyTracker;
use crate::view_tree::NodeId;
use crate::view_tree::paint_scene::retained_cache::SubtreeEnvKey;
use crate::view_tree::paint_scene::slot_patch::{
    PaintSlot, PaintSlotRecord, ScrollContainerRecord, ScrollContainerSlot, SlotPatchCommit,
    SlotPatchScratch,
};
use krui_scene::{
    DrawPrimitive, FrameDamageOutput, PaintScene, SceneBuildPerfStats, SceneBuildPhaseTimings,
    ScrollShiftHint,
};
use krui_style::{Color, LayoutRect};
use krui_ui_types::{DamageRect, DamageTrackingMode};
use std::sync::Arc;

impl DirtyTracker {
    /// Takes the pending paint-only node list without cloning; callers MUST restore it via
    /// [`Self::restore_dirty_paint_only_nodes`] on all exit paths before frame clear.
    pub(crate) fn take_dirty_paint_only_nodes(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.invalidation.dirty_paint_only_nodes)
    }

    pub(crate) fn restore_dirty_paint_only_nodes(&mut self, buf: Vec<NodeId>) {
        self.invalidation.dirty_paint_only_nodes = buf;
    }

    pub(crate) fn take_scratch_scene(
        &mut self,
        width: u32,
        height: u32,
        clear_color: Color,
    ) -> PaintScene {
        self.scratch
            .scratch_scene
            .take()
            .unwrap_or_else(|| PaintScene::new(width, height, clear_color))
    }

    pub(crate) fn restore_scratch_scene(&mut self, scene: PaintScene) {
        self.scratch.scratch_scene = Some(scene);
    }

    pub(crate) fn take_slot_patch_scratch(&mut self) -> SlotPatchScratch {
        self.scratch.slot_patch_scratch.take().unwrap_or_default()
    }

    pub(crate) fn restore_slot_patch_scratch(&mut self, scratch: SlotPatchScratch) {
        self.scratch.slot_patch_scratch = Some(scratch);
    }

    #[inline]
    pub(crate) fn is_bounding_damage_mode(&self) -> bool {
        matches!(self.damage.mode(), DamageTrackingMode::BoundingRects { .. })
    }

    #[inline]
    pub(crate) fn damage_mode(&self) -> DamageTrackingMode {
        self.damage.mode()
    }

    #[inline]
    pub(crate) fn set_damage_mode(&mut self, mode: DamageTrackingMode) {
        if self.damage.mode() != mode {
            self.damage.set_mode(mode);
            self.clear_paint_slots();
            self.mark_full_dirty();
        }
    }

    #[inline]
    pub(crate) fn matches_scene_sig(
        &self,
        vw: u32,
        vh: u32,
        scale: f32,
        scene: &PaintScene,
    ) -> bool {
        self.scratch.paint_slots.matches_scene(vw, vh, scale, scene)
    }

    #[inline]
    pub(crate) fn clear_paint_slots(&mut self) {
        self.scratch.paint_slots.clear();
    }

    #[inline]
    pub(crate) fn paint_slot(&self, vid: NodeId) -> Option<PaintSlot> {
        self.scratch.paint_slots.slot(vid)
    }

    #[inline]
    pub(crate) fn scroll_slot(&self, id: NodeId) -> Option<&ScrollContainerSlot> {
        self.scratch.paint_slots.scroll_slot(id)
    }

    pub(crate) fn record_paint_slot_if_bounding(&mut self, rec: PaintSlotRecord<'_>) {
        if !matches!(self.damage.mode(), DamageTrackingMode::BoundingRects { .. }) {
            return;
        }
        self.scratch.paint_slots.record_slot(rec);
    }

    pub(crate) fn record_scroll_container(&mut self, rec: ScrollContainerRecord) {
        self.scratch.paint_slots.record_scroll_container(rec);
    }

    pub(crate) fn splice_damage_snapshot_range(
        &mut self,
        range: (usize, usize),
        patched: &[DrawPrimitive],
        scale: f32,
        phys_size: (u32, u32),
    ) {
        if !self
            .damage
            .splice_snapshot_range(range, patched, scale, phys_size)
        {
            self.damage.invalidate_full();
        }
    }

    pub(crate) fn commit_spliced_slots(
        &mut self,
        splices: &[(usize, usize, usize)],
        updated: &[SlotPatchCommit],
        scene: &PaintScene,
        scale: f32,
    ) {
        self.scratch.paint_slots.apply_splices(splices, updated);
        self.scratch
            .paint_slots
            .set_scene_sig(scene.width, scene.height, scale, scene);
        self.telemetry.perf_stats.slot_fast_patches += updated.len() as u64;
    }

    pub(crate) fn commit_rebuilt_damage(
        &mut self,
        viewport_w: u32,
        viewport_h: u32,
        scale: f32,
        scene: &PaintScene,
        scroll_hint: Option<(ScrollShiftHint, Vec<DamageRect>)>,
    ) -> FrameDamageOutput {
        self.scratch
            .paint_slots
            .set_scene_sig(viewport_w, viewport_h, scale, scene);
        if let Some((hint, exposed_rects)) = scroll_hint {
            self.damage.sync_without_diff(scene);
            FrameDamageOutput {
                rects: exposed_rects,
                scroll_shift: Some(hint),
                full_repaint: false,
            }
        } else {
            self.damage.compute_damage_output(scene)
        }
    }

    #[inline]
    pub(crate) fn perf_stats(&self) -> &SceneBuildPerfStats {
        &self.telemetry.perf_stats
    }

    #[inline]
    pub(crate) fn reset_perf_stats(&mut self) {
        self.telemetry.perf_stats = SceneBuildPerfStats::default();
        self.telemetry.pending_restyle_us = 0;
        self.telemetry.last_phase_timings = SceneBuildPhaseTimings::default();
    }

    #[inline]
    pub(crate) fn add_restyle_us(&mut self, us: u64) {
        self.telemetry.pending_restyle_us = self.telemetry.pending_restyle_us.saturating_add(us);
    }

    #[inline]
    pub(crate) fn take_pending_restyle_us(&mut self) -> u64 {
        std::mem::take(&mut self.telemetry.pending_restyle_us)
    }

    #[inline]
    pub(crate) fn set_last_phase_timings(&mut self, timings: SceneBuildPhaseTimings) {
        self.telemetry.last_phase_timings = timings;
    }

    #[inline]
    pub(crate) fn last_phase_timings(&self) -> SceneBuildPhaseTimings {
        self.telemetry.last_phase_timings
    }

    pub(crate) fn set_phase_clock(&mut self, clock: Option<Arc<dyn Fn() -> u64 + Send + Sync>>) {
        self.telemetry.phase_clock = clock;
    }

    #[inline]
    pub(crate) fn probe_now_us(&self) -> Option<u64> {
        self.telemetry.phase_clock.as_ref().map(|clk| clk())
    }

    #[inline]
    pub(crate) fn probe_elapsed_from(&self, start_us: Option<u64>) -> u64 {
        match (start_us, self.telemetry.phase_clock.as_ref()) {
            (Some(t0), Some(clk)) => clk().saturating_sub(t0),
            _ => 0,
        }
    }

    #[inline]
    pub(crate) fn record_culled_subtree(&mut self) {
        self.telemetry.perf_stats.culled_subtrees += 1;
        self.scratch
            .retained_cache
            .mark_current_capture_unreusable();
    }

    #[inline]
    pub(crate) const fn culled_subtrees_count(&self) -> u64 {
        self.telemetry.perf_stats.culled_subtrees
    }

    #[inline]
    pub(crate) fn record_cached_subtree_replay(&mut self) {
        self.telemetry.perf_stats.cached_subtree_replays += 1;
    }

    #[inline]
    pub(crate) fn begin_frame_cache(&mut self, vw: u32, vh: u32, scale: f32, clear: Color) {
        self.scratch
            .retained_cache
            .begin_frame(vw, vh, scale, clear);
    }

    #[inline]
    pub(crate) fn remove_cached_node(&mut self, id: NodeId) {
        self.scratch.retained_cache.remove_node(id);
    }

    #[inline]
    pub(crate) fn mark_current_capture_unreusable(&mut self) {
        self.scratch
            .retained_cache
            .mark_current_capture_unreusable();
    }

    #[inline]
    pub(crate) fn push_capture_scope(&mut self, initially_reusable: bool) {
        self.scratch
            .retained_cache
            .push_capture_scope(initially_reusable);
    }

    #[inline]
    pub(crate) fn pop_capture_scope(&mut self) -> bool {
        self.scratch.retained_cache.pop_capture_scope()
    }

    #[inline]
    pub(crate) fn try_get_cached_subtree(
        &self,
        id: NodeId,
        env_key: &SubtreeEnvKey,
        scroll: (f32, f32),
    ) -> Option<(&[DrawPrimitive], (f32, f32))> {
        self.scratch.retained_cache.try_get(id, env_key, scroll)
    }

    #[inline]
    pub(crate) fn has_cached_subtree(&self, id: NodeId) -> bool {
        self.scratch.retained_cache.has_entry(id)
    }

    pub(crate) fn trim_idle(&mut self) {
        self.scratch.retained_cache.trim_idle();
        self.scratch.scratch_scene = None;
        self.scratch.slot_patch_scratch = None;
        self.damage.trim_idle();
        if self.invalidation.dirty_paint_only_nodes.is_empty() {
            self.invalidation.dirty_paint_only_nodes.shrink_to_fit();
        }
        if self.invalidation.unseeded_transition_nodes.is_empty() {
            self.invalidation.unseeded_transition_nodes.shrink_to_fit();
        }
        while self
            .scratch
            .subtree_visual_bounds
            .last()
            .is_some_and(|r| *r == LayoutRect::default())
        {
            self.scratch.subtree_visual_bounds.pop();
        }
        if self.scratch.subtree_visual_bounds.capacity() > 512
            && self.scratch.subtree_visual_bounds.len() * 4
                < self.scratch.subtree_visual_bounds.capacity()
        {
            let target = (self.scratch.subtree_visual_bounds.len() * 2).max(64);
            self.scratch.subtree_visual_bounds.shrink_to(target);
        }
    }

    #[inline]
    pub(crate) fn insert_cached_subtree(
        &mut self,
        id: NodeId,
        env_key: SubtreeEnvKey,
        scroll: (f32, f32),
        slice: &[DrawPrimitive],
        allow_scroll_relocate: bool,
    ) {
        self.scratch
            .retained_cache
            .insert(id, env_key, scroll, slice, allow_scroll_relocate);
    }

    pub(crate) fn schedule_deferred_redraw(&mut self, delay: std::time::Duration) {
        self.invalidation.deferred_redraw_delay = Some(
            self.invalidation
                .deferred_redraw_delay
                .map_or(delay, |cur| cur.min(delay)),
        );
    }

    pub(crate) fn push_unseeded_transition_node(&mut self, id: NodeId) {
        self.invalidation.unseeded_transition_nodes.push(id);
    }

    pub(crate) fn take_unseeded_transition_nodes(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.invalidation.unseeded_transition_nodes)
    }

    pub(crate) fn peek_deferred_redraw_delay(&self) -> Option<std::time::Duration> {
        self.invalidation.deferred_redraw_delay
    }

    pub(crate) fn take_deferred_redraw_delay(&mut self) -> Option<std::time::Duration> {
        self.invalidation.deferred_redraw_delay.take()
    }
}
