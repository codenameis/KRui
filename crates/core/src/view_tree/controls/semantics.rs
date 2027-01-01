//! Semantic HTML5 visibility & interactive behaviors (`<dialog>`, `::backdrop`, `[popover]`,
//! `popovertarget`, light-dismiss, `Escape`, `<details>`/`<summary>`, and `<label>` forwarding).

use crate::view_tree::ViewTree;
use crate::view_tree::controls::resolve_label_target_node;
use crate::view_tree::focus_transition::FocusTransitionCallbacks;
use crate::view_tree::node::ElementNode;
use crate::view_tree::node::upsert_raw_node_attr;
use crate::view_tree::select_popup::close_select_popup;
pub(crate) use crate::view_tree::style_bridge::semantic_visibility::{
    active_modal_dialog, find_last_visible_modal_dialog, is_descendant_of,
    is_node_semantically_hidden, is_node_within_active_modal, is_popover_open, node_attr_value,
    node_bool_attr, node_has_attr, set_effective_taffy_layout, sync_semantic_visibility,
};
use crate::view_tree::sync::notify_selector_state_change;
use crate::view_tree::{NodeId, ViewTreeInner};

fn set_overlay_open_or_modal_attr(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    key: &str,
    value: Option<String>,
) {
    if !upsert_raw_node_attr(inner, node_id, key, value) {
        return;
    }
    if key == "open" {
        sync_semantic_visibility(inner, node_id);
    }
    crate::view_tree::sync::sync_node_attrs_to_stylo(inner, node_id);
    notify_selector_state_change(inner, node_id);
    if key == "open" {
        inner.mark_dirty();
    } else {
        inner.mark_restyle_pending();
    }
}

/// Finds the enclosing `<summary>` element (if `start_id` is inside one) and toggles `open` on its
/// parent `<details>`. Returns `true` if a `<details>` state changed.
pub(crate) fn try_toggle_details_from_click(inner: &mut ViewTreeInner, start_id: NodeId) -> bool {
    let mut cur = Some(start_id);
    let mut summary_id = None;
    for _ in 0..inner.dom.nodes().len() {
        let Some(nid) = cur else { break };
        let Some(n) = inner.node(nid) else { break };
        if n._tag == "summary" {
            summary_id = Some(nid);
            break;
        }
        if n._tag == "details" {
            break;
        }
        cur = n.parent;
    }
    let Some(sum_id) = summary_id else {
        return false;
    };
    let Some(details_id) = find_enclosing_details(inner, sum_id) else {
        return false;
    };
    let currently_open = node_bool_attr(inner, details_id, "open");
    let next_val = (!currently_open).then(String::new);
    set_overlay_open_or_modal_attr(inner, details_id, "open", next_val);
    true
}

fn find_enclosing_details(inner: &ViewTreeInner, summary_id: NodeId) -> Option<NodeId> {
    let mut cur = inner.node(summary_id)?.parent;
    for _ in 0..inner.dom.nodes().len() {
        let cid = cur?;
        let n = inner.node(cid)?;
        if !n.is_anchor() {
            return (n._tag == "details").then_some(cid);
        }
        cur = n.parent;
    }
    None
}

/// Resolves a `popovertarget` element ancestor starting from `start_id` and returns
/// `(trigger_id, target_popover_id, action)`.
pub(crate) fn resolve_popover_trigger(
    inner: &ViewTreeInner,
    start_id: NodeId,
) -> Option<(NodeId, NodeId, &str)> {
    let mut cur = Some(start_id);
    for _ in 0..inner.dom.nodes().len() {
        let cid = cur?;
        if let Some(target_elem_id) = node_attr_value(inner, cid, "popovertarget") {
            let active_modal = active_modal_dialog(inner);
            let tid = inner
                .dom
                .nodes()
                .iter()
                .find(|n| {
                    n.alive()
                        && !n.is_anchor()
                        && n.element_id.as_deref() == Some(target_elem_id.trim())
                        && active_modal
                            .is_none_or(|dlg| n.id == dlg || is_descendant_of(inner, n.id, dlg))
                })
                .map(|n| n.id)?;
            if !node_has_attr(inner, tid, "popover") {
                return None;
            }
            let action = node_attr_value(inner, cid, "popovertargetaction").unwrap_or("toggle");
            return Some((cid, tid, action));
        }
        cur = inner.node(cid).and_then(|n| n.parent);
    }
    None
}

