use super::A11yId;
use crate::view_tree::form_submit::select_display_label;
use crate::view_tree::hit_test::{effective_node_world_matrix_and_rect, transform_rect_aabb};
use crate::view_tree::node::ElementNode;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::{A11yNodeDescriptor, SemanticRole};
use krui_style::DisplayMode;

/// Returns `true` if `node_id` and every ancestor in its chain is alive, non-anchor, and visible.
pub(crate) fn is_node_a11y_visible(inner: &ViewTreeInner, node_id: NodeId) -> bool {
    let mut cur = Some(node_id);
    while let Some(cid) = cur {
        let Some(n) = inner.node(cid) else {
            return false;
        };
        if n.is_anchor()
            || n.style.layout.display == DisplayMode::None
            || crate::view_tree::controls::semantics::is_node_semantically_hidden(inner, cid)
            || (n.is_pointer_events_none() && n.style.paint.opacity <= 0.0)
            || (cid == node_id && n.is_visibility_hidden())
        {
            return false;
        }
        cur = n.parent;
    }
    true
}

fn is_a11y_subtree_pruned(inner: &ViewTreeInner, node_id: NodeId) -> bool {
    let Some(node) = inner.node(node_id) else {
        return true;
    };
    node.is_anchor()
        || node.style.layout.display == DisplayMode::None
        || crate::view_tree::controls::semantics::is_node_semantically_hidden(inner, node_id)
        || (node.is_pointer_events_none() && node.style.paint.opacity <= 0.0)
        || (crate::view_tree::pointer_vars::is_pseudo_node(inner, node_id) && node.text.is_empty())
}

pub(super) fn collect_a11y_child_ids(
    inner: &ViewTreeInner,
    node_id: NodeId,
    out_ids: &mut Vec<u64>,
) {
    if is_a11y_subtree_pruned(inner, node_id) {
        return;
    }
    let Some(node) = inner.node(node_id) else {
        return;
    };
    if !node.is_visibility_hidden() {
        out_ids.push(A11yId::from(node_id).0);
        return;
    }
    for &child_id in &node.children {
        collect_a11y_child_ids(inner, child_id, out_ids);
    }
}

pub(super) fn collect_visible_a11y_descriptors(
    inner: &ViewTreeInner,
    node_id: NodeId,
    out: &mut Vec<A11yNodeDescriptor>,
) {
    if is_a11y_subtree_pruned(inner, node_id) {
        return;
    }
    let Some(node) = inner.node(node_id) else {
        return;
    };
    if !node.is_visibility_hidden() {
        out.push(build_node_a11y_descriptor(inner, node));
    }
    for &child_id in &node.children {
        collect_visible_a11y_descriptors(inner, child_id, out);
    }
}

fn build_node_a11y_descriptor(inner: &ViewTreeInner, node: &ElementNode) -> A11yNodeDescriptor {
    let url = inner
        .media(node.id)
        .and_then(|m| m.link_href.clone())
        .filter(|u| !u.is_empty());
    let label = inner
        .dom
        .sparse()
        .aria_labels
        .get(&node.id)
        .cloned()
        .or_else(|| {
            if node.role == SemanticRole::ComboBox {
                let lbl = select_display_label(inner, node.id);
                (!lbl.is_empty()).then_some(lbl)
            } else if !node.text.is_empty() && !node.role.is_text_editable() {
                Some(node.text.clone())
            } else if matches!(node.role, SemanticRole::Link | SemanticRole::Button) {
                crate::view_tree::layout_modes::collect_visible_subtree_text(inner, node.id)
                    .or_else(|| url.clone())
            } else {
                None
            }
        });
    let value = (node.role.is_text_editable() || !node.text.is_empty()).then(|| node.text.clone());
    let is_checked = matches!(
        node.role,
        SemanticRole::Checkbox | SemanticRole::RadioButton
    )
    .then_some(node.is_checked());
    let (world_affine, eff_rect) = effective_node_world_matrix_and_rect(inner, node.id);
    let bounds = transform_rect_aabb(world_affine, eff_rect);
    let mut children = Vec::new();
    for &c in &node.children {
        collect_a11y_child_ids(inner, c, &mut children);
    }
    A11yNodeDescriptor {
        id: A11yId::from(node.id).0,
        role: node.role,
        label,
        value,
        url,
        is_checked,
        is_secret: node.is_secret(),
        is_disabled: node.is_disabled(),
        bounds,
        children,
    }
}
