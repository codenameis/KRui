//! Encapsulated dirty flags, damage tracker, retained subtree cache, paint slots, and compositor anim state.

mod slots;

use crate::view_tree::NodeId;
pub(crate) use crate::view_tree::dom::dom_store::components::StackingCounterDelta;
use crate::view_tree::paint_scene::damage_tracker::DamageTracker;
use crate::view_tree::paint_scene::retained_cache::RetainedPaintCache;
use crate::view_tree::paint_scene::slot_patch::{PaintSlotTable, SlotPatchScratch};
use krui_scene::{
    AnimTarget, CompositorAnimBatch, CompositorAnimSpec, LayerId, LayerProps, LayerPropsTable,
    PaintScene, SceneBuildPerfStats, SceneBuildPhaseTimings, evaluate_anim,
};
use krui_style::{Affine2, Color, LayoutRect};
use krui_ui_types::Timestamp;
use std::sync::Arc;

const MAX_PAINT_ONLY_DIRTY_NODES: usize = 256;

/// Tracks whether AccessKit accessibility descriptors and focus order need regeneration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum A11ySyncState {
    #[default]
    Dirty,
    Clean,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PaintQueryMode {
    #[default]
    Interactive,
    SceneBuild,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PaintDirtyLevel {
    #[default]
    Clean,
    PaintOnly,
    FullStructure,
}

#[derive(Clone, Copy, Debug)]
struct UiScrollAnim {
    node_id: NodeId,
    spec: CompositorAnimSpec,
    last_applied: f32,
}

#[derive(Default)]
struct InvalidationState {
    paint_dirty: PaintDirtyLevel,
    a11y_sync: A11ySyncState,
    dirty_paint_only_nodes: Vec<NodeId>,
    pending_scroll_shift: Option<(NodeId, f32, f32)>,
    unseeded_transition_nodes: Vec<NodeId>,
    deferred_redraw_delay: Option<std::time::Duration>,
}

#[derive(Default)]
struct FramePaintFlags {
    live_dialog_count: u32,
    live_neg_z_count: u32,
    tooltip_drawn_last_frame: bool,
    current_paint_viewport: LayoutRect,
    fallback_clear_color: Color,
}

#[derive(Default)]
struct SceneBuildScratch {
    retained_cache: RetainedPaintCache,
    paint_slots: PaintSlotTable,
    scratch_scene: Option<PaintScene>,
    slot_patch_scratch: Option<SlotPatchScratch>,
    subtree_visual_bounds: Vec<LayoutRect>,
}

#[derive(Default)]
struct SceneBuildTelemetry {
    perf_stats: SceneBuildPerfStats,
    pending_restyle_us: u64,
    last_phase_timings: SceneBuildPhaseTimings,
    phase_clock: Option<Arc<dyn Fn() -> u64 + Send + Sync>>,
}

#[derive(Default)]
struct CompositorAnimState {
    layers: LayerPropsTable,
    anims: CompositorAnimBatch,
    ui_scroll_anims: Vec<UiScrollAnim>,
    last_presented_at: Option<Timestamp>,
    last_commit_at: Option<Timestamp>,
    paint_query_mode: PaintQueryMode,
}

/// Consolidated incremental dirty, damage, scratch, telemetry, and compositor-anim state owned by `ViewTreeInner`.
#[derive(Default)]
pub(crate) struct DirtyTracker {
    damage: DamageTracker,
    invalidation: InvalidationState,
    frame_flags: FramePaintFlags,
    scratch: SceneBuildScratch,
    telemetry: SceneBuildTelemetry,
    compositor: CompositorAnimState,
}

fn upsert_ui_scroll_entry(
    list: &mut Vec<UiScrollAnim>,
    node_id: NodeId,
    spec: CompositorAnimSpec,
    last_applied: f32,
) {
    if let Some(existing) = list
        .iter_mut()
        .find(|e| e.node_id == node_id && e.spec.target == spec.target)
    {
        *existing = UiScrollAnim {
            node_id,
            spec,
            last_applied,
        };
    } else {
        list.push(UiScrollAnim {
            node_id,
            spec,
            last_applied,
        });
    }
}

impl DirtyTracker {
    pub(crate) fn reset(&mut self) {
        self.frame_flags.live_dialog_count = 0;
        self.frame_flags.live_neg_z_count = 0;
        self.invalidation.paint_dirty = PaintDirtyLevel::FullStructure;
        self.invalidation.dirty_paint_only_nodes.clear();
        self.invalidation.pending_scroll_shift = None;
        self.scratch.retained_cache.invalidate_all();
        self.scratch.paint_slots.clear();
        self.frame_flags.tooltip_drawn_last_frame = false;
        self.invalidation.a11y_sync = A11ySyncState::Dirty;
        self.scratch.subtree_visual_bounds.clear();
        self.invalidation.unseeded_transition_nodes.clear();
        self.invalidation.deferred_redraw_delay = None;
        self.compositor.layers.clear();
        self.compositor.anims.clear();
        self.compositor.ui_scroll_anims.clear();
    }

    #[inline]
    pub(crate) const fn is_interactive_paint_query(&self) -> bool {
        matches!(
            self.compositor.paint_query_mode,
            PaintQueryMode::Interactive
        )
    }

    #[inline]
    pub(crate) fn set_paint_query_mode(&mut self, mode: PaintQueryMode) {
        self.compositor.paint_query_mode = mode;
    }

    pub(crate) fn set_presented_timestamp(&mut self, at: Timestamp) {
        self.compositor.last_presented_at = Some(at);
    }

    pub(crate) fn set_commit_timestamp(&mut self, at: Timestamp) {
        self.compositor.last_commit_at = Some(at);
    }

    #[inline]
    pub(crate) fn last_presented_timestamp(&self) -> Timestamp {
        self.compositor.last_presented_at.unwrap_or_default()
    }

    #[inline]
    pub(crate) fn commit_or_presented_timestamp(&self) -> Timestamp {
        self.compositor
            .last_commit_at
            .or(self.compositor.last_presented_at)
            .unwrap_or_default()
    }

    pub(crate) fn upsert_compositor_anim(&mut self, spec: CompositorAnimSpec) {
        let is_scroll = matches!(spec.target, AnimTarget::ScrollX | AnimTarget::ScrollY);
        let idx = spec.layer_id.node_index();
        let lid = if is_scroll {
            self.compositor
                .ui_scroll_anims
                .retain(|e| !(e.node_id.index == idx && e.spec.target == spec.target));
            LayerId::scroll_content(idx)
        } else {
            LayerId(idx)
        };
        if self.compositor.layers.get(lid).is_none() {
            self.compositor.layers.upsert(LayerProps::identity(lid));
        }
        self.compositor.anims.upsert(CompositorAnimSpec {
            layer_id: lid,
            ..spec
        });
        self.mark_full_dirty();
    }

    pub(crate) fn record_compositor_base_affine(
        &mut self,
        id: NodeId,
        base_affine: Affine2,
        scroll: (f32, f32),
    ) {
        if self.compositor.anims.is_empty() {
            return;
        }
        if let Some(lp) = self.compositor.layers.get_mut(LayerId(id.index)) {
            lp.base_affine = if scroll.0 == 0.0 && scroll.1 == 0.0 {
                base_affine
            } else {
                base_affine * Affine2::translation(-scroll.0, -scroll.1)
            };
        }
        if let Some(lp) = self
            .compositor
            .layers
            .get_mut(LayerId::scroll_content(id.index))
        {
            lp.base_affine = base_affine;
        }
    }

    pub(crate) fn copy_compositor_commit(
        &self,
        layers: &mut LayerPropsTable,
        anims: &mut CompositorAnimBatch,
    ) {
        layers.copy_from_reusing_capacity(&self.compositor.layers);
        anims.copy_from_reusing_capacity(&self.compositor.anims);
    }

    #[inline]
    pub(crate) fn has_compositor_anims(&self) -> bool {
        !self.compositor.anims.is_empty()
    }

    #[inline]
    pub(crate) fn has_ui_scroll_anims(&self) -> bool {
        !self.compositor.ui_scroll_anims.is_empty()
    }

    #[inline]
    pub(crate) fn has_active_ui_scroll_anims(&self, at: Timestamp) -> bool {
        self.compositor
            .ui_scroll_anims
            .iter()
            .any(|a| !evaluate_anim(&a.spec, at).1)
    }

    #[inline]
    pub(crate) fn has_ui_scroll_for(&self, id: NodeId) -> bool {
        self.compositor
            .ui_scroll_anims
            .iter()
            .any(|a| a.node_id == id)
    }

    #[inline]
    pub(crate) fn has_compositor_anim_for(&self, id: NodeId) -> bool {
        !self.compositor.anims.is_empty() && self.compositor.anims.has_layer(LayerId(id.index))
    }

    #[inline]
    pub(crate) fn has_compositor_transform_for(&self, id: NodeId) -> bool {
        !self.compositor.anims.is_empty()
            && self.compositor.anims.has_transform_for(LayerId(id.index))
    }

    #[inline]
    pub(crate) fn has_compositor_scroll_for(&self, id: NodeId) -> bool {
        !self.compositor.anims.is_empty() && self.compositor.anims.has_scroll_for(LayerId(id.index))
    }

    #[inline]
    pub(crate) fn has_compositor_non_scroll_for(&self, id: NodeId) -> bool {
        !self.compositor.anims.is_empty()
            && self.compositor.anims.has_non_scroll_for(LayerId(id.index))
    }

    #[inline]
    pub(crate) fn has_compositor_opacity_for(&self, id: NodeId) -> bool {
        !self.compositor.anims.is_empty()
            && self.compositor.anims.has_opacity_for(LayerId(id.index))
    }

    pub(crate) fn compositor_scroll_node_indices(&self) -> Vec<u32> {
        let mut out = Vec::new();
        for spec in &self.compositor.anims.specs {
            if matches!(spec.target, AnimTarget::ScrollX | AnimTarget::ScrollY) {
                let idx = spec.layer_id.node_index();
                if !out.contains(&idx) {
                    out.push(idx);
                }
            }
        }
        out
    }

    pub(crate) fn has_active_compositor_anims(&self, at: Timestamp) -> bool {
        self.compositor.anims.has_active(at)
    }

    pub(crate) fn compositor_sample_for(&self, id: NodeId) -> Option<(Affine2, f32, (f32, f32))> {
        let lid = LayerId(id.index);
        if self.compositor.anims.is_empty() || !self.compositor.anims.has_layer(lid) {
            return None;
        }
        let at = self.compositor.last_presented_at.unwrap_or_default();
        let (tx, op, _) = self.compositor.anims.sample_layer(lid, at);
        let (_, _, sc) = self
            .compositor
            .anims
            .sample_layer(LayerId::scroll_content(id.index), at);
        Some((tx, op, sc))
    }

    fn drain_compositor_scroll(
        &mut self,
        id: NodeId,
        at: Timestamp,
        keep_active_on_ui: bool,
    ) -> Option<(Option<f32>, Option<f32>)> {
        let lid = LayerId(id.index);
        if !self.compositor.anims.has_scroll_for(lid) {
            return None;
        }
        let (mut dx, mut dy) = (None, None);
        for spec in &self.compositor.anims.specs {
            if spec.layer_id.node_index() != id.index {
                continue;
            }
            let slot = match spec.target {
                AnimTarget::ScrollX => &mut dx,
                AnimTarget::ScrollY => &mut dy,
                AnimTarget::TranslateX
                | AnimTarget::TranslateY
                | AnimTarget::ScaleX
                | AnimTarget::ScaleY
                | AnimTarget::RotateRad
                | AnimTarget::Opacity => continue,
            };
            let (v, done) = evaluate_anim(spec, at);
            if v.is_finite() {
                *slot = Some(v);
            }
            if keep_active_on_ui && !done {
                upsert_ui_scroll_entry(&mut self.compositor.ui_scroll_anims, id, *spec, 0.0);
            }
        }
        self.compositor.anims.remove_layer_scroll(lid);
        self.compositor
            .layers
            .remove_layer(LayerId::scroll_content(id.index));
        self.mark_full_dirty();
        Some((dx, dy))
    }

    pub(crate) fn take_compositor_scroll_offset(
        &mut self,
        id: NodeId,
        at: Timestamp,
    ) -> Option<(Option<f32>, Option<f32>)> {
        self.drain_compositor_scroll(id, at, false)
    }

    pub(crate) fn demote_compositor_scroll_to_ui(
        &mut self,
        id: NodeId,
        at: Timestamp,
    ) -> Option<(Option<f32>, Option<f32>)> {
        self.drain_compositor_scroll(id, at, true)
    }

    pub(crate) fn take_ui_scroll_deltas(
        &mut self,
        at: Timestamp,
    ) -> Vec<(NodeId, Option<f32>, Option<f32>)> {
        if self.compositor.ui_scroll_anims.is_empty() {
            return Vec::new();
        }
        let mut deltas = Vec::new();
        self.compositor.ui_scroll_anims.retain_mut(|entry| {
            let (v, done) = evaluate_anim(&entry.spec, at);
            if v.is_finite() {
                let d = v - entry.last_applied;
                if d.abs() > 1e-4 {
                    match entry.spec.target {
                        AnimTarget::ScrollX => deltas.push((entry.node_id, Some(d), None)),
                        AnimTarget::ScrollY => deltas.push((entry.node_id, None, Some(d))),
                        AnimTarget::TranslateX
                        | AnimTarget::TranslateY
                        | AnimTarget::ScaleX
                        | AnimTarget::ScaleY
                        | AnimTarget::RotateRad
                        | AnimTarget::Opacity => {}
                    }
                }
            }
            !done
        });
        deltas
    }

    pub(crate) fn advance_ui_scroll_applied(
        &mut self,
        id: NodeId,
        applied_dx: f32,
        applied_dy: f32,
    ) {
        for entry in &mut self.compositor.ui_scroll_anims {
            if entry.node_id != id {
                continue;
            }
            match entry.spec.target {
                AnimTarget::ScrollX => entry.last_applied += applied_dx,
                AnimTarget::ScrollY => entry.last_applied += applied_dy,
                AnimTarget::TranslateX
                | AnimTarget::TranslateY
                | AnimTarget::ScaleX
                | AnimTarget::ScaleY
                | AnimTarget::RotateRad
                | AnimTarget::Opacity => {}
            }
        }
    }

    pub(crate) fn stop_ui_scroll_for(
        &mut self,
        id: NodeId,
        at: Timestamp,
    ) -> Option<(Option<f32>, Option<f32>)> {
        let mut found = false;
        let (mut dx, mut dy) = (None, None);
        self.compositor.ui_scroll_anims.retain(|entry| {
            if entry.node_id != id {
                return true;
            }
            found = true;
            let (v, _) = evaluate_anim(&entry.spec, at);
            if v.is_finite() {
                let d = v - entry.last_applied;
                if d.abs() > 1e-4 {
                    match entry.spec.target {
                        AnimTarget::ScrollX => dx = Some(d),
                        AnimTarget::ScrollY => dy = Some(d),
                        AnimTarget::TranslateX
                        | AnimTarget::TranslateY
                        | AnimTarget::ScaleX
                        | AnimTarget::ScaleY
                        | AnimTarget::RotateRad
                        | AnimTarget::Opacity => {}
                    }
                }
            }
            false
        });
        if dx.is_some() || dy.is_some() {
            self.mark_full_dirty();
        }
        found.then_some((dx, dy))
    }

    pub(crate) fn tag_compositor_layer_range(
        &self,
        layer: Option<LayerId>,
        start: usize,
        scene: &mut PaintScene,
    ) {
        let Some(lid) = layer else {
            return;
        };
        let end = scene.primitives.len();
        if end <= start {
            return;
        }
        if scene.prim_layer_ids.len() < end {
            scene.prim_layer_ids.resize(end, None);
        }
        for slot in &mut scene.prim_layer_ids[start..end] {
            if slot.is_none() {
                *slot = Some(lid);
            }
        }
    }

    pub(crate) fn tag_compositor_self_range(
        &self,
        id: NodeId,
        start: usize,
        scene: &mut PaintScene,
    ) {
        if self.has_compositor_non_scroll_for(id) {
            self.tag_compositor_layer_range(Some(LayerId(id.index)), start, scene);
        }
    }

    pub(crate) fn tag_compositor_scroll_range(
        &self,
        id: NodeId,
        start: usize,
        scene: &mut PaintScene,
    ) {
        if self.has_compositor_scroll_for(id) {
            self.tag_compositor_layer_range(Some(LayerId::scroll_content(id.index)), start, scene);
        }
    }

    pub(crate) fn clear_compositor_layer(&mut self, id: NodeId) {
        let lid = LayerId(id.index);
        let removed_anim = self.compositor.anims.has_layer(lid);
        if removed_anim {
            self.compositor.anims.remove_layer(lid);
        }
        let ui_before = self.compositor.ui_scroll_anims.len();
        self.compositor.ui_scroll_anims.retain(|e| e.node_id != id);
        let removed_ui = self.compositor.ui_scroll_anims.len() != ui_before;
        let r1 = self.compositor.layers.remove_layer(lid);
        let r2 = self
            .compositor
            .layers
            .remove_layer(LayerId::scroll_content(id.index));
        if removed_anim || removed_ui || r1 || r2 {
            self.mark_full_dirty();
        }
    }

    pub(crate) fn set_memory_budget(&mut self, budget: krui_scene::ResolvedMemoryBudget) {
        self.scratch.retained_cache.set_memory_budget(budget);
    }

    #[inline]
    pub(crate) fn is_paint_dirty(&self) -> bool {
        self.invalidation.paint_dirty != PaintDirtyLevel::Clean
    }

    #[inline]
    pub(crate) fn is_scene_structure_dirty(&self) -> bool {
        self.invalidation.paint_dirty == PaintDirtyLevel::FullStructure
    }

    #[inline]
    pub(crate) fn has_dirty_paint_only_nodes(&self) -> bool {
        !self.invalidation.dirty_paint_only_nodes.is_empty()
    }

    #[inline]
    pub(crate) fn pending_scroll_shift(&self) -> Option<(NodeId, f32, f32)> {
        self.invalidation.pending_scroll_shift
    }

    #[inline]
    pub(crate) fn tooltip_drawn_last_frame(&self) -> bool {
        self.frame_flags.tooltip_drawn_last_frame
    }

    #[inline]
    pub(crate) fn set_tooltip_drawn_last_frame(&mut self, drawn: bool) {
        self.frame_flags.tooltip_drawn_last_frame = drawn;
    }

    #[inline]
    pub(crate) fn current_paint_viewport(&self) -> LayoutRect {
        self.frame_flags.current_paint_viewport
    }

    #[inline]
    pub(crate) fn set_current_paint_viewport(&mut self, vp: LayoutRect) {
        self.frame_flags.current_paint_viewport = vp;
    }

    #[inline]
    pub(crate) const fn fallback_clear_color(&self) -> Color {
        self.frame_flags.fallback_clear_color
    }

    #[inline]
    pub(crate) fn set_fallback_clear_color(&mut self, color: Color) {
        self.frame_flags.fallback_clear_color = color;
    }

    #[inline]
    pub(crate) fn has_live_dialogs(&self) -> bool {
        self.frame_flags.live_dialog_count > 0
    }

    #[inline]
    pub(crate) fn has_live_neg_z(&self) -> bool {
        self.frame_flags.live_neg_z_count > 0
    }

    pub(crate) fn apply_stacking_delta(&mut self, delta: StackingCounterDelta) {
        debug_assert!(
            delta.dialog >= 0 || self.frame_flags.live_dialog_count >= delta.dialog.unsigned_abs(),
            "live_dialog_count underflow: current={}, delta={}",
            self.frame_flags.live_dialog_count,
            delta.dialog
        );
        debug_assert!(
            delta.neg_z >= 0 || self.frame_flags.live_neg_z_count >= delta.neg_z.unsigned_abs(),
            "live_neg_z_count underflow: current={}, delta={}",
            self.frame_flags.live_neg_z_count,
            delta.neg_z
        );
        self.frame_flags.live_dialog_count = self
            .frame_flags
            .live_dialog_count
            .saturating_add_signed(delta.dialog);
        self.frame_flags.live_neg_z_count = self
            .frame_flags
            .live_neg_z_count
            .saturating_add_signed(delta.neg_z);
    }

    #[inline]
    pub(crate) fn subtree_visual_bounds(&self, id: NodeId) -> LayoutRect {
        self.scratch
            .subtree_visual_bounds
            .get(id.index as usize)
            .copied()
            .unwrap_or_default()
    }

    #[inline]
    pub(crate) fn clear_subtree_visual_bounds(&mut self, id: NodeId) {
        if let Some(slot) = self
            .scratch
            .subtree_visual_bounds
            .get_mut(id.index as usize)
        {
            *slot = LayoutRect::default();
        }
    }

    #[inline]
    pub(crate) fn set_subtree_visual_bounds(&mut self, id: NodeId, bounds: LayoutRect) {
        let idx = id.index as usize;
        if idx >= self.scratch.subtree_visual_bounds.len() {
            self.scratch
                .subtree_visual_bounds
                .resize(idx + 1, LayoutRect::default());
        }
        if let Some(slot) = self.scratch.subtree_visual_bounds.get_mut(idx) {
            *slot = bounds;
        }
    }

    pub(crate) fn clear_after_frame(&mut self) {
        self.invalidation.paint_dirty = PaintDirtyLevel::Clean;
        self.invalidation.dirty_paint_only_nodes.clear();
        self.invalidation.pending_scroll_shift = None;
    }

    pub(crate) fn mark_full_dirty(&mut self) {
        self.invalidation.paint_dirty = PaintDirtyLevel::FullStructure;
        self.invalidation.a11y_sync = A11ySyncState::Dirty;
        self.invalidation.pending_scroll_shift = None;
        self.invalidation.dirty_paint_only_nodes.clear();
        self.scratch.retained_cache.invalidate_all();
    }

    #[inline]
    pub(crate) fn mark_restyle_paint_dirty(&mut self) {
        if self.invalidation.paint_dirty == PaintDirtyLevel::Clean {
            self.invalidation.paint_dirty = PaintDirtyLevel::PaintOnly;
        }
    }

    pub(crate) fn mark_hover_tooltip_dirty(&mut self, has_active_tooltip_target: bool) {
        if self.frame_flags.tooltip_drawn_last_frame || has_active_tooltip_target {
            self.invalidation.paint_dirty = PaintDirtyLevel::FullStructure;
        }
    }

    pub(crate) fn mark_node_structure_dirty(&mut self, id: NodeId) {
        self.invalidation.paint_dirty = PaintDirtyLevel::FullStructure;
        self.invalidation.a11y_sync = A11ySyncState::Dirty;
        self.invalidation.pending_scroll_shift = None;
        self.scratch.retained_cache.remove_node(id);
    }

    #[inline]
    pub(crate) fn mark_a11y_dirty(&mut self) {
        self.invalidation.a11y_sync = A11ySyncState::Dirty;
    }

    #[inline]
    pub(crate) fn clear_a11y_dirty(&mut self) {
        self.invalidation.a11y_sync = A11ySyncState::Clean;
    }

    #[inline]
    pub(crate) const fn is_a11y_dirty(&self) -> bool {
        matches!(self.invalidation.a11y_sync, A11ySyncState::Dirty)
    }

    pub(crate) fn mark_node_paint_only_dirty(&mut self, id: NodeId) {
        if self.invalidation.paint_dirty == PaintDirtyLevel::FullStructure {
            return;
        }
        if self.invalidation.pending_scroll_shift.is_some() {
            self.mark_full_dirty();
            return;
        }
        self.invalidation.paint_dirty = PaintDirtyLevel::PaintOnly;
        if !self.invalidation.dirty_paint_only_nodes.contains(&id) {
            if self.invalidation.dirty_paint_only_nodes.len() < MAX_PAINT_ONLY_DIRTY_NODES {
                self.invalidation.dirty_paint_only_nodes.push(id);
            } else {
                self.invalidation.paint_dirty = PaintDirtyLevel::FullStructure;
                self.invalidation.dirty_paint_only_nodes.clear();
            }
        }
    }

    pub(crate) fn mark_scroll_dirty(
        &mut self,
        id: NodeId,
        delta_scroll_x: f32,
        delta_scroll_y: f32,
    ) {
        if !delta_scroll_x.is_finite()
            || !delta_scroll_y.is_finite()
            || self.invalidation.paint_dirty == PaintDirtyLevel::FullStructure
            || !self.invalidation.dirty_paint_only_nodes.is_empty()
        {
            self.mark_full_dirty();
            return;
        }
        if self.invalidation.paint_dirty == PaintDirtyLevel::Clean {
            self.invalidation.paint_dirty = PaintDirtyLevel::PaintOnly;
        }
        match self.invalidation.pending_scroll_shift {
            None => {
                self.invalidation.pending_scroll_shift =
                    Some((id, -delta_scroll_x, -delta_scroll_y));
            }
            Some((prev_id, px, py)) if prev_id == id => {
                self.invalidation.pending_scroll_shift =
                    Some((id, px - delta_scroll_x, py - delta_scroll_y));
            }
            _ => {
                self.invalidation.pending_scroll_shift = None;
                self.invalidation.paint_dirty = PaintDirtyLevel::FullStructure;
            }
        }
    }
}