/// Blurs focus if the currently focused node is semantically hidden (directly or via ancestor).
pub(crate) fn blur_focus_if_semantically_hidden(
    inner: &mut ViewTreeInner,
) -> Option<crate::view_tree::focus_transition::FocusTransitionCallbacks> {
    let fid = inner
        .a11y_engine
        .focused_id()
        .and_then(|id| NodeId::try_from(id).ok())?;
    if !is_node_semantically_hidden(inner, fid) {
        return None;
    }
    let cbs = crate::view_tree::focus_transition::transition_focus(inner, None);
    inner.mark_node_paint_only_dirty(fid);
    Some(cbs)
}

/// Handles clicking a `[popovertarget]` trigger or `<summary>` after activation.
pub(crate) fn handle_semantic_post_click(
    inner: &mut ViewTreeInner,
    activated_id: NodeId,
) -> (
    bool,
    Option<crate::view_tree::focus_transition::FocusTransitionCallbacks>,
) {
    let details_changed = try_toggle_details_from_click(inner, activated_id);
    let mut changed = details_changed;
    let mut blur_cbs = details_changed
        .then(|| blur_focus_if_semantically_hidden(inner))
        .flatten();
    if let Some((_, pop_id, action)) = resolve_popover_trigger(inner, activated_id) {
        let mode = action.trim().to_ascii_lowercase();
        let next_open = match mode.as_str() {
            "show" => true,
            "hide" => false,
            _ => !is_popover_open(inner, pop_id),
        };
        let (c, blur) = set_popover_open_state(inner, pop_id, next_open);
        changed |= c;
        if let Some(b) = blur {
            blur_cbs = Some(match blur_cbs {
                Some(prev) => prev.merge(b),
                None => b,
            });
        }
    }
    (changed, blur_cbs)
}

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
    let cbs = crate::view_tree::focus_transition::transition_focus(inner, None);
    inner.mark_node_paint_only_dirty(fid);
    Some(cbs)
}

