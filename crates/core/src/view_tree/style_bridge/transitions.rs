//! Zero-relayout compositor CSS transitions (`transform`, `opacity`, `background-color`,
//! `color`, `border-*`, `box-shadow`, `backdrop-filter`, `outline*`, gradients) plus unified
//! W3C per-property slot reversing and delay/wake timing inside `ViewTree`.

pub(crate) use crate::view_tree::dom::transition_slots::{
    ActivePaintTransition, RunningPaintSlot, SlotTiming, sync_paint_slot,
};
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_style::{
    Affine2, CompiledStyle, LayoutRect, PaintStyle, TransitionClause, TransitionMask,
};
use std::rc::Rc;

const PAINT_BITS: [u16; 12] = [
    TransitionMask::TRANSFORM,
    TransitionMask::OPACITY,
    TransitionMask::BG_COLOR,
    TransitionMask::TEXT_COLOR,
    TransitionMask::BORDER_COLOR,
    TransitionMask::BOX_SHADOW,
    TransitionMask::BACKDROP_FILTER,
    TransitionMask::BORDER_RADIUS,
    TransitionMask::BORDER_WIDTH,
    TransitionMask::OUTLINE,
    TransitionMask::RADIAL_GRADIENT,
    TransitionMask::FILTER,
];

impl ActivePaintTransition {
    pub(crate) fn sample_paint(&self, box_size: (f32, f32)) -> PaintStyle {
        let mut out = self.latest_target;
        for slot in &self.slots {
            let (_, eased) = slot.timing.raw_and_eased();
            slot.from.lerp(slot.to, box_size, eased).apply_to(&mut out);
        }
        out
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.slots.iter().all(|s| s.timing.is_finished())
    }
}

pub(crate) fn find_paint_clause(
    clauses: &[TransitionClause],
    bit: u16,
) -> Option<TransitionClause> {
    clauses
        .iter()
        .rev()
        .find(|c| (c.mask.0 & bit) != 0)
        .copied()
}

/// Seeds initial baselines once after initial layout/mount so children inside `opacity: 0` or
/// scrolled containers still receive entry transitions when later mutated.
pub(crate) fn seed_initial_transition_baselines(inner: &mut ViewTreeInner) {
    let candidates = inner.dirty.take_unseeded_transition_nodes();
    if candidates.is_empty() {
        return;
    }
    for nid in candidates {
        if inner
            .node(nid)
            .is_none_or(|n| !n.alive() || n.is_anchor() || n.is_style_initialized())
        {
            continue;
        }
        let anims = inner
            .node(nid)
            .map_or(Default::default(), |n| n.style.paint.animations);
        if let Some(n) = inner.node_mut(nid) {
            n.set_style_initialized(true);
        }
        inner.dom.sync_last_target_style(nid);
        inner.dom.set_last_cascaded_animations(nid, anims);
    }
}

/// Commits state/style/animation transitions on `node_id` immediately upon style change.
pub(crate) fn commit_node_transitions_from_style(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    prev_style_fallback: Option<&CompiledStyle>,
) {
    commit_node_paint_transition_internal(inner, node_id, prev_style_fallback.map(|s| &s.paint));
    inner.dom.sync_last_target_style(node_id);
}

/// Evaluates paint transitions without overwriting `last_target_styles` so callers can read layout targets first.
pub(crate) fn commit_node_paint_transition_from_prev(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    prev_paint_fallback: &PaintStyle,
) {
    commit_node_paint_transition_internal(inner, node_id, Some(prev_paint_fallback));
}

fn commit_node_paint_transition_internal(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    prev_paint_fallback: Option<&PaintStyle>,
) {
    let Some(raw_paint) = inner
        .node(node_id)
        .filter(|n| n.alive() && !n.is_anchor())
        .map(|n| n.style.paint)
    else {
        return;
    };
    crate::view_tree::keyframes_driver::sync_node_css_animations(
        inner,
        node_id,
        raw_paint.animations,
    );
    let _ = inner.resolve_css_transition_paint_with_prev(
        node_id,
        raw_paint,
        prev_paint_fallback,
        false,
    );
}

