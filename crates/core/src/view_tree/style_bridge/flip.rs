//! FLIP (First-Last-Invert-Play) layout reorder animation integration over Tier-1
//! `ActivePaintTransition` `Transform` slots without extra layout passes during playback.

use crate::view_tree::transitions::{
    find_paint_clause, ActivePaintTransition, RunningPaintSlot, SlotTiming,
};
use crate::view_tree::{NodeId, ViewTreeInner};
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
            inner.node(nid).filter(|n| n.alive() && n.animate_flip())?;
            let (aff, rect) = super::world_geom::effective_node_world_matrix_and_rect(inner, nid);
            let (sx, sy) = aff.transform_point(rect.x, rect.y);
            if !(sx.is_finite() && sy.is_finite()) {
                return None;
            }
            Some((nid, (sx, sy)))
        })
        .collect();
    for (nid, origin) in origins {
        inner
            .dom
            .sparse_mut()
            .pending_flip_origins
            .insert(nid, origin);
    }
}

/// Computes post-relayout deltas (`Last` -> `Invert`) and primes `ActivePaintTransition` (`Play`)
/// whenever a moved item specifies a non-zero CSS `transition: transform`. Items with `transition: none`
/// (`duration_ms == 0`) clear any residual `TRANSFORM` slot and snap immediately.
pub(crate) fn commit_pending_flip_transitions(inner: &mut ViewTreeInner) {
    let pending: Vec<(NodeId, (f32, f32))> = inner
        .dom
        .sparse_mut()
        .pending_flip_origins
        .drain()
        .collect();
    if pending.is_empty() || inner.style.animations_paused() {
        return;
    }
    for (nid, (old_x, old_y)) in pending {
        let (new_screen_x, new_screen_y, parent_inv) = {
            let Some(node) = inner.node(nid).filter(|n| n.alive() && n.animate_flip()) else {
                continue;
            };
            let (aff, rect) = super::world_geom::effective_node_world_matrix_and_rect(inner, nid);
            let (sx, sy) = aff.transform_point(rect.x, rect.y);
            let pinv = node.parent.and_then(|pid| {
                let (paff, _) = super::world_geom::effective_node_world_matrix_and_rect(inner, pid);
                paff.inverse()
            });
            (sx, sy, pinv)
        };
        if !(old_x.is_finite()
            && old_y.is_finite()
            && new_screen_x.is_finite()
            && new_screen_y.is_finite())
        {
            continue;
        }
        let Some(raw_paint) = inner.node(nid).map(|n| n.style.paint) else {
            continue;
        };
        let clauses = raw_paint.transition.collect_clauses();
        let tr_clause =
            find_paint_clause(&clauses, TransitionMask::TRANSFORM).filter(|c| c.duration_ms > 0);
        let Some(cl) = tr_clause else {
            clear_transform_slot(inner, nid);
            inner.dom.sync_last_target_style(nid);
            continue;
        };
        let sdx = old_x - new_screen_x;
        let sdy = old_y - new_screen_y;
        let (dx, dy) = if let Some(inv) = parent_inv {
            (inv.a * sdx + inv.c * sdy, inv.b * sdx + inv.d * sdy)
        } else {
            (sdx, sdy)
        };
        if !(dx.is_finite() && dy.is_finite())
            || (dx.abs() < FLIP_MIN_DELTA_PX && dy.abs() < FLIP_MIN_DELTA_PX)
        {
            continue;
        }
        let mut from_paint = raw_paint;
        from_paint.transform.translate_x += dx;
        from_paint.transform.translate_y += dy;

        let mut active = inner
            .dom
            .sparse_mut()
            .active_transitions
            .remove(&nid)
            .unwrap_or(ActivePaintTransition {
                latest_target: raw_paint,
                slots: Vec::new(),
            });
        active.latest_target = raw_paint;
        active
            .slots
            .retain(|slot| slot.bit != TransitionMask::TRANSFORM);
        active.slots.push(RunningPaintSlot::from_paint(
            TransitionMask::TRANSFORM,
            &from_paint,
            &raw_paint,
            &from_paint,
            SlotTiming::new(cl.duration_ms, cl.delay_ms, cl.curve),
        ));
        inner
            .dom
            .sparse_mut()
            .active_transitions
            .insert(nid, active);
        inner.dom.sync_last_target_style(nid);
        inner.mark_unbounded_visual_upward(nid);
        inner.mark_node_structure_dirty(nid);
    }
}

fn clear_transform_slot(inner: &mut ViewTreeInner, nid: NodeId) {
    let Some(mut active) = inner.dom.sparse_mut().active_transitions.remove(&nid) else {
        return;
    };
    active
        .slots
        .retain(|slot| slot.bit != TransitionMask::TRANSFORM);
    if !active.slots.is_empty() {
        inner
            .dom
            .sparse_mut()
            .active_transitions
            .insert(nid, active);
    }
}
