//! Popover light-dismiss, `Escape` top-layer stack, label forwarding, and `<dialog>` API.

use super::{
    is_modal_dialog_open, is_node_semantically_hidden, is_popover_open, node_attr_value,
    node_has_attr, resolve_popover_trigger, set_overlay_open_or_modal_attr,
    sync_semantic_visibility,
};
use crate::view_tree::controls::resolve_label_target_node;
use crate::view_tree::focus_pointer::FocusTransitionCallbacks;
use crate::view_tree::node::ElementNode;
use crate::view_tree::select_popup::close_select_popup;
use crate::view_tree::sync::notify_selector_state_change;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_style::DisplayMode;

/// Blurs current focus if it lies inside `overlay_id`'s subtree (inclusive).
pub(crate) fn blur_focus_if_inside_overlay(
    inner: &mut ViewTreeInner,
    overlay_id: NodeId,
) -> Option<FocusTransitionCallbacks> {
    let fid = inner
        .a11y_engine
        .focused_id()
        .and_then(|id| NodeId::try_from(id).ok())?;
    if fid != overlay_id && !is_descendant_of(inner, fid, overlay_id) {
        return None;
    }
    let cbs = crate::view_tree::focus_pointer::transition_focus(inner, None);
    inner.mark_node_paint_only_dirty(fid);
    Some(cbs)
}

/// Opens or closes `[popover]` `pop_id`, updating Taffy visibility, `open_popovers`, and selectors.
pub(crate) fn set_popover_open_state(
    inner: &mut ViewTreeInner,
    pop_id: NodeId,
    open: bool,
) -> (bool, Option<FocusTransitionCallbacks>) {
    let was_open = is_popover_open(inner, pop_id);
    if was_open == open {
        return (false, None);
    }
    let blur_cbs = if open {
        inner.dom.open_popover(pop_id);
        inner.ensure_pseudo_pointer(pop_id).popover_open = true;
        None
    } else {
        inner.dom.close_popover(pop_id);
        if let Some(e) = inner.dom.pseudo_pointer_mut(pop_id) {
            e.popover_open = false;
        }
        blur_focus_if_inside_overlay(inner, pop_id)
    };
    sync_semantic_visibility(inner, pop_id);
    notify_selector_state_change(inner, pop_id);
    inner.mark_dirty();
    (true, blur_cbs)
}

/// Light-dismisses open non-manual `[popover]` elements when clicking outside them and their trigger.
pub(crate) fn dismiss_light_popovers_on_pointer_down(
    inner: &mut ViewTreeInner,
    hit: Option<NodeId>,
) -> (bool, Option<FocusTransitionCallbacks>) {
    if inner.dom.open_popovers().is_empty() {
        return (false, None);
    }
    let trigger_target =
        hit.and_then(|nid| resolve_popover_trigger(inner, nid).map(|(_, tid, _)| tid));
    let to_close: Vec<NodeId> = inner
        .dom
        .open_popovers()
        .iter()
        .copied()
        .filter(|&pid| {
            let is_manual = node_attr_value(inner, pid, "popover")
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("manual"));
            let inside_pop = hit.is_some_and(|hid| hid == pid || is_descendant_of(inner, hid, pid));
            !is_manual && !inside_pop && trigger_target != Some(pid)
        })
        .collect();
    let mut changed = false;
    let mut merged_blur: Option<FocusTransitionCallbacks> = None;
    for pid in to_close {
        let (c, blur) = set_popover_open_state(inner, pid, false);
        changed |= c;
        if let Some(b) = blur {
            merged_blur = Some(match merged_blur {
                Some(prev) => prev.merge(b),
                None => b,
            });
        }
    }
    (changed, merged_blur)
}

pub(crate) fn is_descendant_of(inner: &ViewTreeInner, mut node: NodeId, ancestor: NodeId) -> bool {
    for _ in 0..inner.dom.nodes().len() {
        let Some(pid) = inner.node(node).and_then(|n| n.parent) else {
            return false;
        };
        if pid == ancestor {
            return true;
        }
        node = pid;
    }
    false
}

/// Returns the topmost visible, semantically unhidden open modal `<dialog>`, if any.
pub(crate) fn active_modal_dialog(inner: &ViewTreeInner) -> Option<NodeId> {
    let mut open_dlg = None;
    for &root_id in inner.dom.roots() {
        find_last_visible_modal_dialog(inner, root_id, &mut open_dlg);
    }
    open_dlg
}

