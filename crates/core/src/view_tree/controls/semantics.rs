//! Semantic HTML5 visibility & interactive behaviors (`<dialog>`, `::backdrop`, `[popover]`,
//! `popovertarget`, light-dismiss, `Escape`, `<details>`/`<summary>`, and `<label>` forwarding).

mod popover;
pub(crate) use self::popover::{
    blur_focus_if_outside_active_modal, close_descendant_popovers, collect_press_notification_pair,
    dismiss_light_popovers_on_pointer_down, handle_escape_top_layer, progress_fill_ratio,
    set_popover_open_state, take_forwarded_label_click,
};
use crate::view_tree::node::upsert_raw_node_attr;
pub(crate) use crate::view_tree::style_bridge::semantic_visibility::{
    active_modal_dialog, find_last_visible_modal_dialog, is_descendant_of,
    is_node_semantically_hidden, is_node_within_active_modal, is_popover_open, node_attr_value,
    node_bool_attr, node_has_attr, set_effective_taffy_layout, sync_semantic_visibility,
};
use crate::view_tree::sync::notify_selector_state_change;
use crate::view_tree::{NodeId, ViewTreeInner};

pub(super) fn set_overlay_open_or_modal_attr(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_tree::style_bridge::semantic_visibility::is_node_directly_semantically_hidden;
    use crate::view_tree::ViewTree;
    use crate::ElementRoleFlags;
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