impl ViewTreeInner {
    /// Returns the unified visual `PaintStyle` (`transition` + `@keyframes`) for read-only
    /// hit-testing, stacking, A11y, and IME cursor geometry queries.
    pub(crate) fn active_transition_paint(&self, id: NodeId, fallback: PaintStyle) -> PaintStyle {
        if self.style.animations_paused() {
            return fallback;
        }
        let box_size = self
            .dom
            .node(id)
            .map_or((0.0, 0.0), |n| (n.world_rect.width, n.world_rect.height));
        let trans = self
            .dom
            .sparse()
            .active_transitions
            .get(&id)
            .map_or(fallback, |tr| tr.sample_paint(box_size));
        let mut out = crate::view_tree::keyframes_driver::resolve_node_paint(self, id, trans);
        if self.dirty.is_interactive_paint_query()
            && let Some((_, anim_op, _)) = self.dirty.compositor_sample_for(id)
        {
            out.opacity = (out.opacity * anim_op).clamp(0.0, 1.0);
        }
        out
    }

    /// Returns the interactive compositor transform delta when evaluating input/a11y/IME queries.
    pub(crate) fn interactive_compositor_affine(&self, id: NodeId) -> Option<Affine2> {
        if self.dirty.is_interactive_paint_query()
            && let Some((anim_tx, _, _)) = self.dirty.compositor_sample_for(id)
            && anim_tx != Affine2::IDENTITY
        {
            Some(anim_tx)
        } else {
            None
        }
    }

    /// Returns the interactive compositor scroll delta when evaluating input/a11y/IME queries.
    pub(crate) fn interactive_compositor_scroll_delta(&self, id: NodeId) -> Option<(f32, f32)> {
        if self.dirty.is_interactive_paint_query()
            && let Some((_, _, anim_sc)) = self.dirty.compositor_sample_for(id)
            && (anim_sc.0 != 0.0 || anim_sc.1 != 0.0)
        {
            Some(anim_sc)
        } else {
            None
        }
    }

    /// Conjugates `anim_tx` into the node's un-scrolled layout space so base vs compositor scroll stay invariant.
    pub(crate) fn scroll_invariant_compositor_affine(
        &self,
        id: NodeId,
        rect: LayoutRect,
    ) -> Option<Affine2> {
        let anim_tx = self.interactive_compositor_affine(id)?;
        let (sx, sy) = self.node(id).map_or((0.0, 0.0), |n| {
            (n.world_rect.x - rect.x, n.world_rect.y - rect.y)
        });
        if sx == 0.0 && sy == 0.0 {
            Some(anim_tx)
        } else {
            Some(Affine2::translation(-sx, -sy) * anim_tx * Affine2::translation(sx, sy))
        }
    }

    /// Applies the interactive compositor delta onto `base` matching left-conjugated compositor order.
    pub(crate) fn apply_interactive_compositor_affine(
        &self,
        id: NodeId,
        base: Affine2,
        rect: LayoutRect,
    ) -> Affine2 {
        self.scroll_invariant_compositor_affine(id, rect)
            .map_or(base, |anim_tx| {
                let world_step = if base == Affine2::IDENTITY {
                    anim_tx
                } else if let Some(inv) = base.inverse() {
                    base * anim_tx * inv
                } else {
                    anim_tx
                };
                world_step * base
            })
    }

    /// Applies the interactive compositor scroll translation onto `base` in tree order.
    pub(crate) fn apply_interactive_compositor_scroll_affine(
        &self,
        id: NodeId,
        base: Affine2,
    ) -> Affine2 {
        self.interactive_compositor_scroll_delta(id)
            .map_or(base, |(sx, sy)| base * Affine2::translation(-sx, -sy))
    }

