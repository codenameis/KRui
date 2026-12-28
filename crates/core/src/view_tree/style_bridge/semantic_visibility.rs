//! Layer-1 HTML5 semantic visibility, modal/popover ancestry checks, and effective Taffy layout sync.

use super::content_box::sync_node_text_context;
use crate::view_tree::dom::dom_store::PseudoKind;
use crate::view_tree::node::attr_bool_enabled;
use crate::view_tree::{InputKind, NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_style::{DisplayMode, LayoutStyle};

/// Returns `true` if `node_id` currently carries the HTML attribute `name` (case-insensitive).
pub(crate) fn node_has_attr(inner: &ViewTreeInner, node_id: NodeId, name: &str) -> bool {
    node_attr_value(inner, node_id, name).is_some()
}

/// Returns the trimmed string value of attribute `name` on `node_id`, if present.
pub(crate) fn node_attr_value<'a>(
    inner: &'a ViewTreeInner,
    node_id: NodeId,
    name: &str,
) -> Option<&'a str> {
    let entry = inner.dom.sparse().pseudo_pointer.get(&node_id)?;
    entry
        .attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// Returns `true` if `node_id` currently carries a truthy HTML boolean attribute `name`
/// (case-insensitive; `"false"` and `"0"` disable it, matching `node::attr_bool_enabled`).
pub(crate) fn node_bool_attr(inner: &ViewTreeInner, node_id: NodeId, name: &str) -> bool {
    attr_bool_enabled(node_attr_value(inner, node_id, name))
}

/// Returns `true` if `node_id` is an open modal `<dialog>` (`open` + `modal` / `show_modal_dialog`).
#[inline]
pub(crate) fn is_modal_dialog_open(inner: &ViewTreeInner, node_id: NodeId) -> bool {
    inner.node(node_id).is_some_and(|n| {
        n.alive()
            && !n.is_anchor()
            && n._tag == "dialog"
            && node_bool_attr(inner, node_id, "open")
            && node_bool_attr(inner, node_id, "modal")
    })
}

/// Returns `true` if `[popover]` node `node_id` is currently promoted in the open popover stack.
#[inline]
pub(crate) fn is_popover_open(inner: &ViewTreeInner, node_id: NodeId) -> bool {
    inner
        .dom
        .sparse()
        .pseudo_pointer
        .get(&node_id)
        .is_some_and(|e| e.popover_open)
}

fn enclosing_non_anchor_parent(inner: &ViewTreeInner, node_id: NodeId) -> Option<NodeId> {
    let mut cur = inner.node(node_id)?.parent;
    for _ in 0..inner.dom.nodes().len() {
        let pid = cur?;
        let p = inner.node(pid)?;
        if !p.is_anchor() {
            return Some(pid);
        }
        cur = p.parent;
    }
    None
}

/// Returns `true` when `node_id` is suppressed by HTML5 semantic state (`hidden`, closed `<dialog>`,
/// closed `[popover]`, `::backdrop` helper node, or body of closed `<details>`).
pub(crate) fn is_node_directly_semantically_hidden(inner: &ViewTreeInner, node_id: NodeId) -> bool {
    let Some(n) = inner.node(node_id) else {
        return true;
    };
    if !n.alive() || n.is_anchor() {
        return false;
    }
    if inner.dom.open_popovers().is_empty()
        && inner.dom.sparse().pseudo_pointer.is_empty()
        && n._tag != "dialog"
        && enclosing_non_anchor_parent(inner, node_id)
            .and_then(|p| inner.node(p))
            .is_none_or(|p| p._tag != "details")
    {
        return false;
    }
    let pe = inner.dom.sparse().pseudo_pointer.get(&node_id);
    let mut is_pseudo = false;
    if let Some(entry) = pe {
        if entry.pseudo_kind == Some(PseudoKind::Backdrop) {
            return true;
        }
        is_pseudo = entry.pseudo_kind.is_some();
        let mut has_popover = false;
        for (k, v) in &entry.attrs {
            if k.eq_ignore_ascii_case("hidden") && attr_bool_enabled(Some(v.as_str())) {
                return true;
            }
            if k.eq_ignore_ascii_case("popover") {
                has_popover = true;
            }
        }
        if has_popover && !entry.popover_open {
            return true;
        }
    }
    if n._tag == "dialog" && !node_bool_attr(inner, node_id, "open") {
        return true;
    }
    if !is_pseudo && n._tag != "summary" {
        if let Some(pid) = enclosing_non_anchor_parent(inner, node_id) {
            if inner.node(pid).is_some_and(|p| p._tag == "details")
                && !node_bool_attr(inner, pid, "open")
            {
                return true;
            }
        }
    }
    false
}

