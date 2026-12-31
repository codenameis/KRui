//! Pointer capture `ViewTree` API, drag autoscroll, and hover-chain notification diffing.

use crate::view_tree::focus_pointer::apply_pointer_down_at_opts;
use crate::view_tree::hit_test::node_contains_screen_point;
use crate::view_tree::key_routing::Mods;
use crate::view_tree::node::{NodeId, is_node_text_selectable};
use crate::view_tree::pointer_events::{
    PointerButton, PointerEventMeta, build_pointer_event_for_node,
};
use crate::view_tree::scroll::try_start_scrollbar_pointer_down;
use crate::view_tree::select_popup::hit_select_popup_row;
use crate::view_tree::text_selection_granularity::{
    apply_text_selection_drag, compute_drag_autoscroll_step,
};
use crate::view_tree::{ViewTree, ViewTreeInner};
use krui_signals::batch;

pub(crate) fn run_pointer_down(
    tree: &ViewTree,
    x: f32,
    y: f32,
    mods: Mods,
    timestamp_ms: Option<u64>,
) -> bool {
    let mut scroll_cb = None;
    let (focus_cbs, slider_act, ptr_down_cb, changed) = {
        let mut inner = tree.inner.borrow_mut();
        if hit_select_popup_row(&inner, x, y).is_none() {
            match try_start_scrollbar_pointer_down(&mut inner, x, y) {
                Some(scb) => {
                    inner.interaction.set_last_pointer_pos(Some((x, y)));
                    if let Some((sid, _)) = inner.interaction.scrollbar_drag() {
                        inner.interaction.set_pointer_capture(Some(sid));
                        inner.interaction.set_pointer_inside_captured(true);
                    }
                    scroll_cb = scb;
                    (Default::default(), None, None, true)
                }
                _ => apply_pointer_down_at_opts(&mut inner, x, y, mods, timestamp_ms),
            }
        } else {
            apply_pointer_down_at_opts(&mut inner, x, y, mods, timestamp_ms)
        }
    };
    if let Some(cb) = scroll_cb {
        batch(|| cb());
    }
    focus_cbs.invoke();
    if let Some(act) = slider_act {
        act.invoke();
    }
    if let Some((cb, ev)) = ptr_down_cb {
        batch(|| cb(ev));
    }
    changed
}

impl ViewTree {
    /// Returns the node currently holding pointer capture, if any.
    pub fn captured_pointer_node(&self) -> Option<NodeId> {
        self.inner.borrow().interaction.pointer_capture()
    }

    /// Assigns pointer capture to `node_id` if it is live and not disabled.
    pub fn set_pointer_capture(&mut self, node_id: NodeId) -> bool {
        let mut inner = self.inner.borrow_mut();
        if inner
            .node(node_id)
            .is_none_or(|n| n.is_anchor() || n.is_disabled())
        {
            return false;
        }
        inner.interaction.set_pointer_capture(Some(node_id));
        let inside = inner
            .interaction
            .last_pointer_pos()
            .is_some_and(|(x, y)| node_contains_screen_point(&inner, node_id, x, y));
        inner.interaction.set_pointer_inside_captured(inside);
        true
    }

    /// Releases active pointer capture without emitting a click event.
    pub fn release_pointer_capture(&mut self) -> bool {
        let mut inner = self.inner.borrow_mut();
        let cap_opt = inner.interaction.take_pointer_capture();
        let had = cap_opt.is_some();
        if inner.interaction.pointer_inside_captured() || had {
            inner.interaction.set_pointer_inside_captured(false);
            if let Some(cid) = cap_opt {
                crate::view_tree::sync::notify_selector_state_change(&mut inner, cid);
            }
            inner.mark_dirty();
        }
        had
    }

    /// Returns the node that currently owns text selection (`<input>`, `<textarea>`, or selectable `<p>`).
    pub fn selection_owner(&self) -> Option<NodeId> {
        self.inner.borrow().interaction.selection_owner()
    }

    /// Returns `true` when `node_id` matches `:focus-visible` (keyboard `Tab` or text-editable focus).
    pub fn is_focus_visible(&self, node_id: NodeId) -> bool {
        self.inner.borrow().is_node_focus_visible(node_id)
    }

