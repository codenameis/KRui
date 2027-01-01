//! Auxiliary button, move, relative motion, context menu, and wheel dispatch.

use super::{
    PointerButton, PointerCallback, PointerEvent, PointerEventMeta, WheelCallback, WheelEvent,
    build_pointer_event_for_node, compute_node_local_coords,
};
use crate::view_tree::hit_test::{
    hit_test_hover_node, hit_test_interactive_node, node_contains_screen_point,
};
use crate::view_tree::key_routing::Mods;
use crate::view_tree::select_popup::try_handle_select_popup_scroll;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_signals::batch;
use krui_ui_types::scope_prevent_default_wheel;

impl ViewTree {
    pub(super) fn dispatch_aux_button_down(
        &mut self,
        x: f32,
        y: f32,
        button: PointerButton,
        mods: Mods,
    ) -> bool {
        let prep = {
            let mut inner = self.inner.borrow_mut();
            inner.interaction.set_last_pointer_pos(Some((x, y)));
            if inner.style.is_stylo_dirty() {
                crate::view_tree::sync::flush_pending_restyle(&mut inner);
            }
            let target = inner
                .interaction
                .pointer_lock()
                .filter(|&id| inner.node(id).is_some_and(|n| !n.is_disabled()))
                .or_else(|| hit_test_interactive_node(&inner, x, y));
            target.and_then(|nid| {
                if inner.interaction.aux_button_capture().is_none() {
                    inner
                        .interaction
                        .set_aux_button_capture(Some((nid, button)));
                }
                let ev = build_pointer_event_for_node(
                    &inner,
                    nid,
                    (x, y),
                    (0.0, 0.0),
                    PointerEventMeta {
                        button,
                        click_count: 1,
                        mods,
                    },
                );
                inner
                    .node(nid)
                    .is_some_and(|n| !n.is_disabled())
                    .then(|| inner.listeners(nid).and_then(|l| l.on_pointer_down.clone()))
                    .flatten()
                    .map(|cb| (cb, ev))
            })
        };
        if let Some((cb, ev)) = prep {
            batch(|| cb(ev));
            true
        } else {
            false
        }
    }

    pub(super) fn dispatch_aux_button_up(
        &mut self,
        x: f32,
        y: f32,
        button: PointerButton,
        mods: Mods,
    ) -> bool {
        let (up_cb, ctx_cb) = {
            let mut inner = self.inner.borrow_mut();
            inner.interaction.set_last_pointer_pos(Some((x, y)));
            let captured = inner
                .interaction
                .aux_button_capture()
                .filter(|(_, b)| *b == button)
                .map(|(nid, _)| nid);
            if captured.is_some() {
                inner.interaction.set_aux_button_capture(None);
            }
            let release_hit = hit_test_interactive_node(&inner, x, y);
            let target = inner
                .interaction
                .pointer_lock()
                .filter(|&id| inner.node(id).is_some_and(|n| !n.is_disabled()))
                .or(captured)
                .or(release_hit);
            let up_cb = target
                .filter(|&id| inner.node(id).is_some_and(|n| !n.is_disabled()))
                .and_then(|id| {
                    let ev = build_pointer_event_for_node(
                        &inner,
                        id,
                        (x, y),
                        (0.0, 0.0),
                        PointerEventMeta {
                            button,
                            click_count: 1,
                            mods,
                        },
                    );
                    inner
                        .listeners(id)
                        .and_then(|l| l.on_pointer_up.clone())
                        .map(|cb| (cb, ev))
                });
            let ctx_cb = if button == PointerButton::Secondary
                && inner.interaction.pointer_lock().is_none()
            {
                let ctx_start = captured
                    .filter(|&id| node_contains_screen_point(&inner, id, x, y))
                    .or(release_hit);
                find_context_menu_handler(&inner, ctx_start, (x, y), mods)
            } else {
                None
            };
            (up_cb, ctx_cb)
        };
        let mut handled = false;
        if let Some((cb, ev)) = up_cb {
            batch(|| cb(ev));
            handled = true;
        }
        if let Some((cb, ev)) = ctx_cb {
            batch(|| cb(ev));
            handled = true;
        }
        handled
    }

