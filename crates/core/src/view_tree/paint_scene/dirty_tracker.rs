//! Encapsulated dirty flags, damage tracker, retained subtree cache, paint slots, and stacking counters.

mod ops;

use crate::scene::{PaintScene, SceneBuildPerfStats, SceneBuildPhaseTimings};
use crate::view_tree::paint_scene::damage_tracker::DamageTracker;
use crate::view_tree::paint_scene::retained_cache::RetainedPaintCache;
use crate::view_tree::paint_scene::slot_patch::PaintSlotTable;
use crate::view_tree::NodeId;
use krui_layout::LayoutRect;

const MAX_PAINT_ONLY_DIRTY_NODES: usize = 256;

/// Tracks whether AccessKit accessibility descriptors and focus order need regeneration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum A11ySyncState {
    #[default]
    Dirty,
    Clean,
}

/// Signed delta for live `<dialog>` and negative `z-index` stacking counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StackingCounterDelta {
    pub(crate) dialog: i32,
    pub(crate) neg_z: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PaintDirtyLevel {
    #[default]
    Clean,
    PaintOnly,
    FullStructure,
}

/// Consolidated incremental dirty, damage, cache, slot, and stacking-counter state owned by `ViewTreeInner`.
#[derive(Default)]
pub(crate) struct DirtyTracker {
    damage: DamageTracker,
    live_dialog_count: u32,
    live_neg_z_count: u32,
    paint_dirty: PaintDirtyLevel,
    tooltip_drawn_last_frame: bool,
    a11y_sync: A11ySyncState,
    dirty_paint_only_nodes: Vec<NodeId>,
    pending_scroll_shift: Option<(NodeId, f32, f32)>,
    current_paint_viewport: LayoutRect,
    retained_cache: RetainedPaintCache,
    paint_slots: PaintSlotTable,
    perf_stats: SceneBuildPerfStats,
    pending_restyle_us: u64,
    last_phase_timings: SceneBuildPhaseTimings,
    scratch_scene: Option<PaintScene>,
    subtree_visual_bounds: Vec<LayoutRect>,
    unseeded_transition_nodes: Vec<NodeId>,
    deferred_redraw_delay: Option<std::time::Duration>,
}

impl DirtyTracker {
    pub(crate) fn reset(&mut self) {
        self.live_dialog_count = 0;
        self.live_neg_z_count = 0;
        self.paint_dirty = PaintDirtyLevel::FullStructure;
        self.dirty_paint_only_nodes.clear();
        self.pending_scroll_shift = None;
        self.retained_cache.invalidate_all();
        self.paint_slots.clear();
        self.tooltip_drawn_last_frame = false;
        self.a11y_sync = A11ySyncState::Dirty;
        self.subtree_visual_bounds.clear();
        self.unseeded_transition_nodes.clear();
        self.deferred_redraw_delay = None;
    }

    pub(crate) fn set_memory_budget(&mut self, budget: crate::scene::ResolvedMemoryBudget) {
        self.retained_cache.set_memory_budget(budget);
    }

    #[inline]
    pub(crate) fn is_paint_dirty(&self) -> bool {
        self.paint_dirty != PaintDirtyLevel::Clean
    }

    #[inline]
    pub(crate) fn is_scene_structure_dirty(&self) -> bool {
        self.paint_dirty == PaintDirtyLevel::FullStructure
    }

    #[inline]
    pub(crate) fn has_dirty_paint_only_nodes(&self) -> bool {
        !self.dirty_paint_only_nodes.is_empty()
    }

    #[inline]
    pub(crate) fn pending_scroll_shift(&self) -> Option<(NodeId, f32, f32)> {
        self.pending_scroll_shift
    }

    #[inline]
    pub(crate) fn tooltip_drawn_last_frame(&self) -> bool {
        self.tooltip_drawn_last_frame
    }

    #[inline]
    pub(crate) fn set_tooltip_drawn_last_frame(&mut self, drawn: bool) {
        self.tooltip_drawn_last_frame = drawn;
    }

    #[inline]
    pub(crate) fn current_paint_viewport(&self) -> LayoutRect {
        self.current_paint_viewport
    }

    #[inline]
    pub(crate) fn set_current_paint_viewport(&mut self, vp: LayoutRect) {
        self.current_paint_viewport = vp;
    }

    #[inline]
    pub(crate) fn has_live_dialogs(&self) -> bool {
        self.live_dialog_count > 0
    }

    #[inline]
    pub(crate) fn has_live_neg_z(&self) -> bool {
        self.live_neg_z_count > 0
    }

    pub(crate) fn apply_stacking_delta(&mut self, delta: StackingCounterDelta) {
        debug_assert!(
            delta.dialog >= 0 || self.live_dialog_count >= delta.dialog.unsigned_abs(),
            "live_dialog_count underflow: current={}, delta={}",
            self.live_dialog_count,
            delta.dialog
        );
        debug_assert!(
            delta.neg_z >= 0 || self.live_neg_z_count >= delta.neg_z.unsigned_abs(),
            "live_neg_z_count underflow: current={}, delta={}",
            self.live_neg_z_count,
            delta.neg_z
        );
        self.live_dialog_count = self.live_dialog_count.saturating_add_signed(delta.dialog);
        self.live_neg_z_count = self.live_neg_z_count.saturating_add_signed(delta.neg_z);
    }

