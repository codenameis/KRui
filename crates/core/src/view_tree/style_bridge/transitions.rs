//! Zero-relayout compositor CSS transitions (`transform`, `opacity`, `background-color`,
//! `color`, `border-*`, `box-shadow`, `backdrop-filter`, `outline*`, gradients) plus unified
//! W3C per-property slot reversing and delay/wake timing inside `ViewTree`.

mod channels;
mod timing;

use self::channels::{sync_paint_slot, TransitionChannelValue};
pub(crate) use self::timing::SlotTiming;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_style::{CompiledStyle, PaintStyle, TransitionClause, TransitionMask};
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

#[derive(Clone, Copy, Debug)]
pub(crate) struct RunningPaintSlot {
    pub(crate) bit: u16,
    pub(crate) from: TransitionChannelValue,
    pub(crate) to: TransitionChannelValue,
    pub(crate) reversing_adjusted_start: TransitionChannelValue,
    pub(crate) timing: SlotTiming,
}

impl RunningPaintSlot {
    pub(crate) fn from_paint(
        bit: u16,
        from: &PaintStyle,
        to: &PaintStyle,
        reversing_adjusted_start: &PaintStyle,
        timing: SlotTiming,
    ) -> Self {
        Self {
            bit,
            from: TransitionChannelValue::extract(from, bit),
            to: TransitionChannelValue::extract(to, bit),
            reversing_adjusted_start: TransitionChannelValue::extract(
                reversing_adjusted_start,
                bit,
            ),
            timing,
        }
    }
}

/// Active per-node compositor paint transition slots.
#[derive(Clone, Debug)]
pub(crate) struct ActivePaintTransition {
    pub(crate) latest_target: PaintStyle,
    pub(crate) slots: Vec<RunningPaintSlot>,
}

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
        crate::view_tree::keyframes_driver::resolve_node_paint(self, id, trans)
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
            self.dom.remove_last_target_style(id);
            self.dom.remove_active_paint_transition(id);
            return raw_paint;
        }
        if !raw_paint.transition.is_active() {
            self.dom.remove_active_paint_transition(id);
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
        let mut active =
            self.dom
                .take_active_paint_transition(id)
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
        self.dom.set_active_paint_transition(id, active);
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
        self.dom.set_last_target_style(id, next_rc);
    }
}

impl ViewTree {
    /// Advances all active Tier-1 paint, Tier-2 layout transitions, and `@keyframes` by `dt_seconds`.
    /// Waiting during positive `delay_ms` avoids redundant `paint_dirty` repaints.
    pub fn tick_transitions(&mut self, dt_seconds: f32) -> usize {
        let safe_dt = if dt_seconds.is_finite() && dt_seconds > 0.0 {
            dt_seconds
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
        for (&id, tr) in inner.dom.active_paint_transitions_iter_mut() {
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
            inner.dom.remove_active_paint_transition(id);
        }
        for id in progressed_nodes {
            mark_progressed_transition_node(&mut inner, id);
        }
        let layout_count =
            crate::view_tree::transitions_layout::tick_layout_transitions(&mut inner, dt_ms);
        let kf_count = crate::view_tree::keyframes_driver::tick_keyframes(&mut inner, safe_dt);
        inner.dom.sparse().active_transitions.len() + layout_count + kf_count
    }

    /// Returns `true` when any CSS paint/layout transition or `@keyframes` track is active.
    pub fn has_active_transitions(&self) -> bool {
        let mut inner = self.inner.borrow_mut();
        crate::view_tree::sync::flush_pending_restyle(&mut inner);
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

    /// Evaluates the effective composited `PaintStyle` for `node_id` (states + transitions + `@keyframes`).
    pub fn node_effective_paint(&self, node_id: NodeId) -> Option<PaintStyle> {
        let mut inner = self.inner.borrow_mut();
        crate::view_tree::sync::flush_pending_restyle(&mut inner);
        let raw_paint = {
            let n = inner.node(node_id)?;
            if !n.alive() || n.is_anchor() {
                return None;
            }
            n.style.paint
        };
        Some(inner.resolve_transitioned_node_paint(node_id, raw_paint))
    }

    /// Returns the number of currently active CSS compositor/layout transitions.
    pub fn active_transition_count(&self) -> usize {
        let mut inner = self.inner.borrow_mut();
        crate::view_tree::sync::flush_pending_restyle(&mut inner);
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
                inner.dom.clear_transitions();
            }
            inner.mark_dirty();
        }
    }

    /// Returns whether CSS transitions and `@keyframes` are globally paused.
    pub fn animations_paused(&self) -> bool {
        self.inner.borrow().style.animations_paused()
    }
}

fn mark_progressed_transition_node(inner: &mut ViewTreeInner, nid: NodeId) {
    if let Some(slot) = inner.dirty.paint_slot(nid) {
        if let Some(node) = inner.node(nid).filter(|n| n.alive() && !n.is_anchor()) {
            let eff = inner.active_transition_paint(nid, node.style.paint);
            let role = crate::view_tree::stacking::StackingNodeRole::for_child(
                slot.env.parent_is_flex_or_grid,
            );
            let now_sc = crate::view_tree::stacking::creates_stacking_context(node, &eff, role);
            let prev_group_op = slot.mode.self_only() && slot.base_opacity < 0.999;
            let next_group_op =
                slot.mode.self_only() && (slot.env.opacity * eff.opacity).clamp(0.0, 1.0) < 0.999;
            if now_sc == slot.mode.is_sc() && !prev_group_op && !next_group_op {
                inner.mark_node_paint_only_dirty(nid);
                return;
            }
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