    /// Dispatches pointer movement at `(x, y)` with keyboard modifiers and deltas.
    pub fn dispatch_pointer_move_with_mods(&mut self, x: f32, y: f32, mods: Mods) -> bool {
        if !(x.is_finite() && y.is_finite()) {
            return false;
        }
        let (ptr_move_cbs, hover_changed) = {
            let mut inner = self.inner.borrow_mut();
            let prev = inner.interaction.last_pointer_pos().unwrap_or((x, y));
            let delta = (x - prev.0, y - prev.1);
            inner.interaction.set_last_pointer_pos(Some((x, y)));
            if inner.style.is_stylo_dirty() {
                crate::view_tree::sync::flush_pending_restyle(&mut inner);
            }
            if let Some(cap_id) = inner.interaction.effective_pointer_capture() {
                let (cb, changed) =
                    inner.apply_captured_pointer_move_opts(cap_id, x, y, delta, mods);
                ([cb, None], changed)
            } else if let Some(popup_changed) =
                crate::view_tree::select_popup::try_handle_select_popup_pointer_move(
                    &mut inner, x, y,
                )
            {
                return popup_changed;
            } else {
                dispatch_unconstrained_pointer_move(&mut inner, (x, y), delta, mods)
            }
        };
        let mut fired = false;
        for (cb, ev) in ptr_move_cbs.into_iter().flatten() {
            batch(|| cb(ev));
            fired = true;
        }
        fired || hover_changed
    }

    /// Delivers raw relative pointer deltas `(dx, dy)` exclusively to the active pointer-locked node.
    pub fn dispatch_relative_pointer_motion(&mut self, dx: f32, dy: f32, mods: Mods) -> bool {
        if !(dx.is_finite() && dy.is_finite()) || (dx == 0.0 && dy == 0.0) {
            return false;
        }
        let prep = {
            let inner = self.inner.borrow();
            let Some(lock_id) = inner
                .interaction
                .pointer_lock()
                .filter(|&id| inner.node(id).is_some_and(|n| !n.is_disabled()))
            else {
                return false;
            };
            let (px, py) = inner.interaction.last_pointer_pos().unwrap_or((0.0, 0.0));
            let (local_x, local_y) = compute_node_local_coords(&inner, lock_id, px, py);
            let ev = PointerEvent {
                x: px,
                y: py,
                local_x,
                local_y,
                delta_x: dx,
                delta_y: dy,
                button: PointerButton::Primary,
                buttons: inner.interaction.held_buttons(),
                click_count: 0,
                mods,
                pointer_locked: true,
            };
            inner
                .listeners(lock_id)
                .and_then(|l| l.on_pointer_move.clone())
                .map(|cb| (cb, ev))
        };
        if let Some((cb, ev)) = prep {
            batch(|| cb(ev));
            true
        } else {
            false
        }
    }

    /// Dispatches wheel input (`delta_x`, `delta_y`, `mods`) through `onwheel` listeners before ancestor scrolling.
    pub fn dispatch_wheel(
        &mut self,
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
        mods: Mods,
    ) -> bool {
        self.inner
            .borrow_mut()
            .interaction
            .touch_mut()
            .cancel_fling();
        if let Some(popup_handled) =
            try_handle_select_popup_scroll(&mut self.inner.borrow_mut(), x, y, delta_y)
        {
            return popup_handled;
        }
        let chain = {
            let inner = self.inner.borrow();
            if inner
                .dom
                .sparse()
                .listeners
                .values()
                .any(|l| l.on_wheel.is_some())
            {
                let start = crate::view_tree::hit_test::hit_test_any_node(&inner, x, y);
                collect_wheel_handlers(&inner, start, (x, y), (delta_x, delta_y), mods)
            } else {
                Vec::new()
            }
        };
        for (cb, ev) in chain {
            let (ret, flag_prevented) = scope_prevent_default_wheel(|| batch(|| cb(ev)));
            if ret || flag_prevented {
                return true;
            }
        }
        self.dispatch_scroll_2d_internal(x, y, delta_x, delta_y)
    }
}