/// Returns `true` when no modal `<dialog>` is open or `node_id` is inside the active modal.
pub(crate) fn is_node_within_active_modal(inner: &ViewTreeInner, node_id: NodeId) -> bool {
    let Some(dlg_id) = active_modal_dialog(inner) else {
        return true;
    };
    node_id == dlg_id || is_descendant_of(inner, node_id, dlg_id)
}

/// Blurs current focus if a modal `<dialog>` is open and focus sits outside its subtree.
pub(crate) fn blur_focus_if_outside_active_modal(
    inner: &mut ViewTreeInner,
) -> Option<crate::view_tree::focus_pointer::FocusTransitionCallbacks> {
    let dlg_id = active_modal_dialog(inner)?;
    let fid = inner
        .a11y_engine
        .focused_id()
        .and_then(|id| NodeId::try_from(id).ok())?;
    if fid == dlg_id || is_descendant_of(inner, fid, dlg_id) {
        return None;
    }
    let cbs = crate::view_tree::focus_pointer::transition_focus(inner, None);
    inner.mark_node_paint_only_dirty(fid);
    Some(cbs)
}

pub(crate) fn close_descendant_popovers(
    inner: &mut ViewTreeInner,
    dlg_id: NodeId,
) -> Option<FocusTransitionCallbacks> {
    let pops: Vec<NodeId> = inner
        .dom
        .open_popovers()
        .iter()
        .copied()
        .filter(|&pid| pid != dlg_id && is_descendant_of(inner, pid, dlg_id))
        .collect();
    let mut merged: Option<FocusTransitionCallbacks> = None;
    for pid in pops {
        let (_, blur) = set_popover_open_state(inner, pid, false);
        if let Some(cbs) = blur {
            merged = Some(match merged {
                Some(prev) => prev.merge(cbs),
                None => cbs,
            });
        }
    }
    merged
}

/// Handles `Escape` on Top-Layer overlays before falling through to normal focus clearing:
/// 1) `<select>` popup, 2) topmost auto `[popover]`, 3) topmost open `<dialog open>`.
pub(crate) fn handle_escape_top_layer(
    inner: &mut ViewTreeInner,
) -> Option<Option<FocusTransitionCallbacks>> {
    if close_select_popup(inner) {
        return Some(None);
    }
    let pop_to_close = inner
        .dom
        .open_popovers()
        .iter()
        .rev()
        .copied()
        .find(|&pid| {
            node_has_attr(inner, pid, "popover")
                && !is_node_semantically_hidden(inner, pid)
                && is_node_within_active_modal(inner, pid)
                && node_attr_value(inner, pid, "popover")
                    .is_none_or(|v| !v.trim().eq_ignore_ascii_case("manual"))
        });
    if let Some(pid) = pop_to_close {
        let (_, blur) = set_popover_open_state(inner, pid, false);
        return Some(blur);
    }
    let mut open_dlg = None;
    for &root_id in inner.dom.roots() {
        find_last_visible_modal_dialog(inner, root_id, &mut open_dlg);
    }
    if let Some(dlg_id) = open_dlg {
        let mut blur = blur_focus_if_inside_overlay(inner, dlg_id);
        if let Some(pop_blur) = close_descendant_popovers(inner, dlg_id) {
            blur = Some(match blur {
                Some(prev) => prev.merge(pop_blur),
                None => pop_blur,
            });
        }
        set_overlay_open_or_modal_attr(inner, dlg_id, "modal", None);
        set_overlay_open_or_modal_attr(inner, dlg_id, "open", None);
        inner.dirty.mark_a11y_dirty();
        return Some(blur);
    }
    None
}

/// Finds the last visible, semantically unhidden open modal `<dialog>` in DOM pre-order.
pub(crate) fn find_last_visible_modal_dialog(
    inner: &ViewTreeInner,
    node_id: NodeId,
    last_open: &mut Option<NodeId>,
) {
    let Some(n) = inner.node(node_id) else {
        return;
    };
    if !n.alive()
        || n.style.layout.display == DisplayMode::None
        || is_node_semantically_hidden(inner, node_id)
        || (n.is_pointer_events_none() && n.style.paint.opacity <= 0.0)
    {
        return;
    }
    if !n.is_visibility_hidden() && is_modal_dialog_open(inner, node_id) {
        *last_open = Some(node_id);
    }
    for &child_id in &n.children {
        find_last_visible_modal_dialog(inner, child_id, last_open);
    }
}