/// Returns `true` when `node_id` or any ancestor is suppressed by HTML5 semantic state (`hidden`,
/// closed `<dialog>`, closed `[popover]`, `::backdrop` helper node, or body of closed `<details>`).
pub(crate) fn is_node_semantically_hidden(inner: &ViewTreeInner, node_id: NodeId) -> bool {
    let Some(n) = inner.node(node_id) else {
        return true;
    };
    if !n.alive() || n.is_anchor() {
        return false;
    }
    let mut cur = Some(node_id);
    for _ in 0..inner.dom.nodes().len() {
        let Some(nid) = cur else {
            break;
        };
        if is_node_directly_semantically_hidden(inner, nid) {
            return true;
        }
        cur = inner.node(nid).and_then(|node| node.parent);
    }
    false
}

/// Returns `true` if `node_id` and every ancestor in its chain is alive, non-anchor, and visible.
pub(crate) fn is_node_a11y_visible(inner: &ViewTreeInner, node_id: NodeId) -> bool {
    let mut cur = Some(node_id);
    while let Some(cid) = cur {
        let Some(n) = inner.node(cid) else {
            return false;
        };
        if n.is_anchor()
            || n.style.layout.display == DisplayMode::None
            || is_node_semantically_hidden(inner, cid)
            || (n.is_pointer_events_none() && n.style.paint.opacity <= 0.0)
            || (cid == node_id && n.is_visibility_hidden())
        {
            return false;
        }
        cur = n.parent;
    }
    true
}

fn parent_is_flex_or_grid_container(inner: &ViewTreeInner, node_id: NodeId) -> bool {
    let mut cur = inner.node(node_id).and_then(|n| n.parent);
    while let Some(pid) = cur {
        let Some(p) = inner.node(pid) else {
            return false;
        };
        if p.is_anchor() || p.style.layout.display == DisplayMode::Contents {
            cur = p.parent;
            continue;
        }
        return p.style.layout.is_flex_or_grid_container();
    }
    false
}

/// Applies `raw_layout` to `taffy_node`, forcing `DisplayMode::None` while semantically hidden
/// and blockifying inline-level items when out-of-flow or inside a Flex/Grid container.
pub(crate) fn set_effective_taffy_layout(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    taffy_node: krui_css_engine::layout::LayoutNodeId,
    mut raw_layout: LayoutStyle,
) {
    if is_node_directly_semantically_hidden(inner, node_id) {
        raw_layout.display = DisplayMode::None;
        inner
            .layout_engine
            .set_layout_override(taffy_node, raw_layout);
        return;
    }
    let uses_stylo = inner.node(node_id).is_some_and(|n| n.stylo_node.is_some());
    let has_explicit_override = inner.dom.sparse().layout_slot_nodes.contains(&node_id)
        || inner.style.has_keyframe_node(node_id)
        || inner
            .dom
            .sparse()
            .active_layout_transitions
            .contains_key(&node_id);
    if uses_stylo && !has_explicit_override {
        inner.layout_engine.clear_layout_override(taffy_node);
        return;
    }
    if raw_layout.position.is_out_of_flow() || parent_is_flex_or_grid_container(inner, node_id) {
        raw_layout.blockify_in_place();
    }
    inner
        .layout_engine
        .set_layout_override(taffy_node, raw_layout);
}

/// Synchronizes Taffy visibility (`DisplayMode::None` vs authored `display`) for `node_id`, plus
/// non-`<summary>` children when `node_id` is `<details>`.
pub(crate) fn sync_semantic_visibility(inner: &mut ViewTreeInner, node_id: NodeId) {
    let Some((taffy_opt, raw_layout, tag, children)) = inner
        .node(node_id)
        .filter(|n| n.alive() && !n.is_anchor())
        .map(|n| (n.taffy_node, n.style.layout, n._tag, n.children.clone()))
    else {
        return;
    };
    if let Some(tn) = taffy_opt {
        set_effective_taffy_layout(inner, node_id, tn, raw_layout);
        sync_node_text_context(inner, node_id);
    }
    if tag == "details" {
        for cid in children {
            sync_details_child_recursive(inner, cid);
        }
    }
    inner.mark_dirty();
}