/// Walks ancestors from `start` to locate the nearest enabled `on_pointer_move` handler
/// within the active modal boundary.
pub(crate) fn find_pointer_move_handler_node(
    inner: &ViewTreeInner,
    start: Option<NodeId>,
) -> Option<NodeId> {
    let modal = crate::view_tree::semantics::active_modal_dialog(inner);
    if let (Some(_), Some(s)) = (modal, start)
        && !crate::view_tree::semantics::is_node_within_active_modal(inner, s)
    {
        return None;
    }
    let mut cur = start;
    while let Some(nid) = cur {
        let Some(node) = inner.node(nid) else { break };
        if node.is_disabled() {
            return None;
        }
        if inner
            .listeners(nid)
            .is_some_and(|l| l.on_pointer_move.is_some())
        {
            return Some(nid);
        }
        if modal == Some(nid) {
            break;
        }
        cur = node.parent;
    }
    None
}

fn dispatch_unconstrained_pointer_move(
    inner: &mut ViewTreeInner,
    (x, y): (f32, f32),
    delta: (f32, f32),
    mods: Mods,
) -> ([Option<PointerCallback>; 2], bool) {
    let prev_move = find_pointer_move_handler_node(inner, inner.interaction.hovered_node());
    let new_hover = hit_test_hover_node(inner, x, y);
    let hover_changed =
        if crate::view_tree::pointer_capture::set_hovered_node_and_notify(inner, new_hover) {
            inner.mark_hover_state_changed();
            true
        } else {
            false
        };
    crate::view_tree::pointer_vars::update_hover_pointer_coords(inner, new_hover, x, y);
    let next_move = find_pointer_move_handler_node(inner, new_hover);
    let exit_cb = if prev_move != next_move {
        prev_move
            .filter(|&nid| inner.node(nid).is_some_and(|n| !n.is_disabled()))
            .and_then(|nid| {
                let ev = build_pointer_event_for_node(
                    inner,
                    nid,
                    (x, y),
                    (0.0, 0.0),
                    PointerEventMeta {
                        button: PointerButton::Primary,
                        click_count: 0,
                        mods,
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
    let move_cb = next_move
        .filter(|&nid| inner.node(nid).is_some_and(|n| !n.is_disabled()))
        .and_then(|nid| {
            let ev = build_pointer_event_for_node(
                inner,
                nid,
                (x, y),
                delta,
                PointerEventMeta {
                    button: PointerButton::Primary,
                    click_count: 0,
                    mods,
                },
            );
            inner
                .listeners(nid)
                .and_then(|l| l.on_pointer_move.clone())
                .map(|cb| (cb, ev))
        });
    ([exit_cb, move_cb], hover_changed)
}

fn find_context_menu_handler(
    inner: &ViewTreeInner,
    start: Option<NodeId>,
    (x, y): (f32, f32),
    mods: Mods,
) -> Option<PointerCallback> {
    let modal = crate::view_tree::semantics::active_modal_dialog(inner);
    if let (Some(_), Some(s)) = (modal, start)
        && !crate::view_tree::semantics::is_node_within_active_modal(inner, s)
    {
        return None;
    }
    let mut cur = start;
    while let Some(nid) = cur {
        let Some(node) = inner.node(nid) else { break };
        if !node.is_disabled()
            && let Some(cb) = inner.listeners(nid).and_then(|l| l.on_context_menu.clone())
        {
            let ev = build_pointer_event_for_node(
                inner,
                nid,
                (x, y),
                (0.0, 0.0),
                PointerEventMeta {
                    button: PointerButton::Secondary,
                    click_count: 1,
                    mods,
                },
            );
            return Some((cb, ev));
        }
        if modal == Some(nid) {
            break;
        }
        cur = node.parent;
    }
    None
}

fn collect_wheel_handlers(
    inner: &ViewTreeInner,
    start: Option<NodeId>,
    (x, y): (f32, f32),
    (delta_x, delta_y): (f32, f32),
    mods: Mods,
) -> Vec<WheelCallback> {
    let modal = crate::view_tree::semantics::active_modal_dialog(inner);
    if let (Some(_), Some(s)) = (modal, start)
        && !crate::view_tree::semantics::is_node_within_active_modal(inner, s)
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut cur = start;
    while let Some(nid) = cur {
        let Some(node) = inner.node(nid) else { break };
        if !node.is_disabled()
            && let Some(cb) = inner.listeners(nid).and_then(|l| l.on_wheel.clone())
        {
            let (local_x, local_y) = compute_node_local_coords(inner, nid, x, y);
            out.push((
                cb,
                WheelEvent {
                    x,
                    y,
                    local_x,
                    local_y,
                    delta_x,
                    delta_y,
                    mods,
                },
            ));
        }
        if modal == Some(nid) {
            break;
        }
        cur = node.parent;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn pointer_move_bubbles_from_canvas_child_with_scrolled_local_coords() {
        let mut tree = ViewTree::new();
        tree.set_unstyled(true);
        let scroll = tree.create_html_element(None, "div");
        tree.set_inline_style(scroll, "width: 300px; height: 200px; overflow-y: scroll;");
        let stage = tree.create_html_element(Some(scroll), "div");
        tree.set_inline_style(stage, "position: relative; width: 260px; height: 240px;");
        let layer = tree.create_html_element(Some(stage), "div");
        tree.set_inline_style(
            layer,
            "position: absolute; top: 0px; left: 0px; width: 260px; height: 240px;",
        );
        let canvas = tree.create_html_element(Some(layer), "canvas");
        tree.set_inline_style(canvas, "display: block; width: 260px; height: 240px;");
        let sibling = tree.create_html_element(Some(scroll), "div");
        tree.set_inline_style(sibling, "width: 260px; height: 200px;");

        let events: Rc<RefCell<Vec<(f32, f32)>>> = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&events);
        tree.set_on_pointer_move_event(stage, move |ev| {
            log.borrow_mut().push((ev.local_x, ev.local_y));
        });

        drop(tree.build_paint_scene(300, 200));
        assert!(tree.dispatch_pointer_move(80.0, 50.0));
        assert_eq!(*events.borrow(), vec![(80.0, 50.0)]);

        // Scroll container down by 120px and verify local_y reflects scrolled stage origin.
        events.borrow_mut().clear();
        assert!(tree.dispatch_scroll(100.0, 100.0, -120.0));
        drop(tree.build_paint_scene(300, 200));
        assert!(tree.dispatch_pointer_move(90.0, 40.0));
        assert_eq!(*events.borrow(), vec![(90.0, 160.0)]);

        // Moving onto sibling sends a single exit move with out-of-bounds local_y (> 240).
        events.borrow_mut().clear();
        assert!(tree.dispatch_pointer_move(90.0, 150.0));
        let recorded = events.borrow().clone();
        assert_eq!(recorded.len(), 1);
        assert!(
            recorded[0].1 > 240.0,
            "expected exit local_y > 240, got {:?}",
            recorded[0]
        );

        // Re-enter stage, then leave window via dispatch_pointer_leave.
        events.borrow_mut().clear();
        assert!(tree.dispatch_pointer_move(60.0, 30.0));
        events.borrow_mut().clear();
        assert!(tree.dispatch_pointer_leave());
        let leave_ev = events.borrow().clone();
        assert_eq!(leave_ev.len(), 1);
        assert!(leave_ev[0].0 < -1_000.0 && leave_ev[0].1 < -1_000.0);
    }
}