    #[inline]
    pub(crate) fn subtree_visual_bounds(&self, id: NodeId) -> LayoutRect {
        self.subtree_visual_bounds
            .get(id.index as usize)
            .copied()
            .unwrap_or_default()
    }

    #[inline]
    pub(crate) fn clear_subtree_visual_bounds(&mut self, id: NodeId) {
        if let Some(slot) = self.subtree_visual_bounds.get_mut(id.index as usize) {
            *slot = LayoutRect::default();
        }
    }

    #[inline]
    pub(crate) fn set_subtree_visual_bounds(&mut self, id: NodeId, bounds: LayoutRect) {
        let idx = id.index as usize;
        if idx >= self.subtree_visual_bounds.len() {
            self.subtree_visual_bounds
                .resize(idx + 1, LayoutRect::default());
        }
        if let Some(slot) = self.subtree_visual_bounds.get_mut(idx) {
            *slot = bounds;
        }
    }

    pub(crate) fn clear_after_frame(&mut self) {
        self.paint_dirty = PaintDirtyLevel::Clean;
        self.dirty_paint_only_nodes.clear();
        self.pending_scroll_shift = None;
    }

    pub(crate) fn mark_full_dirty(&mut self) {
        self.paint_dirty = PaintDirtyLevel::FullStructure;
        self.a11y_sync = A11ySyncState::Dirty;
        self.pending_scroll_shift = None;
        self.dirty_paint_only_nodes.clear();
        self.retained_cache.invalidate_all();
    }

    #[inline]
    pub(crate) fn mark_restyle_paint_dirty(&mut self) {
        if self.paint_dirty == PaintDirtyLevel::Clean {
            self.paint_dirty = PaintDirtyLevel::PaintOnly;
        }
    }

    pub(crate) fn mark_hover_tooltip_dirty(&mut self, has_active_tooltip_target: bool) {
        if self.tooltip_drawn_last_frame || has_active_tooltip_target {
            self.paint_dirty = PaintDirtyLevel::FullStructure;
        }
    }

    pub(crate) fn mark_node_structure_dirty(&mut self, id: NodeId) {
        self.paint_dirty = PaintDirtyLevel::FullStructure;
        self.a11y_sync = A11ySyncState::Dirty;
        self.pending_scroll_shift = None;
        self.retained_cache.remove_node(id);
    }

    #[inline]
    pub(crate) fn mark_a11y_dirty(&mut self) {
        self.a11y_sync = A11ySyncState::Dirty;
    }

    #[inline]
    pub(crate) fn clear_a11y_dirty(&mut self) {
        self.a11y_sync = A11ySyncState::Clean;
    }

    #[inline]
    pub(crate) const fn is_a11y_dirty(&self) -> bool {
        matches!(self.a11y_sync, A11ySyncState::Dirty)
    }

    pub(crate) fn mark_node_paint_only_dirty(&mut self, id: NodeId) {
        if self.paint_dirty == PaintDirtyLevel::FullStructure {
            return;
        }
        self.paint_dirty = PaintDirtyLevel::PaintOnly;
        self.pending_scroll_shift = None;
        if !self.dirty_paint_only_nodes.contains(&id) {
            if self.dirty_paint_only_nodes.len() < MAX_PAINT_ONLY_DIRTY_NODES {
                self.dirty_paint_only_nodes.push(id);
            } else {
                self.paint_dirty = PaintDirtyLevel::FullStructure;
                self.dirty_paint_only_nodes.clear();
            }
        }
    }

    pub(crate) fn mark_scroll_dirty(
        &mut self,
        id: NodeId,
        delta_scroll_x: f32,
        delta_scroll_y: f32,
    ) {
        if self.paint_dirty == PaintDirtyLevel::Clean {
            self.paint_dirty = PaintDirtyLevel::PaintOnly;
        }
        if !delta_scroll_x.is_finite()
            || !delta_scroll_y.is_finite()
            || self.paint_dirty == PaintDirtyLevel::FullStructure
            || !self.dirty_paint_only_nodes.is_empty()
        {
            self.pending_scroll_shift = None;
            if !delta_scroll_x.is_finite() || !delta_scroll_y.is_finite() {
                self.paint_dirty = PaintDirtyLevel::FullStructure;
            }
            return;
        }
        match self.pending_scroll_shift {
            None => {
                self.pending_scroll_shift = Some((id, -delta_scroll_x, -delta_scroll_y));
            }
            Some((prev_id, px, py)) if prev_id == id => {
                self.pending_scroll_shift = Some((id, px - delta_scroll_x, py - delta_scroll_y));
            }
            _ => {
                self.pending_scroll_shift = None;
                self.paint_dirty = PaintDirtyLevel::FullStructure;
            }
        }
    }
}