    /// Evaluates the full affine matrix matching right-multiplied compositor order (`(parent * base) * anim_tx`).
    pub(crate) fn compose_node_affine(
        &self,
        parent_affine: Affine2,
        id: NodeId,
        eff_paint: &PaintStyle,
        rect: LayoutRect,
    ) -> Affine2 {
        let combined = parent_affine
            * eff_paint.effective_affine_for_rect(rect.x, rect.y, rect.width, rect.height);
        self.apply_interactive_compositor_affine(id, combined, rect)
    }

    /// Returns the base (UI-committed) scroll offset for `id`, excluding compositor-lane scroll deltas.
    pub(crate) fn effective_scroll_offset(&self, id: NodeId) -> (f32, f32) {
        self.scroll(id)
            .map_or((0.0, 0.0), |s| (s.scroll_x, s.scroll_y))
    }

    /// Detects target paint changes on nodes with active CSS `transition` specs and returns
    /// the current frame's interpolated `PaintStyle` (`transition` + `@keyframes`).
    pub(crate) fn resolve_transitioned_node_paint(
        &mut self,
        id: NodeId,
        raw_paint: PaintStyle,
    ) -> PaintStyle {
        let trans_paint = self.resolve_css_transition_paint_with_prev(id, raw_paint, None, true);
        crate::view_tree::keyframes_driver::resolve_node_paint(self, id, trans_paint)
    }

    fn resolve_css_transition_paint_with_prev(
        &mut self,
        id: NodeId,
        raw_paint: PaintStyle,
        prev_paint_fallback: Option<&PaintStyle>,
        sync_target_map: bool,
    ) -> PaintStyle {
        if self.style.animations_paused() {
            self.dom.sparse_mut().last_target_styles.remove(&id);
            self.dom.sparse_mut().active_transitions.remove(&id);
            return raw_paint;
        }
        if !raw_paint.transition.is_active() {
            self.dom.sparse_mut().active_transitions.remove(&id);
            if sync_target_map {
                self.dom.sync_last_target_style(id);
            }
            return raw_paint;
        }
        let prev_owned = self
            .dom
            .sparse()
            .last_target_styles
            .get(&id)
            .map(|s| s.paint)
            .or_else(|| prev_paint_fallback.copied());
        let Some(prev_target) = prev_owned else {
            if sync_target_map {
                self.update_last_target_paint_entry(id, raw_paint);
            }
            return raw_paint;
        };
        if self.dom.in_mount_batch() || self.layout_engine.relayout_passes() == 0 {
            if sync_target_map {
                self.update_last_target_paint_entry(id, raw_paint);
            }
            return raw_paint;
        }
        if sync_target_map && prev_target != raw_paint {
            self.update_last_target_paint_entry(id, raw_paint);
        }
        let clauses = raw_paint.transition.collect_clauses();
        let mut active = self
            .dom
            .sparse_mut()
            .active_transitions
            .remove(&id)
            .unwrap_or(ActivePaintTransition {
                latest_target: raw_paint,
                slots: Vec::new(),
            });
        let box_size = self
            .dom
            .node(id)
            .map_or((0.0, 0.0), |n| (n.world_rect.width, n.world_rect.height));
        active.latest_target = raw_paint;
        for bit in PAINT_BITS {
            let cl = find_paint_clause(&clauses, bit);
            sync_paint_slot(
                &mut active.slots,
                bit,
                &prev_target,
                &raw_paint,
                cl,
                box_size,
            );
        }
        if active.slots.is_empty() {
            return raw_paint;
        }
        let sampled = active.sample_paint(box_size);
        self.dom.sparse_mut().active_transitions.insert(id, active);
        sampled
    }

    fn update_last_target_paint_entry(&mut self, id: NodeId, raw_paint: PaintStyle) {
        let Some(next_rc) = self.dom.node(id).map(|n| {
            if n.style.paint == raw_paint {
                Rc::clone(&n.style)
            } else {
                let mut cloned = *n.style;
                cloned.paint = raw_paint;
                Rc::new(cloned)
            }
        }) else {
            return;
        };
        self.dom.sparse_mut().last_target_styles.insert(id, next_rc);
    }
}

