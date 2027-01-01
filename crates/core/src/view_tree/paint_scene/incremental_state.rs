//! `ViewTreeInner` dirty-tracking facade and `build_paint_scene_with_damage_into` orchestration.

use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::paint::{ScrollbarThumbSpec, emit_scrollbar_thumb, relayout_roots_if_dirty};
use crate::view_tree::paint_canvas::refresh_dirty_canvases;
use crate::view_tree::paint_scene::scroll_shift_guard::compute_safe_scroll_shift;
use crate::view_tree::paint_scene::slot_patch::try_fast_patch_nodes;
use crate::view_tree::select_popup::emit_select_popup_overlay;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_scene::{FrameDamageOutput, PaintScene, SceneBuildPerfStats, SceneBuildPhaseTimings};
use krui_style::LayoutRect;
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
    pub(crate) fn has_pending_token_canvases(&self) -> bool {
        self.dom.sparse().canvases.iter().any(|(&nid, cv)| {
            matches!(
                &cv.canvas_mode,
                krui_ui_types::CanvasRedrawMode::Token(tok) if tok.generation() != cv.last_token_gen
            ) && crate::view_tree::paint_canvas::is_canvas_node_visible_for_redraw(self, nid)
        })
    }

    #[inline]
    pub(crate) fn is_paint_dirty(&self) -> bool {
        self.dirty.is_paint_dirty() || self.has_pending_token_canvases()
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

fn commit_scroll_delta_clamped(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    dx: Option<f32>,
    dy: Option<f32>,
) -> ((f32, f32), (f32, f32)) {
    let max_x = crate::view_tree::style_bridge::world_geom::compute_max_scroll_x(inner, node_id);
    let max_y = crate::view_tree::style_bridge::world_geom::compute_max_scroll_y(inner, node_id);
    let sc = inner.ensure_scroll(node_id);
    sc.cached_max_scroll_x = max_x;
    sc.cached_max_scroll_y = max_y;
    let (mut applied_dx, mut applied_dy) = (0.0_f32, 0.0_f32);
    if let Some(x) = dx.filter(|v| v.is_finite()) {
        let nx = (sc.scroll_x + x).clamp(0.0, max_x);
        if nx.is_finite() {
            applied_dx = nx - sc.scroll_x;
            sc.scroll_x = nx;
        }
    }
    if let Some(y) = dy.filter(|v| v.is_finite()) {
        let ny = (sc.scroll_y + y).clamp(0.0, max_y);
        if ny.is_finite() {
            applied_dy = ny - sc.scroll_y;
            sc.scroll_y = ny;
        }
    }
    ((sc.scroll_x, sc.scroll_y), (applied_dx, applied_dy))
}

fn node_creates_fixed_trapping_layer(inner: &ViewTreeInner, nid: NodeId) -> bool {
    let Some(n) = inner.node(nid) else {
        return false;
    };
    if !n.has_fixed_or_top_layer_descendant() {
        return false;
    }
    let ep = inner.active_transition_paint(nid, n.style.paint);
    let has_3d = ep.standalone_transform.perspective_px.is_some()
        || ep.standalone_transform.preserve_3d
        || crate::view_tree::style_bridge::perspective_geom::planar_has_perspective(
            ep.effective_mat4_for_rect(
                n.world_rect.x,
                n.world_rect.y,
                n.world_rect.width,
                n.world_rect.height,
            ),
        );
    ep.opacity < 0.999
        || inner.dirty.has_compositor_opacity_for(nid)
        || !ep.filter.is_identity()
        || (ep.backdrop_blur_px.is_finite() && ep.backdrop_blur_px > 0.0)
        || ep.clip_path.is_some()
        || has_3d
}

fn subtree_cannot_compositor_scroll(inner: &ViewTreeInner, scroller_id: NodeId) -> bool {
    let Some(root) = inner.node(scroller_id) else {
        return false;
    };
    let limit = inner.dom.nodes().len();
    let mut stack: Vec<(NodeId, bool)> = root.children.iter().map(|&id| (id, false)).collect();
    let mut seen = 0_usize;
    while let Some((cid, inside_inner_scroll)) = stack.pop()
        && seen < limit
    {
        seen += 1;
        let Some(n) = inner.node(cid) else {
            continue;
        };
        if !n.alive()
            || n.style.layout.display == krui_style::DisplayMode::None
            || n.style.layout.position == krui_style::PositionMode::Fixed
            || crate::view_tree::style_bridge::semantic_visibility::is_node_semantically_hidden(
                inner, cid,
            )
        {
            continue;
        }
        if (!inside_inner_scroll && n.style.layout.position == krui_style::PositionMode::Sticky)
            || node_creates_fixed_trapping_layer(inner, cid)
        {
            return true;
        }
        let next_inside = inside_inner_scroll || n.style.layout.is_scroll_container();
        if !next_inside || n.has_fixed_or_top_layer_descendant() {
            stack.extend(n.children.iter().map(|&id| (id, next_inside)));
        }
    }
    false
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

    /// Sets the fallback clear color used when no root CSS background is resolved.
    pub fn set_fallback_clear_color(&mut self, color: Color) {
        let mut inner = self.inner.borrow_mut();
        inner.dirty.set_fallback_clear_color(color);
        inner.mark_dirty();
    }

    /// Records the timestamp of the last presented frame for closed-form input/IME/a11y sync (I2).
    pub fn set_presented_timestamp(&mut self, at: krui_ui_types::Timestamp) {
        self.inner.borrow_mut().dirty.set_presented_timestamp(at);
    }

    pub(crate) fn set_commit_timestamp(&mut self, at: krui_ui_types::Timestamp) {
        self.inner.borrow_mut().dirty.set_commit_timestamp(at);
    }

    /// Registers a closed-form compositor animation spec for a node layer (I2, I12).
    pub fn start_compositor_anim(&mut self, spec: krui_scene::CompositorAnimSpec) {
        let mut inner = self.inner.borrow_mut();
        inner.dirty.upsert_compositor_anim(spec);
        if matches!(
            spec.target,
            krui_scene::AnimTarget::TranslateX
                | krui_scene::AnimTarget::TranslateY
                | krui_scene::AnimTarget::ScaleX
                | krui_scene::AnimTarget::ScaleY
                | krui_scene::AnimTarget::RotateRad
        ) {
            inner
                .dom
                .mark_unbounded_visual_for_index(spec.layer_id.node_index());
        }
    }

    /// Advances any UI-lane scroll animations demoted from compositor scroll (e.g. sticky descendants).
    pub fn tick_ui_scroll_anims(&mut self, now: krui_ui_types::Timestamp) -> bool {
        let mut inner = self.inner.borrow_mut();
        tick_ui_scroll_anims_inner(&mut inner, now)
    }

    /// Returns `true` while any demoted UI-lane scroll animation remains active at `now`.
    #[must_use]
    pub fn has_active_ui_scroll_anims(&self, now: krui_ui_types::Timestamp) -> bool {
        self.inner.borrow().dirty.has_active_ui_scroll_anims(now)
    }

    /// Stops any active compositor or demoted UI-lane scroll inertia on `node_id` at the last
    /// presented timestamp with 0.0px jump and commits the exact offset into `ScrollState` (I2).
    pub fn stop_compositor_scroll_inertia(&mut self, node_id: NodeId) -> Option<(f32, f32)> {
        let mut inner = self.inner.borrow_mut();
        let at = inner.dirty.last_presented_timestamp();
        let comp = inner.dirty.take_compositor_scroll_offset(node_id, at);
        let ui = inner.dirty.stop_ui_scroll_for(node_id, at);
        let (dx, dy) = match (comp, ui) {
            (Some((cx, cy)), Some((ux, uy))) => (cx.or(ux), cy.or(uy)),
            (Some(c), None) => c,
            (None, Some(u)) => u,
            (None, None) => return None,
        };
        let (pos, _) = commit_scroll_delta_clamped(&mut inner, node_id, dx, dy);
        Some(pos)
    }

    /// Stops active compositor or demoted UI-lane scroll inertia on any hit scroll container at `(x, y)` (I2).
    pub fn stop_scroll_inertia_at_point(&mut self, x: f32, y: f32) -> bool {
        let mut inner = self.inner.borrow_mut();
        if !inner.dirty.has_compositor_anims() && !inner.dirty.has_ui_scroll_anims() {
            return false;
        }
        let at = inner.dirty.last_presented_timestamp();
        let mut cur = crate::view_tree::hit_test::hit_test_any_node(&inner, x, y);
        let mut stopped = false;
        while let Some(nid) = cur {
            let comp = if inner.dirty.has_compositor_scroll_for(nid) {
                inner.dirty.take_compositor_scroll_offset(nid, at)
            } else {
                None
            };
            let ui = if inner.dirty.has_ui_scroll_for(nid) {
                inner.dirty.stop_ui_scroll_for(nid, at)
            } else {
                None
            };
            let merged = match (comp, ui) {
                (Some((cx, cy)), Some((ux, uy))) => Some((cx.or(ux), cy.or(uy))),
                (Some(c), None) => Some(c),
                (None, Some(u)) => Some(u),
                (None, None) => None,
            };
            if let Some((dx, dy)) = merged {
                let _ = commit_scroll_delta_clamped(&mut inner, nid, dx, dy);
                stopped = true;
            }
            if crate::view_tree::style_bridge::stacking_env::is_top_layer_node(&inner, nid)
                || inner
                    .node(nid)
                    .is_some_and(|n| n.style.layout.position == krui_style::PositionMode::Fixed)
            {
                break;
            }
            cur = inner.node(nid).and_then(|n| n.parent);
        }
        stopped
    }

    /// Copies committed compositor layers and animation specs into caller-owned reusable buffers.
    pub fn copy_compositor_commit(
        &self,
        layers: &mut krui_scene::LayerPropsTable,
        anims: &mut krui_scene::CompositorAnimBatch,
    ) {
        let inner = self.inner.borrow();
        inner.dirty.copy_compositor_commit(layers, anims);
        if layers.is_empty() || anims.is_empty() {
            return;
        }
        let nodes = inner.dom.nodes();
        for lp in &mut layers.layers {
            let idx = lp.layer_id.node_index();
            if lp.layer_id.is_scroll_content() && anims.has_non_scroll_for(krui_scene::LayerId(idx))
            {
                lp.parent_layer_id = Some(krui_scene::LayerId(idx));
                lp.stops_ancestor_scroll = false;
                continue;
            }
            let Some(own_node) = nodes.get(idx as usize) else {
                lp.parent_layer_id = None;
                lp.stops_ancestor_scroll = false;
                continue;
            };
            if crate::view_tree::style_bridge::stacking_env::is_top_layer_node(&inner, own_node.id)
            {
                lp.parent_layer_id = None;
                lp.stops_ancestor_scroll = false;
                continue;
            }
            let mut skip_scroll = own_node.style.layout.position == krui_style::PositionMode::Fixed;
            let mut parent_lid = None;
            let mut cur = own_node.parent;
            for _ in 0..nodes.len() {
                let Some(anc) = cur else {
                    break;
                };
                if !skip_scroll && anims.has_scroll_for(krui_scene::LayerId(anc.index)) {
                    parent_lid = Some(krui_scene::LayerId::scroll_content(anc.index));
                    break;
                }
                if anims.has_non_scroll_for(krui_scene::LayerId(anc.index)) {
                    parent_lid = Some(krui_scene::LayerId(anc.index));
                    break;
                }
                if crate::view_tree::style_bridge::stacking_env::is_top_layer_node(&inner, anc) {
                    break;
                }
                if let Some(anc_node) = nodes.get(anc.index as usize) {
                    if anc_node.style.layout.position == krui_style::PositionMode::Fixed {
                        skip_scroll = true;
                    }
                    cur = anc_node.parent;
                } else {
                    break;
                }
            }
            lp.parent_layer_id = parent_lid;
            lp.stops_ancestor_scroll = skip_scroll;
        }
    }

    /// Removes all compositor animations targeting `node_id`.
    pub fn clear_compositor_anims_for(&mut self, node_id: NodeId) {
        self.inner
            .borrow_mut()
            .dirty
            .clear_compositor_layer(node_id);
    }

    /// Returns `true` when any compositor-lane animation spec remains unfinished at `at`.
    #[must_use]
    pub fn has_active_compositor_anims(&self, at: krui_ui_types::Timestamp) -> bool {
        self.inner.borrow().dirty.has_active_compositor_anims(at)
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
        let token_only_redraw = {
            let inner = self.inner.borrow();
            !inner.dirty.is_paint_dirty()
                && !inner.dirty.has_ui_scroll_anims()
                && inner.has_pending_token_canvases()
        };
        let (did_relayout, layout_us, world_rect_us) = {
            let mut inner = self.inner.borrow_mut();
            let res = relayout_roots_if_dirty(&mut inner, viewport_w, viewport_h);
            inner.dirty.set_current_paint_viewport(LayoutRect {
                x: 0.0,
                y: 0.0,
                width: viewport_w as f32,
                height: viewport_h as f32,
            });
            res
        };
        if !token_only_redraw || did_relayout {
            crate::hot_path_counters::record_ui_turn();
        }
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

fn tick_ui_scroll_anims_inner(inner: &mut ViewTreeInner, now: krui_ui_types::Timestamp) -> bool {
    let deltas = inner.dirty.take_ui_scroll_deltas(now);
    let mut moved = false;
    for (nid, dx, dy) in deltas {
        if inner.node(nid).is_none_or(|n| !n.alive()) {
            continue;
        }
        let (_, (applied_dx, applied_dy)) = commit_scroll_delta_clamped(inner, nid, dx, dy);
        inner
            .dirty
            .advance_ui_scroll_applied(nid, applied_dx, applied_dy);
        if applied_dx.abs() > 1e-4 || applied_dy.abs() > 1e-4 {
            inner.mark_scroll_dirty(nid, applied_dx, applied_dy);
            moved = true;
        }
    }
    moved
}

fn assemble_scene_damage(
    inner: &mut ViewTreeInner,
    did_relayout: bool,
    viewport_w: u32,
    viewport_h: u32,
    scene: &mut PaintScene,
) -> FrameDamageOutput {
    let bake_at = inner.dirty.commit_or_presented_timestamp();
    if inner.dirty.has_ui_scroll_anims() {
        let _ = tick_ui_scroll_anims_inner(inner, bake_at);
    }
    if inner.dirty.has_compositor_anims() {
        for idx in inner.dirty.compositor_scroll_node_indices() {
            if let Some(tid) = inner
                .dom
                .nodes()
                .get(idx as usize)
                .filter(|n| n.alive())
                .map(|n| n.id)
                && subtree_cannot_compositor_scroll(inner, tid)
                && let Some((dx, dy)) = inner.dirty.demote_compositor_scroll_to_ui(tid, bake_at)
            {
                let (_, (applied_dx, applied_dy)) = commit_scroll_delta_clamped(inner, tid, dx, dy);
                inner
                    .dirty
                    .advance_ui_scroll_applied(tid, applied_dx, applied_dy);
            }
        }
    }
    let (resolved_clear, prop_node) = inner.style.resolve_canvas_clear_color();
    let fallback = inner.dirty.fallback_clear_color();
    let clear_color = if prop_node.is_none() && fallback.a > 0 {
        fallback
    } else {
        resolved_clear
    };
    inner.style.set_propagated_canvas_node(prop_node);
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
        && let Some(fast_rects) = try_fast_patch_nodes(inner, scene, scale, phys_w, phys_h)
    {
        inner.clear_paint_dirty();
        return FrameDamageOutput {
            rects: fast_rects,
            scroll_shift: None,
            full_repaint: false,
        };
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
    if scroll_hint.is_some() {
        crate::hot_path_counters::record_scroll_shift_fast_hit();
    }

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
    scroll_hint: Option<(krui_scene::ScrollShiftHint, Vec<krui_ui_types::DamageRect>)>,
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
    scene.prim_layer_ids.clear();
    inner.dirty.set_paint_query_mode(
        crate::view_tree::paint_scene::dirty_tracker::PaintQueryMode::SceneBuild,
    );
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
    inner.dirty.set_paint_query_mode(
        crate::view_tree::paint_scene::dirty_tracker::PaintQueryMode::Interactive,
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

    fn setup_sticky_scroller(tall_px: u32) -> (ViewTree, NodeId, NodeId) {
        let mut tree = ViewTree::new();
        let role = crate::view_tree::ElementRoleFlags::NONE;
        let scroller = tree.create_element_node(None, "div", None, None, role);
        tree.set_inline_style(scroller, "width: 200px; height: 100px; overflow-y: scroll;");
        let sticky = tree.create_element_node(Some(scroller), "div", None, None, role);
        tree.set_inline_style(sticky, "position: sticky; top: 0px; height: 20px;");
        let tall = tree.create_element_node(Some(scroller), "div", None, None, role);
        tree.set_inline_style(tall, &format!("height: {tall_px}px;"));
        (tree, scroller, sticky)
    }

    #[test]
    fn stopping_demoted_ui_scroll_marks_paint_dirty_for_next_commit() {
        let (mut tree, scroller, _) = setup_sticky_scroller(500);
        tree.start_compositor_anim(krui_scene::CompositorAnimSpec {
            layer_id: krui_scene::LayerId(scroller.index),
            target: krui_scene::AnimTarget::ScrollY,
            start_at: krui_ui_types::Timestamp(0),
            duration_us: 400_000,
            from: 0.0,
            to: 200.0,
            curve: krui_scene::AnimCurve::Linear,
        });
        let mut scene = PaintScene::new(200, 100, Color::TRANSPARENT);
        tree.set_commit_timestamp(krui_ui_types::Timestamp(0));
        drop(tree.build_paint_scene_with_damage_into(200, 100, &mut scene));

        tree.set_commit_timestamp(krui_ui_types::Timestamp::from_micros(200_000));
        drop(tree.build_paint_scene_with_damage_into(200, 100, &mut scene));
        assert!((tree.scroll_offset_y(scroller).unwrap_or(-1.0) - 100.0).abs() < 1.0);

        tree.set_presented_timestamp(krui_ui_types::Timestamp::from_micros(250_000));
        let stopped = tree.stop_compositor_scroll_inertia(scroller);
        assert!(stopped.is_some_and(|(_, sy)| (sy - 125.0).abs() < 1.0));
        assert!(!tree.has_active_ui_scroll_anims(krui_ui_types::Timestamp::from_micros(250_000)));

        let (_, dmg_after_stop) = tree.build_paint_scene_with_damage_into(200, 100, &mut scene);
        assert!(
            dmg_after_stop.full_repaint || !dmg_after_stop.rects.is_empty(),
            "stopping demoted UI scroll must dirty paint, got {dmg_after_stop:?}"
        );
    }

    #[test]
    fn clamped_overshoot_ui_scroll_does_not_snap_backward() {
        let (mut tree, scroller, _) = setup_sticky_scroller(180);
        tree.start_compositor_anim(krui_scene::CompositorAnimSpec {
            layer_id: krui_scene::LayerId(scroller.index),
            target: krui_scene::AnimTarget::ScrollY,
            start_at: krui_ui_types::Timestamp(0),
            duration_us: 400_000,
            from: 0.0,
            to: 100.0,
            curve: krui_scene::AnimCurve::CubicBezier {
                x1: 0.0,
                y1: 2.0,
                x2: 0.5,
                y2: 2.0,
            },
        });
        let mut scene = PaintScene::new(200, 100, Color::TRANSPARENT);
        tree.set_commit_timestamp(krui_ui_types::Timestamp(0));
        drop(tree.build_paint_scene_with_damage_into(200, 100, &mut scene));
        tree.set_commit_timestamp(krui_ui_types::Timestamp::from_micros(200_000));
        drop(tree.build_paint_scene_with_damage_into(200, 100, &mut scene));
        assert!((tree.scroll_offset_y(scroller).unwrap_or(-1.0) - 100.0).abs() < 1e-2);
        tree.set_commit_timestamp(krui_ui_types::Timestamp::from_micros(400_000));
        drop(tree.build_paint_scene_with_damage_into(200, 100, &mut scene));
        assert!((tree.scroll_offset_y(scroller).unwrap_or(-1.0) - 100.0).abs() < 1e-2);
    }

    #[test]
    fn clamped_ui_scroll_emits_clamped_scroll_shift_delta() {
        let (mut tree, scroller, sticky) = setup_sticky_scroller(280);
        tree.start_compositor_anim(krui_scene::CompositorAnimSpec {
            layer_id: krui_scene::LayerId(scroller.index),
            target: krui_scene::AnimTarget::ScrollY,
            start_at: krui_ui_types::Timestamp(0),
            duration_us: 250_000,
            from: 0.0,
            to: 250.0,
            curve: krui_scene::AnimCurve::Linear,
        });
        let mut scene = PaintScene::new(200, 100, Color::TRANSPARENT);
        tree.set_commit_timestamp(krui_ui_types::Timestamp(0));
        drop(tree.build_paint_scene_with_damage_into(200, 100, &mut scene));
        tree.set_commit_timestamp(krui_ui_types::Timestamp::from_micros(190_000));
        drop(tree.build_paint_scene_with_damage_into(200, 100, &mut scene));
        assert!((tree.scroll_offset_y(scroller).unwrap_or(-1.0) - 190.0).abs() < 1e-2);
        tree.set_inline_style(sticky, "height: 20px;");
        tree.set_commit_timestamp(krui_ui_types::Timestamp::from_micros(190_000));
        drop(tree.build_paint_scene_with_damage_into(200, 100, &mut scene));
        tree.set_commit_timestamp(krui_ui_types::Timestamp::from_micros(240_000));
        let (_, dmg) = tree.build_paint_scene_with_damage_into(200, 100, &mut scene);
        assert!((tree.scroll_offset_y(scroller).unwrap_or(-1.0) - 200.0).abs() < 1e-2);
        if let Some(shift) = dmg.scroll_shift {
            assert_eq!(
                shift.dy_px, -10,
                "expected clamped -10px shift, got {shift:?}"
            );
        }
        assert!(!tree.tick_ui_scroll_anims(krui_ui_types::Timestamp::from_micros(250_000)));
    }

    #[test]
    fn top_layer_animated_ancestor_chains_to_animated_descendant() {
        use krui_scene::{AnimCurve, AnimTarget, CompositorAnimBatch, CompositorAnimSpec, LayerId};
        let mut tree = ViewTree::new();
        let role = crate::view_tree::ElementRoleFlags::NONE;
        let root = tree.create_element_node(None, "div", None, None, role);
        let dlg = tree.create_element_node(Some(root), "dialog", None, None, role);
        let child = tree.create_element_node(Some(dlg), "div", None, None, role);
        assert!(tree.show_modal_dialog(dlg));
        for (n, target, to) in [
            (root, AnimTarget::TranslateY, 10.0),
            (dlg, AnimTarget::TranslateY, 40.0),
            (child, AnimTarget::TranslateX, 20.0),
        ] {
            let spec = CompositorAnimSpec {
                layer_id: LayerId(n.index),
                target,
                start_at: krui_ui_types::Timestamp(0),
                duration_us: 1000,
                from: 0.0,
                to,
                curve: AnimCurve::Linear,
            };
            tree.start_compositor_anim(spec);
        }
        let mut scene = PaintScene::new(200, 100, Color::TRANSPARENT);
        drop(tree.build_paint_scene_with_damage_into(200, 100, &mut scene));
        let (mut layers, mut anims) = (Default::default(), CompositorAnimBatch::default());
        tree.copy_compositor_commit(&mut layers, &mut anims);
        let dlg_lid = LayerId(dlg.index);
        assert_eq!(layers.get(dlg_lid).and_then(|l| l.parent_layer_id), None);
        let child_parent = layers
            .get(LayerId(child.index))
            .and_then(|l| l.parent_layer_id);
        assert_eq!(child_parent, Some(dlg_lid));
    }
}
