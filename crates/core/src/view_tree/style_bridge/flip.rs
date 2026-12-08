//! FLIP (First-Last-Invert-Play) layout reorder animation integration over Tier-1
//! `ActivePaintTransition` `Transform` slots without extra layout passes during playback.

use crate::view_tree::transitions::{
    find_paint_clause, ActivePaintTransition, RunningPaintSlot, SlotTiming,
};
use crate::view_tree::{A11yId, NodeId, ViewTreeInner};
use krui_style::TransitionMask;

const FLIP_MIN_DELTA_PX: f32 = 0.5;

/// Captures pre-reorder screen positions (`First`) for direct `<for>` items marked `animate:flip`.
pub(crate) fn capture_flip_first_positions(inner: &mut ViewTreeInner, ordered_nodes: &[NodeId]) {
    if inner.layout_engine.relayout_passes() == 0 || inner.style.animations_paused() {
        return;
    }
    let origins: Vec<(NodeId, (f32, f32))> = ordered_nodes
        .iter()
        .filter_map(|&nid| {
            let node = inner.node(nid).filter(|n| n.alive() && n.animate_flip())?;
            let rect = node.world_rect;
            if !(rect.x.is_finite() && rect.y.is_finite()) {
                return None;
            }
            let effective = inner.active_transition_paint(nid, node.style.paint);
            let tx = if effective.transform.translate_x.is_finite() {
                effective.transform.translate_x
            } else {
                0.0
            };
            let ty = if effective.transform.translate_y.is_finite() {
                effective.transform.translate_y
            } else {
                0.0
            };
            Some((nid, (rect.x + tx, rect.y + ty)))
        })
        .collect();
    for (nid, origin) in origins {
        inner.dom.record_flip_origin(nid, origin);
    }
}

/// Computes post-relayout deltas (`Last` -> `Invert`) and primes `ActivePaintTransition` (`Play`)
/// whenever a moved item specifies a non-zero CSS `transition: transform`. Items with `transition: none`
/// (`duration_ms == 0`) clear any residual `TRANSFORM` slot and snap immediately.
pub(crate) fn commit_pending_flip_transitions(inner: &mut ViewTreeInner) {
    let pending = inner.dom.take_pending_flip_origins();
    if pending.is_empty() || inner.style.animations_paused() {
        return;
    }
    let mut started_any = false;
    for (nid, (old_x, old_y)) in pending {
        let Some(new_rect) = inner
            .node(nid)
            .filter(|n| n.alive() && n.animate_flip())
            .map(|n| n.world_rect)
        else {
            continue;
        };
        if !(old_x.is_finite()
            && old_y.is_finite()
            && new_rect.x.is_finite()
            && new_rect.y.is_finite())
        {
            continue;
        }
        let is_focused = inner.a11y_engine.focused_id() == Some(A11yId::from(nid).0);
        let Some(raw_paint) = inner.node(nid).map(|n| {
            crate::view_tree::paint::resolve_node_paint_state(
                inner,
                nid,
                n,
                n.is_disabled(),
                is_focused && !n.is_disabled(),
            )
        }) else {
            continue;
        };
        let clauses = raw_paint.transition.collect_clauses();
        let tr_clause =
            find_paint_clause(&clauses, TransitionMask::TRANSFORM).filter(|c| c.duration_ms > 0);
        let Some(cl) = tr_clause else {
            clear_transform_slot(inner, nid);
            inner.dom.set_last_target_paint(nid, raw_paint);
            continue;
        };
        let target_tx = if raw_paint.transform.translate_x.is_finite() {
            raw_paint.transform.translate_x
        } else {
            0.0
        };
        let target_ty = if raw_paint.transform.translate_y.is_finite() {
            raw_paint.transform.translate_y
        } else {
            0.0
        };
        let dx = old_x - (new_rect.x + target_tx);
        let dy = old_y - (new_rect.y + target_ty);
        if dx.abs() < FLIP_MIN_DELTA_PX && dy.abs() < FLIP_MIN_DELTA_PX {
            continue;
        }
        let mut from_paint = raw_paint;
        from_paint.transform.translate_x += dx;
        from_paint.transform.translate_y += dy;

        let mut active =
            inner
                .dom
                .take_active_paint_transition(nid)
                .unwrap_or(ActivePaintTransition {
                    latest_target: raw_paint,
                    slots: Vec::new(),
                });
        active.latest_target = raw_paint;
        active
            .slots
            .retain(|slot| slot.bit != TransitionMask::TRANSFORM);
        active.slots.push(RunningPaintSlot {
            bit: TransitionMask::TRANSFORM,
            from: from_paint,
            to: raw_paint,
            reversing_adjusted_start: from_paint,
            timing: SlotTiming::new(cl.duration_ms, cl.delay_ms, cl.curve),
        });
        inner.dom.set_last_target_paint(nid, raw_paint);
        inner.dom.set_active_paint_transition(nid, active);
        inner.mark_unbounded_visual_upward(nid);
        started_any = true;
    }
    if started_any {
        inner.mark_dirty();
    }
}

fn clear_transform_slot(inner: &mut ViewTreeInner, nid: NodeId) {
    let Some(mut active) = inner.dom.take_active_paint_transition(nid) else {
        return;
    };
    active
        .slots
        .retain(|slot| slot.bit != TransitionMask::TRANSFORM);
    if !active.slots.is_empty() {
        inner.dom.set_active_paint_transition(nid, active);
    }
}