impl ViewTree {
    /// Advances all active Tier-1 paint, Tier-2 layout transitions, and `@keyframes` by `dt_seconds`.
    /// Waiting during positive `delay_ms` avoids redundant `paint_dirty` repaints.
    pub fn tick_transitions(&mut self, dt_seconds: f32) -> usize {
        let safe_dt = if dt_seconds.is_finite() && dt_seconds > 0.0 {
            dt_seconds.min(10.0)
        } else {
            0.0
        };
        let dt_ms = safe_dt * 1000.0;
        let mut inner = self.inner.borrow_mut();
        crate::view_tree::sync::flush_pending_restyle(&mut inner);
        if inner.style.animations_paused() {
            return 0;
        }
        let mut finished = Vec::new();
        let mut progressed_nodes = Vec::new();
        for (&id, tr) in inner.dom.sparse_mut().active_transitions.iter_mut() {
            let mut node_progressed = false;
            for slot in &mut tr.slots {
                let was_delay = slot.timing.is_in_delay();
                slot.timing.elapsed_ms += dt_ms;
                if !(was_delay && slot.timing.is_in_delay()) {
                    node_progressed = true;
                }
            }
            tr.slots.retain(|s| !s.timing.is_finished());
            if tr.is_finished() {
                finished.push(id);
                node_progressed = true;
            }
            if node_progressed {
                progressed_nodes.push(id);
            }
        }
        for id in finished {
            inner.dom.sparse_mut().active_transitions.remove(&id);
        }
        for id in progressed_nodes {
            mark_progressed_transition_node(&mut inner, id);
        }
        let layout_count =
            crate::view_tree::transitions_layout::tick_layout_transitions(&mut inner, dt_ms);
        let kf_count = crate::view_tree::keyframes_driver::tick_keyframes(&mut inner, safe_dt);
        inner.dom.sparse().active_transitions.len() + layout_count + kf_count
    }

    /// Returns `true` when any CSS paint/layout transition or `@keyframes` track is active without mutating state.
    pub fn has_active_transitions(&self) -> bool {
        let inner = self.inner.borrow();
        !inner.style.animations_paused()
            && (!inner.dom.sparse().active_transitions.is_empty()
                || !inner.dom.sparse().active_layout_transitions.is_empty()
                || crate::view_tree::keyframes_driver::has_active_tracks(&inner))
    }

    /// Returns milliseconds until the next visual animation update (`Some(0)` if actively interpolating,
    /// `Some(ms)` while waiting inside positive `delay_ms`, or `None` when completely idle).
    pub fn next_animation_wake_ms(&self) -> Option<u64> {
        let inner = self.inner.borrow();
        if inner.style.animations_paused() {
            return None;
        }
        if inner.style.needs_restyle() {
            return Some(0);
        }
        let mut min_delay: Option<f32> = None;
        for tr in inner.dom.sparse().active_transitions.values() {
            for slot in &tr.slots {
                if !slot.timing.is_in_delay() {
                    return Some(0);
                }
                let rem = slot.timing.remaining_delay_ms();
                min_delay = Some(min_delay.map_or(rem, |m| m.min(rem)));
            }
        }
        for tr in inner.dom.sparse().active_layout_transitions.values() {
            for slot in &tr.slots {
                if !slot.timing.is_in_delay() {
                    return Some(0);
                }
                let rem = slot.timing.remaining_delay_ms();
                min_delay = Some(min_delay.map_or(rem, |m| m.min(rem)));
            }
        }
        if let Some(kf_wake) = crate::view_tree::keyframes_driver::next_wake_ms(&inner) {
            if kf_wake == 0 {
                return Some(0);
            }
            let kf_f = kf_wake as f32;
            min_delay = Some(min_delay.map_or(kf_f, |m| m.min(kf_f)));
        }
        min_delay.map(|d| d.ceil().max(1.0) as u64)
    }