/// Opens or closes `[popover]` `pop_id`, updating Taffy visibility, `open_popovers`, and selectors.
pub(crate) fn set_popover_open_state(
    inner: &mut ViewTreeInner,
    pop_id: NodeId,
    open: bool,
) -> (bool, Option<FocusTransitionCallbacks>) {
    if inner.node(pop_id).is_none() {
        return (false, None);
    }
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
        if let Some(e) = inner.dom.sparse_mut().pseudo_pointer.get_mut(&pop_id) {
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

/// Blurs current focus if a modal `<dialog>` is open and focus sits outside its subtree.
pub(crate) fn blur_focus_if_outside_active_modal(
    inner: &mut ViewTreeInner,
) -> Option<crate::view_tree::focus_transition::FocusTransitionCallbacks> {
    let dlg_id = active_modal_dialog(inner)?;
    let fid = inner
        .a11y_engine
        .focused_id()
        .and_then(|id| NodeId::try_from(id).ok())?;
    if fid == dlg_id || is_descendant_of(inner, fid, dlg_id) {
        return None;
    }
    let cbs = crate::view_tree::focus_transition::transition_focus(inner, None);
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

    /// Dispatches an `Escape` key press: dismisses `<select>`, `[popover]`, or modal `<dialog>`;
    /// cancels active IME preedit on focused inputs without blurring them (`E6`); otherwise clears focus.
    pub fn dispatch_key_escape(&mut self) -> bool {
        let overlay_blur = {
            let mut inner = self.inner.borrow_mut();
            crate::view_tree::semantics::handle_escape_top_layer(&mut inner)
        };
        if let Some(blur_opt) = overlay_blur {
            if let Some(cbs) = blur_opt {
                cbs.invoke();
            }
            return true;
        }
        let is_text_input = self
            .with_focused_node(|n| Some(n.role.is_text_editable()))
            .unwrap_or(false);
        if is_text_input {
            if self.has_active_ime_preedit() {
                let _ = self.dispatch_ime_preedit("");
                return true;
            }
            return false;
        }
        self.clear_focus()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ElementRoleFlags;
    use crate::view_tree::ViewTree;
    use crate::view_tree::style_bridge::semantic_visibility::is_node_directly_semantically_hidden;
    use krui_style::LayoutStyle;

    #[test]
    fn deep_70_level_popover_child_does_not_light_dismiss() {
        let mut tree = ViewTree::new();
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        let pop = tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
        tree.set_node_attr(pop, "popover", "auto");
        let mut cur = pop;
        for _ in 0..70 {
            cur = tree.create_element_node(Some(cur), "div", None, None, ElementRoleFlags::NONE);
        }
        let mut inner = tree.inner.borrow_mut();
        assert!(set_popover_open_state(&mut inner, pop, true).0);
        assert!(!dismiss_light_popovers_on_pointer_down(&mut inner, Some(cur)).0);
        assert!(
            is_popover_open(&inner, pop),
            "clicking a 70-level nested descendant must keep popover open"
        );
    }

    #[test]
    fn hidden_ancestor_blurs_input_blocks_typing_and_restores_layout() {
        let mut tree = ViewTree::new();
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        let wrap = tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
        let input = tree.create_compiled_node(
            Some(wrap),
            "input",
            crate::ElementAttrs::default(),
            krui_style::CompiledStyle {
                layout: LayoutStyle {
                    width: krui_style::Dimension::Px(120.0),
                    height: krui_style::Dimension::Px(28.0),
                    ..LayoutStyle::default()
                },
                ..krui_style::CompiledStyle::default()
            },
            ElementRoleFlags::INPUT,
        );
        tree.set_focus_to_node(input);
        drop(tree.build_paint_scene(400, 300));
        assert!(tree.node_layout(input).is_some_and(|r| r.width > 0.0));

        tree.set_node_attr(wrap, "hidden", "");
        assert_eq!(tree.focused_node_id(), None);
        assert!(!tree.dispatch_text_input("secret"));
        assert_eq!(tree.node_text(input).as_deref(), Some(""));
        drop(tree.build_paint_scene(400, 300));
        assert_eq!(tree.node_layout(input).map(|r| r.width), Some(0.0));

        tree.remove_node_attr(wrap, "hidden");
        drop(tree.build_paint_scene(400, 300));
        assert!(tree.node_layout(input).is_some_and(|r| r.width > 0.0));
    }

    #[test]
    fn closed_details_grandchild_is_semantically_hidden_and_rejects_typing() {
        let mut tree = ViewTree::new();
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        let details =
            tree.create_element_node(Some(root), "details", None, None, ElementRoleFlags::NONE);
        let wrap =
            tree.create_element_node(Some(details), "div", None, None, ElementRoleFlags::NONE);
        let input =
            tree.create_element_node(Some(wrap), "input", None, None, ElementRoleFlags::INPUT);
        tree.set_node_attr(details, "open", "");
        tree.set_focus_to_node(input);
        assert!(tree.dispatch_text_input("ok"));

        tree.remove_node_attr(details, "open");
        assert!(is_node_semantically_hidden(&tree.inner.borrow(), input));
        assert_eq!(tree.focused_node_id(), None);
        assert!(!tree.dispatch_text_input("no"));
        assert_eq!(tree.node_text(input).as_deref(), Some("ok"));
    }

    #[test]
    fn closed_details_anchor_child_is_semantically_hidden() {
        let mut tree = ViewTree::new();
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        let details =
            tree.create_element_node(Some(root), "details", None, None, ElementRoleFlags::NONE);
        let anchor = tree.create_anchor_node(Some(details));
        let body_div =
            tree.create_element_node(Some(details), "div", None, None, ElementRoleFlags::NONE);
        tree.place_nodes_before_anchor(Some(details), anchor, &[body_div]);
        assert!(is_node_semantically_hidden(&tree.inner.borrow(), body_div));
        tree.set_node_attr(details, "open", "");
        assert!(!is_node_semantically_hidden(&tree.inner.borrow(), body_div));

        tree.remove_node_attr(details, "open");
        {
            let mut inner = tree.inner.borrow_mut();
            inner.node_mut(body_div).expect("body_div").parent = Some(anchor);
            assert!(is_node_directly_semantically_hidden(&inner, body_div));
            assert!(is_node_semantically_hidden(&inner, body_div));
        }
        tree.set_node_attr(details, "open", "");
        let inner = tree.inner.borrow();
        assert!(!is_node_directly_semantically_hidden(&inner, body_div));
        assert!(!is_node_semantically_hidden(&inner, body_div));
    }
}