    /// Dispatches a pointer-down with modifier flags (supporting `Shift+Click` selection extension).
    pub fn dispatch_pointer_down_with_mods(&mut self, x: f32, y: f32, mods: Mods) -> bool {
        run_pointer_down(self, x, y, mods, None)
    }

    /// Dispatches a pointer-down with modifier flags and millisecond timestamp (enabling double/triple click).
    pub fn dispatch_pointer_down_with_mods_at_time(
        &mut self,
        x: f32,
        y: f32,
        mods: Mods,
        timestamp_ms: u64,
    ) -> bool {
        run_pointer_down(self, x, y, mods, Some(timestamp_ms))
    }

    /// Handles pointer leaving the viewport (`CursorLeft`), clearing non-captured hover state.
    pub fn dispatch_pointer_leave(&mut self) -> bool {
        let (leave_cb, changed) = {
            let mut inner = self.inner.borrow_mut();
            let leave_cb = if inner.interaction.pointer_capture().is_none() {
                crate::view_tree::pointer_events::find_pointer_move_handler_node(
                    &inner,
                    inner.interaction.hovered_node(),
                )
                .filter(|&nid| inner.node(nid).is_some_and(|n| !n.is_disabled()))
                .and_then(|nid| {
                    let ev = build_pointer_event_for_node(
                        &inner,
                        nid,
                        (-10_000.0, -10_000.0),
                        (0.0, 0.0),
                        PointerEventMeta {
                            button: PointerButton::Primary,
                            click_count: 0,
                            mods: Mods::default(),
                        },
                    );
                    inner
                        .listeners(nid)
                        .and_then(|l| l.on_pointer_move.clone())
                        .map(|cb| (cb, ev))
                })
            } else {
                None
            };
            let mut changed = set_hovered_node_and_notify(&mut inner, None);
            crate::view_tree::pointer_vars::update_hover_pointer_coords(
                &mut inner, None, -10_000.0, -10_000.0,
            );
            if let Some(cid) = inner.interaction.pointer_capture()
                && inner.interaction.pointer_inside_captured()
            {
                inner.interaction.set_pointer_inside_captured(false);
                crate::view_tree::sync::notify_selector_state_change(&mut inner, cid);
                changed = true;
            }
            if changed {
                if inner.dirty.tooltip_drawn_last_frame() {
                    inner.mark_dirty();
                } else {
                    inner.mark_restyle_pending();
                }
            }
            (leave_cb, changed)
        };
        let had_cb = leave_cb.is_some();
        if let Some((cb, ev)) = leave_cb {
            batch(|| cb(ev));
        }
        changed || had_cb
    }

    /// Cancels active pointer capture, pressed controls, and drag states without activating clicks.
    pub fn dispatch_pointer_cancel(&mut self) -> bool {
        let (cancel_cbs, changed) = {
            let mut inner = self.inner.borrow_mut();
            let cancel_target = inner
                .interaction
                .pointer_capture()
                .map(|nid| (nid, PointerButton::Primary))
                .or_else(|| inner.interaction.aux_button_capture());
            let cancel_cbs = collect_pointer_cancel_chain(&inner, cancel_target);
            let (cap, hovered, pressed, state_changed) =
                inner.interaction.cancel_pointer_interactions();
            let mut notified = [None; 3];
            let mut n_len = 0;
            for id in [cap, hovered, pressed].into_iter().flatten() {
                if !notified[..n_len].contains(&Some(id)) {
                    notified[n_len] = Some(id);
                    n_len += 1;
                    crate::view_tree::sync::notify_selector_state_change(&mut inner, id);
                }
            }
            if state_changed {
                inner.mark_dirty();
            }
            (cancel_cbs, state_changed)
        };
        let had_cb = !cancel_cbs.is_empty();
        for (cb, ev) in cancel_cbs {
            krui_signals::batch(|| cb(ev));
        }
        changed || had_cb
    }