/// Returns both a `<label>` node and its associated control target when `nid_opt` is a `<label>`.
pub(crate) fn collect_press_notification_pair(
    inner: &ViewTreeInner,
    nid_opt: Option<NodeId>,
) -> [Option<NodeId>; 2] {
    let target = nid_opt.and_then(|id| resolve_label_target_node(inner, id));
    [nid_opt, target.filter(|&tid| Some(tid) != nid_opt)]
}

/// Extracts `on_click` callback from a `<label>`'s forwarded control target when different from `pressed`.
pub(crate) fn take_forwarded_label_click(
    inner: &ViewTreeInner,
    pressed: NodeId,
) -> Option<std::rc::Rc<dyn Fn()>> {
    let tid = resolve_label_target_node(inner, pressed)?;
    if tid == pressed
        || inner.node(tid).is_some_and(ElementNode::is_disabled)
        || !is_node_within_active_modal(inner, tid)
    {
        return None;
    }
    inner.listeners(tid)?.on_click.clone()
}

/// Returns the clamped `0.0..=1.0` fill ratio for an HTML5 `<progress>` element, if applicable.
pub(crate) fn progress_fill_ratio(inner: &ViewTreeInner, node_id: NodeId) -> Option<f32> {
    let n = inner.node(node_id).filter(|n| {
        n.alive()
            && !n.is_anchor()
            && n.flags
                .contains(crate::view_tree::dom::node::NodeFlags::IS_PROGRESS)
    })?;
    let max_val = node_attr_value(inner, node_id, "max")
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(1.0);
    let ratio = n
        .text
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .or_else(|| {
            node_attr_value(inner, node_id, "value")
                .and_then(|s| s.trim().parse::<f32>().ok())
                .filter(|v| v.is_finite())
        })
        .map_or(0.0, |v| (v / max_val).clamp(0.0, 1.0));
    Some(ratio)
}

impl ViewTree {
    /// Opens `<dialog>` `dialog_id` in non-modal normal flow (`dialog.show()`).
    pub fn show_dialog(&mut self, dialog_id: NodeId) -> bool {
        let mut inner = self.inner.borrow_mut();
        if !inner.node(dialog_id).is_some_and(|n| n._tag == "dialog") {
            return false;
        }
        set_overlay_open_or_modal_attr(&mut inner, dialog_id, "modal", None);
        set_overlay_open_or_modal_attr(&mut inner, dialog_id, "open", Some(String::new()));
        true
    }

    /// Opens `<dialog>` `dialog_id` in the modal HTML5 Top-Layer (`dialog.showModal()`).
    pub fn show_modal_dialog(&mut self, dialog_id: NodeId) -> bool {
        let blur_cbs = {
            let mut inner = self.inner.borrow_mut();
            if !inner.node(dialog_id).is_some_and(|n| n._tag == "dialog") {
                return false;
            }
            set_overlay_open_or_modal_attr(&mut inner, dialog_id, "modal", Some(String::new()));
            set_overlay_open_or_modal_attr(&mut inner, dialog_id, "open", Some(String::new()));
            inner.dirty.mark_a11y_dirty();
            blur_focus_if_outside_active_modal(&mut inner)
        };
        if let Some(cbs) = blur_cbs {
            cbs.invoke();
        }
        true
    }

    /// Closes an open modal or non-modal `<dialog>` (`dialog.close()`).
    pub fn close_dialog(&mut self, dialog_id: NodeId) -> bool {
        let blur_cbs = {
            let mut inner = self.inner.borrow_mut();
            if !inner.node(dialog_id).is_some_and(|n| n._tag == "dialog") {
                return false;
            }
            let mut blur = blur_focus_if_inside_overlay(&mut inner, dialog_id);
            if let Some(pop_blur) = close_descendant_popovers(&mut inner, dialog_id) {
                blur = Some(match blur {
                    Some(prev) => prev.merge(pop_blur),
                    None => pop_blur,
                });
            }
            set_overlay_open_or_modal_attr(&mut inner, dialog_id, "modal", None);
            set_overlay_open_or_modal_attr(&mut inner, dialog_id, "open", None);
            inner.dirty.mark_a11y_dirty();
            blur
        };
        if let Some(cbs) = blur_cbs {
            cbs.invoke();
        }
        true
    }

    /// Dispatches an `Escape` key press (dismissing `<select>`, `[popover]`, or modal `<dialog>`,
    /// or clearing focus if no Top-Layer overlay is active).
    pub fn dispatch_key_escape(&mut self) -> bool {
        self.clear_focus()
    }
}