    /// Evaluates the effective composited `PaintStyle` for `node_id` without mutating state.
    pub fn node_effective_paint(&self, node_id: NodeId) -> Option<PaintStyle> {
        let inner = self.inner.borrow();
        let raw_paint = {
            let n = inner.node(node_id)?;
            if !n.alive() || n.is_anchor() {
                return None;
            }
            n.style.paint
        };
        Some(inner.active_transition_paint(node_id, raw_paint))
    }

    /// Returns the number of currently active CSS compositor/layout transitions without mutating state.
    pub fn active_transition_count(&self) -> usize {
        let inner = self.inner.borrow();
        if inner.style.animations_paused() {
            0
        } else {
            inner.dom.sparse().active_transitions.len()
                + inner.dom.sparse().active_layout_transitions.len()
        }
    }

    /// Globally pauses or resumes CSS transitions and `@keyframes`.
    pub fn set_animations_paused(&mut self, paused: bool) {
        let mut inner = self.inner.borrow_mut();
        if inner.style.set_animations_paused(paused) {
            if paused {
                restore_and_clear_transitions(&mut inner);
            }
            inner.mark_dirty();
        }
    }

    /// Returns whether CSS transitions and `@keyframes` are globally paused.
    pub fn animations_paused(&self) -> bool {
        self.inner.borrow().style.animations_paused()
    }
}

pub(crate) fn restore_and_clear_transitions(inner: &mut ViewTreeInner) {
    let layout_targets: Vec<(NodeId, krui_style::LayoutStyle, f32)> = inner
        .dom
        .sparse()
        .active_layout_transitions
        .iter()
        .map(|(&id, tr)| (id, tr.latest_target.0, tr.latest_target.1))
        .collect();
    inner.dom.clear_transitions();
    for (id, latest_layout, latest_fs) in layout_targets {
        if inner.node(id).is_some_and(|n| n.alive() && !n.is_anchor()) {
            crate::view_tree::transitions_layout::apply_effective_node_layout_to_taffy(
                inner,
                id,
                latest_layout,
                latest_fs,
            );
        }
    }
}

fn mark_progressed_transition_node(inner: &mut ViewTreeInner, nid: NodeId) {
    if let Some(slot) = inner.dirty.paint_slot(nid)
        && let Some(node) = inner.node(nid).filter(|n| n.alive() && !n.is_anchor())
    {
        let eff = inner.active_transition_paint(nid, node.style.paint);
        let role = if node.parent.is_none() {
            super::stacking_env::StackingNodeRole::RootOrTopLayer
        } else {
            super::stacking_env::StackingNodeRole::for_child(slot.env.parent_is_flex_or_grid)
        };
        let now_sc = super::stacking_env::creates_stacking_context(node, &eff, role);
        let prev_group_op = slot.mode.self_only() && slot.base_opacity < 0.999;
        let next_group_op =
            slot.mode.self_only() && (slot.env.opacity * eff.opacity).clamp(0.0, 1.0) < 0.999;
        if now_sc == slot.mode.is_sc() && !prev_group_op && !next_group_op {
            inner.mark_node_paint_only_dirty(nid);
            return;
        }
    }
    inner.mark_node_structure_dirty(nid);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ElementRoleFlags;

    #[test]
    fn next_animation_wake_ms_returns_zero_when_restyle_pending() {
        let mut tree = ViewTree::new();
        let node = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        tree.add_author_stylesheet(
            ".fade { width: 40px; height: 40px; opacity: 1; transition: opacity 0.2s linear; } .fade.off { opacity: 0; }",
        );
        tree.set_element_classes(node, &["fade"]);
        drop(tree.build_paint_scene(200, 200));
        assert_eq!(tree.next_animation_wake_ms(), None);
        tree.set_element_classes(node, &["fade", "off"]);
        assert_eq!(
            tree.next_animation_wake_ms(),
            Some(0),
            "pending restyle must wake immediately so delayed transitions are not stranded"
        );
    }
}
