//! Pseudo-element helper allocation/removal, box meta copy, and DOM pseudo-state resolution.

use crate::view_tree::content_box::sync_node_text_context;
use crate::view_tree::layout_modes::sync_container_taffy_children;
use crate::view_tree::node::ElementNode;
use crate::view_tree::pointer_vars::PseudoKind;
use crate::view_tree::{unmount_node_subtree, NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_css_engine::layout::LayoutNodeId as TaffyNodeId;
use krui_css_engine::{BoxMeta, DomElementState};
use krui_style::{CompiledStyle, PaintStyle};
use std::rc::Rc;

pub(super) fn alloc_pseudo_node(
    inner: &mut ViewTreeInner,
    host_id: NodeId,
    tag: &'static str,
    style: Rc<CompiledStyle>,
    kind: PseudoKind,
) -> (NodeId, TaffyNodeId, bool) {
    let is_backdrop = kind == PseudoKind::Backdrop;
    let taffy_node = inner.layout_engine.create_node(&style.layout);
    let pid = inner.dom.alloc_node(|pid| {
        ElementNode::new_element(crate::view_tree::node::ElementNodeInit {
            id: pid,
            parent: if is_backdrop { None } else { Some(host_id) },
            tag,
            element_id: None,
            role: SemanticRole::GenericContainer,
            is_secret: false,
            taffy_node,
            style,
        })
    });
    let entry = inner.ensure_pseudo_pointer(pid);
    entry.pseudo_kind = Some(kind);
    entry.pseudo_host = Some(host_id);
    if !is_backdrop {
        if let Some(host) = inner.node_mut(host_id) {
            if kind == PseudoKind::Before {
                host.children.insert(0, pid);
            } else {
                host.children.push(pid);
            }
        }
    }
    inner.dirty.push_unseeded_transition_node(pid);
    (pid, taffy_node, true)
}

pub(super) fn remove_pseudo_helper(
    inner: &mut ViewTreeInner,
    host_id: NodeId,
    pid: NodeId,
    sync_taffy: bool,
) {
    unmount_node_subtree(inner, pid);
    if sync_taffy {
        sync_container_taffy_children(inner, Some(host_id));
        sync_node_text_context(inner, host_id);
    }
    inner.mark_node_structure_dirty(host_id);
}

pub(super) fn clear_backdrop_link(inner: &mut ViewTreeInner, host_id: NodeId) {
    if let Some(entry) = inner.dom.sparse_mut().pseudo_pointer.get_mut(&host_id) {
        entry.backdrop_pseudo = None;
    }
}

pub(crate) fn apply_box_meta_fields(
    layout: &mut krui_style::LayoutStyle,
    paint: &mut PaintStyle,
    meta: Option<BoxMeta>,
) {
    let Some(m) = meta else {
        return;
    };
    paint.object_fit = m.object_fit;
    paint.user_select = m.user_select;
    layout.scrollbar_width = m.scrollbar_width;
    layout.z_index = m.z_index.unwrap_or(0);
    layout.has_z_index = m.z_index.is_some();
}

pub(crate) fn compute_dom_element_state(inner: &ViewTreeInner, node_id: NodeId) -> DomElementState {
    let mut state = DomElementState::EMPTY;
    if ancestor_chain_contains(inner, inner.interaction.hovered_node(), node_id) {
        state = state.union(DomElementState::HOVER);
    }
    let active_target = inner
        .interaction
        .pressed_node()
        .filter(|&p| inner.is_node_active_visual(p));
    if inner.is_node_active_visual(node_id)
        || ancestor_chain_contains(inner, active_target, node_id)
    {
        state = state.union(DomElementState::ACTIVE);
    }
    let focused_id = inner
        .a11y_engine
        .focused_id()
        .and_then(|aid| NodeId::try_from(aid).ok());
    if focused_id == Some(node_id) {
        state = state.union(DomElementState::FOCUS);
        if inner.is_node_focus_visible(node_id) {
            state = state.union(DomElementState::FOCUS_VISIBLE);
        }
    }
    if ancestor_chain_contains(inner, focused_id, node_id) {
        state = state.union(DomElementState::FOCUS_WITHIN);
    }
    add_node_control_states(inner, node_id, state)
}

fn add_node_control_states(
    inner: &ViewTreeInner,
    node_id: NodeId,
    mut state: DomElementState,
) -> DomElementState {
    if let Some(n) = inner.node(node_id) {
        state = state.union(if n.is_disabled() {
            DomElementState::DISABLED
        } else {
            DomElementState::ENABLED
        });
        if n.is_checked() {
            state = state.union(DomElementState::CHECKED);
        }
        state = state.union(if n.is_invalid() {
            DomElementState::INVALID
        } else {
            DomElementState::VALID
        });
        if n.role.is_text_editable() && n.text.is_empty() {
            state = state.union(DomElementState::PLACEHOLDER_SHOWN);
        }
    }
    if let Some(ctrl) = inner.control(node_id) {
        if ctrl.is_required {
            state = state.union(DomElementState::REQUIRED);
        }
    }
    let pp = inner.dom.sparse().pseudo_pointer.get(&node_id);
    let has_attr = |k: &str| pp.is_some_and(|p| p.attrs.iter().any(|(ak, _)| ak == k));
    if has_attr("indeterminate") {
        state = state.union(DomElementState::INDETERMINATE);
    }
    state = state.union(if has_attr("readonly") {
        DomElementState::READ_ONLY
    } else {
        DomElementState::READ_WRITE
    });
    if pp.is_some_and(|p| p.popover_open) || has_attr("open") {
        state = state.union(DomElementState::OPEN);
    }
    if has_attr("modal") {
        state = state.union(DomElementState::MODAL);
    }
    state
}

fn ancestor_chain_contains(
    inner: &ViewTreeInner,
    mut cursor: Option<NodeId>,
    target: NodeId,
) -> bool {
    while let Some(id) = cursor {
        if id == target {
            return true;
        }
        cursor = inner.node(id).and_then(|n| n.parent);
    }
    false
}
