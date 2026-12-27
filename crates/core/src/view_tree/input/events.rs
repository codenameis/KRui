//! Click, window focus loss, cursor selection, and focus clearing dispatch on `ViewTree`.

use crate::view_tree::controls::{
    activate_control_node, resolve_label_target_node, ControlActivationCallbacks,
};
use crate::view_tree::focus_pointer::{apply_pointer_down_at_opts, transition_focus_with_origin};
use crate::view_tree::key_routing::Mods;
use crate::view_tree::media_nodes::invoke_post_activation_actions;
use crate::view_tree::node::FocusOrigin;
use crate::view_tree::pointer_events::{
    build_pointer_event_for_node, PointerButton, PointerEventMeta,
};
pub(crate) use crate::view_tree::scroll::compute_max_scroll_y;
use crate::view_tree::select_popup::{close_select_popup, toggle_select_popup_on_click};
use crate::view_tree::text_selection_granularity::{
    apply_click_selection_from_local_coords, ClickSelectionRequest,
};
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_signals::batch;
use std::rc::Rc;

pub(crate) type BlurChangeCallback = (Rc<dyn Fn(String)>, String);

pub(crate) fn activate_control_on_pointer_release(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
) -> (Option<ControlActivationCallbacks>, bool) {
    let target_id = resolve_label_target_node(inner, node_id).unwrap_or(node_id);
    let is_combo = inner
        .node(target_id)
        .is_some_and(|n| !n.is_disabled() && n.role == SemanticRole::ComboBox);
    if is_combo {
        let toggled = toggle_select_popup_on_click(inner, target_id);
        (None, toggled)
    } else {
        let act = activate_control_node(inner, node_id);
        let has_act = act.is_some();
        (act, has_act)
    }
}

pub(crate) fn take_pending_blur_change(
    inner: &mut ViewTreeInner,
    old_focus: Option<NodeId>,
    new_focus: Option<NodeId>,
) -> Option<BlurChangeCallback> {
    if old_focus == new_focus {
        return None;
    }
    let old_nid = old_focus?;
    if inner
        .text_edit(old_nid)
        .is_some_and(|e| e.ime_state.pending_blur_commit.is_some())
    {
        return None;
    }
    let cur_text = inner.node(old_nid)?.text.clone();
    let changed = inner.dom.text_edit_mut(old_nid).is_some_and(|ed| {
        if cur_text != ed.committed_value_on_focus {
            ed.committed_value_on_focus = cur_text.clone();
            true
        } else {
            false
        }
    });
    if changed {
        inner
            .listeners(old_nid)
            .and_then(|l| l.on_change.clone())
            .map(|cb| (cb, cur_text))
    } else {
        None
    }
}

pub(crate) fn mark_focus_entered(inner: &mut ViewTreeInner, new_focus: Option<NodeId>) {
    let Some(nid) = new_focus else {
        return;
    };
    let Some((role, cur_text)) = inner.node(nid).map(|n| (n.role, n.text.clone())) else {
        return;
    };
    if role.is_text_editable() || inner.dom.sparse().text_edits.contains_key(&nid) {
        inner.ensure_text_edit(nid).committed_value_on_focus = cur_text;
    }
}

pub(crate) fn apply_click_caret_and_selection_opts(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    req: ClickSelectionRequest,
) {
    apply_click_selection_from_local_coords(inner, nid, req);
}

/// Collects click handlers from `start_id` upward in bubble order, stopping on disabled nodes
/// or listeners marked `stop_click_propagation`.
pub(crate) fn collect_click_bubble_chain(
    inner: &ViewTreeInner,
    start_id: NodeId,
) -> Vec<Rc<dyn Fn()>> {
    let modal = crate::view_tree::semantics::active_modal_dialog(inner);
    if modal.is_some() && !crate::view_tree::semantics::is_node_within_active_modal(inner, start_id)
    {
        return Vec::new();
    }
    let mut cbs = Vec::new();
    let mut cur = Some(start_id);
    for _ in 0..inner.dom.nodes().len().max(1) {
        let Some(nid) = cur else {
            break;
        };
        let Some(node) = inner.node(nid) else {
            break;
        };
        if node.is_disabled() {
            return Vec::new();
        }
        if let Some(listeners) = inner.listeners(nid) {
            if let Some(cb) = &listeners.on_click {
                cbs.push(Rc::clone(cb));
            }
            if listeners.stop_click_propagation {
                break;
            }
        }
        if modal == Some(nid) {
            break;
        }
        cur = node.parent;
    }
    cbs
}

