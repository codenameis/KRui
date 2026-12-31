//! Pointer release, click activation, drag dispatch, and programmatic focus assignment.

use super::{PointerCallback, notify_pressed_pair, take_pointer_up_callback};
use crate::view_tree::controls::{
    ControlActivationCallbacks, SliderUpdateMode, apply_slider_pointer_at,
    take_slider_release_change,
};
use crate::view_tree::events::activate_control_on_pointer_release;
use crate::view_tree::focus_transition::{FocusTransitionCallbacks, transition_focus};
use crate::view_tree::form_submit::invoke_post_activation_actions;
use crate::view_tree::hit_test::{
    hit_test_hover_node, hit_test_interactive_node, node_contains_screen_point,
};
use crate::view_tree::key_routing::Mods;
use crate::view_tree::pointer_capture::run_pointer_down;
use crate::view_tree::scroll::apply_scrollbar_pointer_drag;
use crate::view_tree::select_popup::hit_select_popup_row;
use crate::view_tree::style_bridge::semantic_visibility::{
    is_node_a11y_visible, is_node_within_active_modal,
};
use crate::view_tree::style_bridge::world_geom::effective_node_world_matrix_and_rect;
use crate::view_tree::text_selection_granularity::{
    SelectionGranularity, apply_text_selection_drag,
};
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_signals::batch;
use std::rc::Rc;

struct PointerUpPrep {
    ptr_up_cb: Option<PointerCallback>,
    slider_change_cb: Option<crate::view_tree::controls::StringValCallback>,
    ctrl_act: Option<ControlActivationCallbacks>,
    click_cbs: Vec<Rc<dyn Fn()>>,
    dblclick_cbs: Vec<PointerCallback>,
    fwd_click_cb: Option<Rc<dyn Fn()>>,
    matched_press: Option<NodeId>,
    changed: bool,
}