    /// Returns `true` while an active pointer-captured text selection drag is in progress.
    pub fn is_text_drag_selecting(&self) -> bool {
        let inner = self.inner.borrow();
        let Some(nid) = inner.interaction.selecting_node() else {
            return false;
        };
        inner.interaction.pointer_capture() == Some(nid)
            && inner.node(nid).is_some_and(is_node_text_selectable)
    }

    /// Advances edge autoscroll and extends text selection while pointer drag pauses outside bounds.
    pub fn tick_pointer_drag_autoscroll(&mut self, dt_secs: f32) -> bool {
        if !dt_secs.is_finite() {
            return false;
        }
        let dt = dt_secs.clamp(0.0, 0.1);
        if dt <= 0.0 {
            return false;
        }
        let mut inner = self.inner.borrow_mut();
        let Some(nid) = inner.interaction.selecting_node() else {
            return false;
        };
        let Some((px, py)) = inner.interaction.last_pointer_pos() else {
            return false;
        };
        let (dx, dy) = compute_drag_autoscroll_step(&mut inner, nid, (px, py), dt);
        if dx == 0.0 && dy == 0.0 {
            return false;
        }
        let _ = apply_text_selection_drag(&mut inner, px, py);
        inner.mark_dirty();
        true
    }
}

fn collect_pointer_cancel_chain(
    inner: &ViewTreeInner,
    target: Option<(NodeId, PointerButton)>,
) -> Vec<crate::view_tree::focus_pointer::PointerCallback> {
    let Some((start_id, button)) = target else {
        return Vec::new();
    };
    let modal = crate::view_tree::semantics::active_modal_dialog(inner);
    if modal.is_some() && !crate::view_tree::semantics::is_node_within_active_modal(inner, start_id)
    {
        return Vec::new();
    }
    let pos = inner.interaction.last_pointer_pos().unwrap_or((0.0, 0.0));
    let mut cbs = Vec::new();
    let mut cur = Some(start_id);
    for _ in 0..inner.dom.nodes().len().max(1) {
        let Some(nid) = cur else { break };
        let Some(node) = inner.node(nid) else { break };
        if !node.is_disabled()
            && let Some(cb) = inner
                .listeners(nid)
                .and_then(|l| l.on_pointer_cancel.clone())
        {
            let ev = build_pointer_event_for_node(
                inner,
                nid,
                pos,
                (0.0, 0.0),
                PointerEventMeta {
                    button,
                    click_count: 0,
                    mods: Mods::default(),
                },
            );
            cbs.push((cb, ev));
        }
        if modal == Some(nid) {
            break;
        }
        cur = node.parent;
    }
    cbs
}

fn collect_hover_chain(inner: &ViewTreeInner, start: Option<NodeId>) -> Vec<NodeId> {
    let mut chain = Vec::with_capacity(8);
    let mut cur = start;
    for _ in 0..inner.dom.nodes().len().max(1) {
        let Some(nid) = cur else { break };
        chain.push(nid);
        cur = inner.node(nid).and_then(|n| n.parent);
    }
    chain
}

/// Updates `inner.hovered_node` and invalidates selectors for every ancestor/leaf entering or
/// leaving the hovered ancestor chain (needed for CSS `group-hover` / ancestor `:hover` rules).
pub(crate) fn set_hovered_node_and_notify(
    inner: &mut ViewTreeInner,
    new_hover: Option<NodeId>,
) -> bool {
    let prev = inner.interaction.hovered_node();
    if prev == new_hover {
        return false;
    }
    let old_chain = collect_hover_chain(inner, prev);
    let new_chain = collect_hover_chain(inner, new_hover);
    inner.interaction.set_hovered_node(new_hover);
    let common_suffix = old_chain
        .iter()
        .rev()
        .zip(new_chain.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let old_diff = &old_chain[..old_chain.len() - common_suffix];
    let new_diff = &new_chain[..new_chain.len() - common_suffix];
    for &nid in old_diff.iter().chain(new_diff.iter()) {
        crate::view_tree::transitions::commit_node_transitions_from_style(inner, nid, None);
    }
    for &nid in old_diff.iter().chain(new_diff.iter()) {
        let _ = crate::view_tree::sync::notify_single_node_selector_state(inner, nid);
    }
    true
}