impl ViewTree {
    /// Clears focus and any active text selection from all widgets (or closes an open `<select>`
    /// dropdown popup first without losing `<select>` focus).
    pub fn clear_focus(&mut self) -> bool {
        let (focus_cbs, changed) = {
            let mut inner = self.inner.borrow_mut();
            if let Some(blur_opt) = crate::view_tree::semantics::handle_escape_top_layer(&mut inner)
            {
                drop(inner);
                if let Some(cbs) = blur_opt {
                    cbs.invoke();
                }
                return true;
            }
            let had_focus = inner.a11y_engine.focused_id().is_some();
            let had_sel_owner = inner.interaction.selection_owner().is_some();
            let focus_cbs =
                transition_focus_with_origin(&mut inner, None, FocusOrigin::Programmatic);
            let mut changed = had_focus || had_sel_owner || focus_cbs.ime_blur_input.is_some();
            inner.interaction.clear_focus_pointer_state();
            for (_, ed) in inner.dom.text_edits_iter_mut() {
                if ed.selection_anchor_char_idx.take().is_some() {
                    changed = true;
                }
            }
            if changed {
                inner.mark_dirty();
            }
            (focus_cbs, changed)
        };
        focus_cbs.invoke();
        changed
    }

    /// Dispatches a complete pointer click (press + release) at `(x, y)` in logical window coordinates.
    pub fn dispatch_click(&mut self, x: f32, y: f32) -> bool {
        let ResolvedClickDispatch {
            focus_cbs,
            slider_act,
            ptr_down_cb,
            ptr_up_cb,
            ctrl_act,
            click_cbs,
            fwd_cb,
            pressed,
            changed,
        } = {
            let mut inner = self.inner.borrow_mut();
            resolve_dispatch_click_inner(&mut inner, x, y)
        };
        invoke_click_side_effects(focus_cbs, slider_act, ptr_down_cb, ptr_up_cb, ctrl_act);
        let mut clicked = false;
        for cb in click_cbs {
            batch(|| cb());
            clicked = true;
        }
        if let Some(cb) = fwd_cb {
            batch(|| cb());
            clicked = true;
        }
        if let Some(pid) = pressed {
            clicked |= invoke_post_activation_actions(self, pid);
        }
        clicked || changed
    }

    /// Dispatches a click directly on `node_id`, running bubble-order handlers with `.stop` and disabled checks.
    pub fn dispatch_click_node(&mut self, node_id: NodeId) -> bool {
        let cbs = {
            let inner = self.inner.borrow();
            collect_click_bubble_chain(&inner, node_id)
        };
        let mut handled = false;
        for cb in cbs {
            batch(|| cb());
            handled = true;
        }
        handled
    }
}

struct ResolvedClickDispatch {
    focus_cbs: crate::view_tree::focus_pointer::FocusTransitionCallbacks,
    slider_act: Option<ControlActivationCallbacks>,
    ptr_down_cb: Option<crate::view_tree::focus_pointer::PointerCallback>,
    ptr_up_cb: Option<crate::view_tree::focus_pointer::PointerCallback>,
    ctrl_act: Option<ControlActivationCallbacks>,
    click_cbs: Vec<Rc<dyn Fn()>>,
    fwd_cb: Option<Rc<dyn Fn()>>,
    pressed: Option<NodeId>,
    changed: bool,
}