fn collect_dblclick_bubble_chain(
    inner: &ViewTreeInner,
    start_id: NodeId,
    pos: (f32, f32),
    mods: Mods,
) -> Vec<PointerCallback> {
    if inner.interaction.last_click_count_for(start_id) != 2 {
        return Vec::new();
    }
    let modal = crate::view_tree::semantics::active_modal_dialog(inner);
    if modal.is_some() && !is_node_within_active_modal(inner, start_id) {
        return Vec::new();
    }
    let mut cbs = Vec::new();
    let mut cur = Some(start_id);
    for _ in 0..inner.dom.nodes().len().max(1) {
        let Some(nid) = cur else { break };
        let Some(node) = inner.node(nid) else { break };
        if node.is_disabled() {
            return Vec::new();
        }
        if let Some(cb) = inner.listeners(nid).and_then(|l| l.on_dblclick.clone()) {
            let ev = crate::view_tree::pointer_events::build_pointer_event_for_node(
                inner,
                nid,
                pos,
                (0.0, 0.0),
                crate::view_tree::pointer_events::PointerEventMeta {
                    button: crate::view_tree::pointer_events::PointerButton::Primary,
                    click_count: 2,
                    mods,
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

fn resolve_pointer_up_inner(
    inner: &mut ViewTreeInner,
    x: f32,
    y: f32,
    mods: Mods,
) -> PointerUpPrep {
    inner.interaction.set_last_pointer_pos(Some((x, y)));
    let cap = inner.interaction.take_pointer_capture();
    inner.interaction.set_pointer_inside_captured(false);
    let had_scroll_drag = inner.interaction.take_scrollbar_drag().is_some();
    let pressed = inner.interaction.take_pressed_node();
    notify_pressed_pair(inner, pressed, None);
    let mut slider_change_cb = None;
    if let Some(nid) = inner.interaction.take_selecting_node() {
        slider_change_cb = take_slider_release_change(inner, nid);
        if let Some(ed) = inner.dom.sparse_mut().text_edits.get_mut(&nid)
            && ed.selection_anchor_char_idx == Some(ed.cursor_char_idx)
        {
            ed.selection_anchor_char_idx = None;
        }
    }
    inner
        .interaction
        .set_selection_granularity(SelectionGranularity::Char);
    let in_popup = hit_select_popup_row(inner, x, y).is_some();
    let release_hit = (!in_popup)
        .then(|| hit_test_interactive_node(inner, x, y))
        .flatten();
    let hover_hit = (!in_popup)
        .then(|| hit_test_hover_node(inner, x, y))
        .flatten();
    if crate::view_tree::pointer_capture::set_hovered_node_and_notify(inner, hover_hit) {
        if inner.dirty.tooltip_drawn_last_frame() || super::has_active_hover_tooltip_target(inner) {
            inner.mark_dirty();
        } else {
            inner.mark_restyle_pending();
        }
    }
    crate::view_tree::pointer_vars::update_hover_pointer_coords(
        inner,
        inner.interaction.hovered_node(),
        x,
        y,
    );
    let ptr_up_cb = take_pointer_up_callback(inner, cap.or(release_hit), (x, y), mods);
    let matched_press = pressed.filter(|&pid| {
        !in_popup && release_hit == Some(pid) && node_contains_screen_point(inner, pid, x, y)
    });
    let (ctrl_act, toggled) = match matched_press {
        Some(pid) => activate_control_on_pointer_release(inner, pid),
        None => (None, false),
    };
    let click_cbs = matched_press
        .map(|pid| crate::view_tree::events::collect_click_bubble_chain(inner, pid))
        .unwrap_or_default();
    let dblclick_cbs = matched_press
        .map(|pid| collect_dblclick_bubble_chain(inner, pid, (x, y), mods))
        .unwrap_or_default();
    let fwd_click_cb = matched_press
        .filter(|&pid| inner.node(pid).is_some_and(|n| !n.is_disabled()))
        .and_then(|pid| crate::view_tree::semantics::take_forwarded_label_click(inner, pid));
    let changed = had_scroll_drag
        || cap.is_some()
        || pressed.is_some()
        || ptr_up_cb.is_some()
        || toggled
        || !click_cbs.is_empty()
        || !dblclick_cbs.is_empty()
        || fwd_click_cb.is_some();
    if pressed.is_some() || cap.is_some() {
        inner.mark_dirty();
    }
    PointerUpPrep {
        ptr_up_cb,
        slider_change_cb,
        ctrl_act,
        click_cbs,
        dblclick_cbs,
        fwd_click_cb,
        matched_press,
        changed,
    }
}

impl ViewTree {
    /// Marks the interactive node under `(x, y)` as pressed (`:active`), transitions focus,
    /// positions the input caret, or selects an option inside an open Top-Layer `<select>` popup.
    pub fn dispatch_pointer_down(&mut self, x: f32, y: f32) -> bool {
        run_pointer_down(self, x, y, Mods::default(), None)
    }

    /// Releases the pointer at the last known pointer position.
    pub fn dispatch_pointer_up(&mut self) -> bool {
        let (rx, ry) = self
            .inner
            .borrow()
            .interaction
            .last_pointer_pos()
            .unwrap_or((-10_000.0, -10_000.0));
        self.dispatch_pointer_up_at(rx, ry)
    }

    /// Releases the pointer at `(x, y)`, firing `onpointerup` on capture and `onclick` inside pressed bounds.
    pub fn dispatch_pointer_up_at(&mut self, x: f32, y: f32) -> bool {
        self.dispatch_pointer_up_with_mods(x, y, Mods::default())
    }

    /// Releases the primary pointer at `(x, y)` with keyboard modifier flags `mods`.
    pub fn dispatch_pointer_up_with_mods(&mut self, x: f32, y: f32, mods: Mods) -> bool {
        let prep = resolve_pointer_up_inner(&mut self.inner.borrow_mut(), x, y, mods);
        if let Some((cb, ev)) = prep.ptr_up_cb {
            batch(|| cb(ev));
        }
        if let Some((cb, val)) = prep.slider_change_cb {
            batch(|| cb(val));
        }
        if let Some(act) = prep.ctrl_act {
            act.invoke();
        }
        let mut clicked = false;
        for cb in prep.click_cbs {
            batch(|| cb());
            clicked = true;
        }
        for (cb, ev) in prep.dblclick_cbs {
            batch(|| cb(ev));
            clicked = true;
        }
        if let Some(cb) = prep.fwd_click_cb {
            batch(|| cb());
            clicked = true;
        }
        if let Some(pid) = prep.matched_press {
            clicked |= invoke_post_activation_actions(self, pid);
        }
        clicked || prep.changed
    }

    /// Dispatches pointer movement at `(x, y)` to active capture or hover targets and `onpointermove`.
    pub fn dispatch_pointer_move(&mut self, x: f32, y: f32) -> bool {
        self.dispatch_pointer_move_with_mods(x, y, Mods::default())
    }

    /// Updates the active text selection range, slider value, or scrollbar thumb while dragging the mouse.
    pub fn dispatch_pointer_drag(&mut self, x: f32, y: f32) -> bool {
        let scroll_drag = {
            let mut inner = self.inner.borrow_mut();
            inner.interaction.set_last_pointer_pos(Some((x, y)));
            apply_scrollbar_pointer_drag(&mut inner, x, y)
        };
        if let Some((scroll_cb, changed)) = scroll_drag {
            if let Some(cb) = scroll_cb {
                batch(|| cb());
            }
            return changed;
        }
        let slider_drag = {
            let mut inner = self.inner.borrow_mut();
            try_apply_slider_drag(&mut inner, x, y)
        };
        if let Some(act) = slider_drag {
            act.invoke();
            return true;
        }
        let mut inner = self.inner.borrow_mut();
        apply_text_selection_drag(&mut inner, x, y)
    }

    /// Finishes a mouse drag gesture on mouse button release.
    pub fn end_pointer_drag(&mut self) {
        let has_active = {
            let inner = self.inner.borrow();
            inner.interaction.pressed_node().is_some()
                || inner.interaction.pointer_capture().is_some()
        };
        if has_active {
            let _ = self.dispatch_pointer_up();
            return;
        }
        let slider_change_cb = {
            let mut inner = self.inner.borrow_mut();
            inner.interaction.set_scrollbar_drag(None);
            inner
                .interaction
                .set_selection_granularity(SelectionGranularity::Char);
            let mut chg = None;
            if let Some(nid) = inner.interaction.take_selecting_node() {
                chg = take_slider_release_change(&mut inner, nid);
                if let Some(ed) = inner.dom.sparse_mut().text_edits.get_mut(&nid)
                    && ed.selection_anchor_char_idx == Some(ed.cursor_char_idx)
                {
                    ed.selection_anchor_char_idx = None;
                }
            }
            chg
        };
        if let Some((cb, val)) = slider_change_cb {
            batch(|| cb(val));
        }
    }
}

fn try_apply_slider_drag(
    inner: &mut ViewTreeInner,
    x: f32,
    y: f32,
) -> Option<ControlActivationCallbacks> {
    let nid = inner.interaction.selecting_node()?;
    if !inner
        .node(nid)
        .is_some_and(|n| n.role == SemanticRole::Slider)
    {
        return None;
    }
    let (world_affine, local_rect) = effective_node_world_matrix_and_rect(inner, nid);
    let (lx, _ly) = world_affine.inverse()?.transform_point(x, y);
    apply_slider_pointer_at(inner, nid, lx, local_rect, SliderUpdateMode::DragInputOnly)
}

pub(crate) fn set_focus_to_node_inner(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
) -> Option<FocusTransitionCallbacks> {
    if inner.style.needs_restyle() {
        crate::view_tree::sync::flush_pending_restyle(inner);
    }
    let has_focus_listener = inner
        .listeners(node_id)
        .is_some_and(|l| l.on_focus.is_some() || l.on_blur.is_some());
    let has_tabindex = inner.control(node_id).is_some_and(|c| c.tabindex.is_some());
    let can_focus = is_node_a11y_visible(inner, node_id)
        && is_node_within_active_modal(inner, node_id)
        && inner.node(node_id).is_some_and(|n| {
            !n.is_disabled() && (n.role.is_focusable() || has_tabindex || has_focus_listener)
        });
    if !can_focus {
        return None;
    }
    let prev_focus = inner
        .a11y_engine
        .focused_id()
        .and_then(|id| NodeId::try_from(id).ok());
    if prev_focus == Some(node_id) {
        if inner.interaction.set_caret_visible(true) {
            inner.mark_node_paint_only_dirty(node_id);
        }
        return Some(FocusTransitionCallbacks::default());
    }
    let cbs = transition_focus(inner, Some(node_id));
    let _ = inner.interaction.set_caret_visible(true);
    if let Some(prev) = prev_focus {
        inner.mark_node_paint_only_dirty(prev);
    }
    inner.mark_node_paint_only_dirty(node_id);
    Some(cbs)
}
