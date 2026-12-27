//! `ViewTreeInner` dirty-tracking facade and `build_paint_scene_with_damage_into` orchestration.

use crate::scene::{FrameDamageOutput, PaintScene, SceneBuildPerfStats, SceneBuildPhaseTimings};
use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::paint::{emit_scrollbar_thumb, relayout_roots_if_dirty, ScrollbarThumbSpec};
use crate::view_tree::paint_canvas::refresh_dirty_canvases;
use crate::view_tree::paint_scene::retained_cache::sync_node_stacking_counters_inner;
use crate::view_tree::paint_scene::scroll_shift_guard::compute_safe_scroll_shift;
use crate::view_tree::paint_scene::slot_patch::try_fast_patch_nodes;
use crate::view_tree::select_popup::emit_select_popup_overlay;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color};

#[cfg(not(target_arch = "wasm32"))]
pub(crate) type ProbeStamp = std::time::Instant;
#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy)]
pub(crate) struct ProbeStamp;

#[inline]
pub(crate) fn probe_now() -> ProbeStamp {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::Instant::now()
    }
    #[cfg(target_arch = "wasm32")]
    {
        ProbeStamp
    }
}

#[inline]
pub(crate) fn probe_elapsed_us(t0: ProbeStamp) -> u64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        t0.elapsed().as_micros() as u64
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = t0;
        0
    }
}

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
        inner.style.reset_perf_counters();
        inner.text_engine.reset_perf_counters();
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
        let tp = probe_now();
        let out = assemble_scene_damage(&mut inner, did_relayout, viewport_w, viewport_h, scene);
        let paint_us = probe_elapsed_us(tp);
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

#[derive(Clone, Copy)]
pub(crate) enum RestyleKind {
    Initial,
    Incremental {
        dmg: krui_css_engine::StyleDamage,
        content_or_pseudo_changed: bool,
    },
}

#[derive(Clone, Copy)]
pub(crate) struct PrevNodePaintFlags(u8);

impl PrevNodePaintFlags {
    pub(crate) const EMPTY: Self = Self(0);
    const PARENT_IS_FG: u8 = 1 << 0;
    const CREATED_SC: u8 = 1 << 1;
    const HAD_GROUP_OPACITY: u8 = 1 << 2;

    #[inline]
    pub(crate) const fn with_parent_fg(self, on: bool) -> Self {
        Self(if on {
            self.0 | Self::PARENT_IS_FG
        } else {
            self.0
        })
    }

    #[inline]
    pub(crate) const fn with_created_sc(self, on: bool) -> Self {
        Self(if on {
            self.0 | Self::CREATED_SC
        } else {
            self.0
        })
    }

    #[inline]
    pub(crate) const fn with_group_opacity(self, on: bool) -> Self {
        Self(if on {
            self.0 | Self::HAD_GROUP_OPACITY
        } else {
            self.0
        })
    }

    #[inline]
    const fn parent_is_fg(self) -> bool {
        (self.0 & Self::PARENT_IS_FG) != 0
    }

    #[inline]
    const fn created_sc(self) -> bool {
        (self.0 & Self::CREATED_SC) != 0
    }

    #[inline]
    const fn had_group_opacity(self) -> bool {
        (self.0 & Self::HAD_GROUP_OPACITY) != 0
    }
}

pub(crate) fn finalize_stylo_node_dirty(
    inner: &mut ViewTreeInner,
    vid: NodeId,
    restyle: RestyleKind,
    prev_state: PrevNodePaintFlags,
) {
    let next_sc = crate::view_tree::paint_scene::retained_cache::node_creates_sc(
        inner,
        vid,
        prev_state.parent_is_fg(),
    )
    .unwrap_or(false);
    let next_group_op = inner
        .node(vid)
        .is_some_and(|n| n.style.paint.opacity < 0.999);
    let paint_only_eligible = matches!(
        restyle,
        RestyleKind::Incremental {
            dmg: krui_css_engine::StyleDamage::Repaint,
            content_or_pseudo_changed: false,
        }
    );
    if paint_only_eligible
        && prev_state.created_sc() == next_sc
        && prev_state.had_group_opacity() == next_group_op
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