fn resolve_dispatch_click_inner(
    inner: &mut ViewTreeInner,
    x: f32,
    y: f32,
) -> ResolvedClickDispatch {
    let (focus_cbs, slider_act, ptr_down_cb, down_changed) =
        apply_pointer_down_at_opts(inner, x, y, Mods::default(), None);
    let pressed = inner.interaction.take_pressed_node();
    for pid in crate::view_tree::semantics::collect_press_notification_pair(inner, pressed)
        .into_iter()
        .flatten()
    {
        crate::view_tree::sync::notify_selector_state_change(inner, pid);
    }
    inner.interaction.clear_pointer_capture_state();
    let (ctrl_act, toggled) = match pressed {
        Some(nid) => activate_control_on_pointer_release(inner, nid),
        None => (None, false),
    };
    let (ptr_up_cb, click_cbs) = pressed
        .filter(|&nid| inner.node(nid).is_some_and(|n| !n.is_disabled()))
        .map(|nid| {
            let ptr_up = inner
                .listeners(nid)
                .and_then(|l| l.on_pointer_up.clone())
                .map(|cb| {
                    let ev = build_pointer_event_for_node(
                        inner,
                        nid,
                        (x, y),
                        (0.0, 0.0),
                        PointerEventMeta {
                            button: PointerButton::Primary,
                            click_count: 1,
                            mods: Mods::default(),
                        },
                    );
                    (cb, ev)
                });
            let clicks = collect_click_bubble_chain(inner, nid);
            (ptr_up, clicks)
        })
        .unwrap_or((None, Vec::new()));
    let fwd_cb = pressed
        .filter(|&nid| inner.node(nid).is_some_and(|n| !n.is_disabled()))
        .and_then(|nid| crate::view_tree::semantics::take_forwarded_label_click(inner, nid));
    ResolvedClickDispatch {
        focus_cbs,
        slider_act,
        ptr_down_cb,
        ptr_up_cb,
        ctrl_act,
        click_cbs,
        fwd_cb,
        pressed,
        changed: down_changed || toggled,
    }
}

fn invoke_click_side_effects(
    focus_cbs: crate::view_tree::focus_pointer::FocusTransitionCallbacks,
    slider_act: Option<ControlActivationCallbacks>,
    ptr_down_cb: Option<crate::view_tree::focus_pointer::PointerCallback>,
    ptr_up_cb: Option<crate::view_tree::focus_pointer::PointerCallback>,
    ctrl_act: Option<ControlActivationCallbacks>,
) {
    focus_cbs.invoke();
    if let Some(act) = slider_act {
        act.invoke();
    }
    if let Some((cb, ev)) = ptr_down_cb {
        batch(|| cb(ev));
    }
    if let Some((cb, ev)) = ptr_up_cb {
        batch(|| cb(ev));
    }
    if let Some(act) = ctrl_act {
        act.invoke();
    }
}

impl ViewTree {
    /// Cleans up active IME composition, popup overlays, and pointer state when the OS window loses focus.
    pub fn dispatch_window_focus_lost(&mut self) -> bool {
        let finished_ime = self.ime_finish_composing();
        let mut inner = self.inner.borrow_mut();
        let mut changed = finished_ime;
        if close_select_popup(&mut inner) {
            changed = true;
        }
        if let Some(tid) = inner.interaction.take_ime_target() {
            if let Some(ed) = inner.dom.text_edit_mut(tid) {
                ed.ime_state.preedit.clear();
                ed.ime_state.preedit_cursor = None;
                ed.ime_state.pending_blur_commit = None;
            }
            if let Some(node) = inner.node_mut(tid) {
                node.set_text_dirty(true);
            }
            changed = true;
        }
        let hover_cleared =
            crate::view_tree::pointer_capture::set_hovered_node_and_notify(&mut inner, None);
        let (old_press, blur_changed) = inner.interaction.clear_on_window_blur();
        changed |= blur_changed || hover_cleared;
        if let Some(pid) = old_press {
            crate::view_tree::sync::notify_selector_state_change(&mut inner, pid);
        }
        if changed {
            inner.mark_dirty();
        }
        changed
    }
}