fn sync_details_child_recursive(inner: &mut ViewTreeInner, cid: NodeId) {
    let Some((is_anchor, tn_opt, raw_layout)) = inner
        .node(cid)
        .filter(|n| n.alive())
        .map(|n| (n.is_anchor(), n.taffy_node, n.style.layout))
    else {
        return;
    };
    if is_anchor {
        let mounted = inner
            .anchor(cid)
            .map(|a| a.mounted_nodes.clone())
            .unwrap_or_default();
        for mid in mounted {
            sync_details_child_recursive(inner, mid);
        }
        return;
    }
    if let Some(tn) = tn_opt {
        set_effective_taffy_layout(inner, cid, tn, raw_layout);
        sync_node_text_context(inner, cid);
    }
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

pub(crate) fn find_enclosing_form(inner: &ViewTreeInner, mut cur_id: NodeId) -> Option<NodeId> {
    loop {
        let node = inner.node(cur_id)?;
        if node.role == SemanticRole::Form {
            return Some(cur_id);
        }
        cur_id = node.parent?;
    }
}

struct RadioPeerFilter<'a> {
    group_name: Option<&'a str>,
    fallback_parent: Option<NodeId>,
    form_id: Option<NodeId>,
    visible_only: bool,
}

pub(crate) fn collect_radio_group_peers(
    inner: &ViewTreeInner,
    radio_id: NodeId,
    visible_only: bool,
) -> Vec<NodeId> {
    let Some(target) = inner.node(radio_id) else {
        return Vec::new();
    };
    let group_name = inner
        .control(radio_id)
        .and_then(|c| c.control_name.clone())
        .filter(|s| !s.is_empty());
    let filter = RadioPeerFilter {
        group_name: group_name.as_deref(),
        fallback_parent: target.parent,
        form_id: find_enclosing_form(inner, radio_id),
        visible_only,
    };
    let mut order = Vec::new();
    for &root_id in inner.dom.roots() {
        collect_radio_peers_recursive(inner, root_id, &filter, &mut order);
    }
    order
}

fn collect_radio_peers_recursive(
    inner: &ViewTreeInner,
    node_id: NodeId,
    filter: &RadioPeerFilter<'_>,
    out: &mut Vec<NodeId>,
) {
    let Some(n) = inner.node(node_id) else {
        return;
    };
    if n.is_anchor()
        || (filter.visible_only
            && (n.style.layout.display == DisplayMode::None
                || is_node_semantically_hidden(inner, node_id)))
    {
        return;
    }
    if n.role == SemanticRole::RadioButton {
        let peer_name = inner
            .control(node_id)
            .and_then(|c| c.control_name.as_deref());
        let same_form = find_enclosing_form(inner, node_id) == filter.form_id;
        let same_group = same_form
            && match filter.group_name {
                Some(g) => peer_name == Some(g),
                None => peer_name.unwrap_or("").is_empty() && n.parent == filter.fallback_parent,
            };
        if same_group {
            out.push(node_id);
        }
    }
    for &cid in &n.children {
        collect_radio_peers_recursive(inner, cid, filter, out);
    }
}

fn is_valid_email_address(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
        return false;
    }
    let mut parts = trimmed.split('@');
    let local = parts.next().unwrap_or("");
    let domain = parts.next().unwrap_or("");
    !local.is_empty() && !domain.is_empty() && parts.next().is_none()
}

pub(crate) fn validate_control_node(inner: &ViewTreeInner, nid: NodeId) -> bool {
    let Some(node) = inner.node(nid) else {
        return true;
    };
    if node.is_disabled() || node.is_anchor() {
        return true;
    }
    let is_required = inner.control(nid).is_some_and(|c| c.is_required);
    if is_required {
        match node.role {
            SemanticRole::Checkbox => {
                if !node.is_checked() {
                    return false;
                }
            }
            SemanticRole::RadioButton => {
                let any_checked = collect_radio_group_peers(inner, nid, false)
                    .into_iter()
                    .any(|pid| inner.node(pid).is_some_and(|p| p.is_checked()));
                if !any_checked {
                    return false;
                }
            }
            _ => {
                if node.text.trim().is_empty() {
                    return false;
                }
            }
        }
    }
    let trimmed = node.text.trim();
    if !trimmed.is_empty() && node.role.is_single_line_input() {
        let input_kind = inner
            .control(nid)
            .map(|c| c.input_kind)
            .unwrap_or(InputKind::Text);
        match input_kind {
            InputKind::Email if !is_valid_email_address(trimmed) => return false,
            InputKind::Number if !trimmed.parse::<f64>().is_ok_and(|n| n.is_finite()) => {
                return false;
            }
            _ => {}
        }
    }
    true
}

pub(crate) fn refresh_control_validity_if_needed(inner: &mut ViewTreeInner, nid: NodeId) {
    if inner.node(nid).is_some_and(|n| n.is_invalid()) && validate_control_node(inner, nid) {
        if let Some(node) = inner.node_mut(nid) {
            node.set_invalid(false);
            inner.mark_dirty();
        }
        crate::view_tree::sync::notify_selector_state_change(inner, nid);
    }
}
