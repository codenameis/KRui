//! Popover light-dismiss, `Escape` top-layer stack, label forwarding, and `<dialog>` API.

use super::{
    is_modal_dialog_open, is_node_semantically_hidden, is_popover_open, node_attr_value,
    resolve_popover_trigger, set_overlay_open_or_modal_attr, sync_semantic_visibility,
};
use crate::view_tree::controls::resolve_label_target_node;
use crate::view_tree::node::ElementNode;
use crate::view_tree::select_popup::close_select_popup;
use crate::view_tree::sync::notify_selector_state_change;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_style::DisplayMode;

/// Opens or closes `[popover]` `pop_id`, updating Taffy visibility, `open_popovers`, and selectors.
pub(crate) fn set_popover_open_state(
    inner: &mut ViewTreeInner,
    pop_id: NodeId,
    open: bool,
) -> bool {
    let was_open = is_popover_open(inner, pop_id);
    if was_open == open {
        return false;
    }
    if open {
        inner.dom.open_popover(pop_id);
        inner.ensure_pseudo_pointer(pop_id).popover_open = true;
    } else {
        inner.dom.close_popover(pop_id);
        if let Some(e) = inner.dom.pseudo_pointer_mut(pop_id) {
            e.popover_open = false;
        }
    }
    sync_semantic_visibility(inner, pop_id);
    notify_selector_state_change(inner, pop_id);
    inner.mark_dirty();
    true
}

/// Light-dismisses open non-manual `[popover]` elements when clicking outside them and their trigger.
pub(crate) fn dismiss_light_popovers_on_pointer_down(
    inner: &mut ViewTreeInner,
    hit: Option<NodeId>,
) -> bool {
    if inner.dom.open_popovers().is_empty() {
        return false;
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
    for pid in to_close {
        changed |= set_popover_open_state(inner, pid, false);
    }
    changed
}

fn is_descendant_of(inner: &ViewTreeInner, mut node: NodeId, ancestor: NodeId) -> bool {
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

/// Handles `Escape` on Top-Layer overlays before falling through to normal focus clearing:
/// 1) `<select>` popup, 2) topmost auto `[popover]`, 3) topmost open `<dialog open>`.
pub(crate) fn handle_escape_top_layer(inner: &mut ViewTreeInner) -> bool {
    if close_select_popup(inner) {
        return true;
    }
    let pop_to_close = inner
        .dom
        .open_popovers()
        .iter()
        .rev()
        .copied()
        .find(|&pid| {
            node_attr_value(inner, pid, "popover")
                .is_none_or(|v| !v.trim().eq_ignore_ascii_case("manual"))
        });
    if let Some(pid) = pop_to_close {
        return set_popover_open_state(inner, pid, false);
    }
    let mut open_dlg = None;
    for &root_id in inner.dom.roots() {
        find_last_visible_modal_dialog(inner, root_id, &mut open_dlg);
    }
    if let Some(dlg_id) = open_dlg {
        set_overlay_open_or_modal_attr(inner, dlg_id, "modal", None);
        set_overlay_open_or_modal_attr(inner, dlg_id, "open", None);
        return true;
    }
    false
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
    if tid == pressed || inner.node(tid).is_some_and(ElementNode::is_disabled) {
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
                .contains(crate::view_tree::dom_components::NodeFlags::IS_PROGRESS)
    })?;
    let max_val = node_attr_value(inner, node_id, "max")
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(1.0);
    let raw_str = if !n.text.trim().is_empty() {
        Some(n.text.trim())
    } else {
        node_attr_value(inner, node_id, "value").map(str::trim)
    };
    let ratio = raw_str
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| v.is_finite())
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
        let mut inner = self.inner.borrow_mut();
        if !inner.node(dialog_id).is_some_and(|n| n._tag == "dialog") {
            return false;
        }
        set_overlay_open_or_modal_attr(&mut inner, dialog_id, "modal", Some(String::new()));
        set_overlay_open_or_modal_attr(&mut inner, dialog_id, "open", Some(String::new()));
        true
    }

    /// Closes an open modal or non-modal `<dialog>` (`dialog.close()`).
    pub fn close_dialog(&mut self, dialog_id: NodeId) -> bool {
        let mut inner = self.inner.borrow_mut();
        if !inner.node(dialog_id).is_some_and(|n| n._tag == "dialog") {
            return false;
        }
        set_overlay_open_or_modal_attr(&mut inner, dialog_id, "modal", None);
        set_overlay_open_or_modal_attr(&mut inner, dialog_id, "open", None);
        true
    }

    /// Dispatches an `Escape` key press (dismissing `<select>`, `[popover]`, or modal `<dialog>`,
    /// or clearing focus if no Top-Layer overlay is active).
    pub fn dispatch_key_escape(&mut self) -> bool {
        self.clear_focus()
    }
}
