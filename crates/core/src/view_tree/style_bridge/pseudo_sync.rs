//! Synchronizes CSS-generated `::before`, `::after`, and `::backdrop` helper DOM nodes from Stylo.

use super::semantic_visibility::sync_semantic_visibility;
use crate::view_tree::content_box::sync_node_text_context;
use crate::view_tree::keyframes_driver::sync_node_css_animations;
use crate::view_tree::layout_modes::sync_container_taffy_children;
use crate::view_tree::node::ElementNode;
use crate::view_tree::pointer_vars::{
    PseudoKind, backdrop_pseudo_of, is_pseudo_before_node, is_pseudo_node,
};
use crate::view_tree::transitions::commit_node_transitions_from_style;
use crate::view_tree::unmount_node_subtree;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_css_engine::DomElementState;
use krui_css_engine::layout::LayoutNodeId as TaffyNodeId;
use krui_css_engine::{BoxMeta, CssNodeId, PseudoElementKind};
use krui_style::{CompiledStyle, DisplayMode, PaintStyle, TextStyle, sanitize_untrusted_text};
use std::rc::Rc;

pub(crate) fn sync_pseudo_elements_for_node(
    inner: &mut ViewTreeInner,
    host_id: NodeId,
    host_stylo: CssNodeId,
) -> bool {
    let Some(host) = inner.node(host_id) else {
        return false;
    };
    if !host.alive() || host.is_anchor() || is_pseudo_node(inner, host_id) {
        return false;
    }
    let has_pseudo = inner.style.stylo().node_has_any_pseudo(host_stylo);
    let existing_backdrop = backdrop_pseudo_of(inner, host_id);
    let has_existing_flow = host.children.iter().any(|&cid| is_pseudo_node(inner, cid));
    if !has_pseudo && existing_backdrop.is_none() && !has_existing_flow {
        return false;
    }
    let existing_before = host
        .children
        .iter()
        .copied()
        .find(|&cid| is_pseudo_before_node(inner, cid));
    let existing_after = host
        .children
        .iter()
        .copied()
        .find(|&cid| is_pseudo_node(inner, cid) && !is_pseudo_before_node(inner, cid));

    let b = sync_flow_pseudo(
        inner,
        host_id,
        host_stylo,
        PseudoElementKind::Before,
        existing_before,
        true,
    );
    let a = sync_flow_pseudo(
        inner,
        host_id,
        host_stylo,
        PseudoElementKind::After,
        existing_after,
        false,
    );
    let bd = sync_backdrop_pseudo(inner, host_id, host_stylo, existing_backdrop);
    b || a || bd
}

fn sync_flow_pseudo(
    inner: &mut ViewTreeInner,
    host_id: NodeId,
    host_stylo: CssNodeId,
    kind: PseudoElementKind,
    existing: Option<NodeId>,
    is_before: bool,
) -> bool {
    let content = inner.style.stylo().pseudo_content(host_stylo, kind);
    let layout_opt = inner.style.stylo().pseudo_layout_style(host_stylo, kind);
    let active = content.is_some()
        && layout_opt
            .as_ref()
            .is_some_and(|l| l.display != DisplayMode::None);
    if !active {
        if let Some(pid) = existing {
            remove_pseudo_helper(inner, host_id, pid, true);
            return true;
        }
        return false;
    }
    let mut layout = layout_opt.unwrap_or_default();
    let mut paint = inner
        .style
        .stylo()
        .pseudo_paint_style(host_stylo, kind)
        .unwrap_or_default();
    let text = inner
        .style
        .stylo()
        .pseudo_text_style(host_stylo, kind)
        .map_or_else(TextStyle::default, |(t, _)| t);
    let meta = inner.style.stylo().pseudo_box_meta(host_stylo, kind);
    apply_box_meta_fields(&mut layout, &mut paint, meta);

    let style_rc = Rc::new(CompiledStyle {
        layout,
        text,
        paint,
    });
    let (pid, taffy_node, created) = match existing {
        Some(id) => {
            let tn = inner
                .node(id)
                .and_then(|n| n.taffy_node)
                .unwrap_or_else(|| inner.layout_engine.create_node(&style_rc.layout));
            (id, tn, false)
        }
        None => alloc_pseudo_node(
            inner,
            host_id,
            if is_before { "::before" } else { "::after" },
            Rc::clone(&style_rc),
            if is_before {
                PseudoKind::Before
            } else {
                PseudoKind::After
            },
        ),
    };

    let sanitized = sanitize_untrusted_text(&content.unwrap_or_default());
    apply_flow_pseudo_state(
        inner,
        FlowPseudoTarget {
            host_id,
            pid,
            taffy_node,
        },
        style_rc,
        meta,
        &sanitized,
        created,
    )
}

struct FlowPseudoTarget {
    host_id: NodeId,
    pid: NodeId,
    taffy_node: TaffyNodeId,
}

fn apply_flow_pseudo_state(
    inner: &mut ViewTreeInner,
    target: FlowPseudoTarget,
    style: Rc<CompiledStyle>,
    meta: Option<BoxMeta>,
    sanitized: &str,
    created: bool,
) -> bool {
    let FlowPseudoTarget {
        host_id,
        pid,
        taffy_node,
    } = target;
    if !created {
        let unchanged = inner.node(pid).is_some_and(|n| {
            *n.style == *style
                && n.text == sanitized
                && meta.is_none_or(|m| {
                    n.is_visibility_hidden() == m.visibility_hidden
                        && n.is_pointer_events_none() == m.pointer_events_none
                })
        });
        if unchanged {
            return false;
        }
    }
    let prev_styles = inner
        .node(pid)
        .filter(|_| !created)
        .map(|n| (n.style.layout, n.style.text));
    let prev_node_style = inner
        .node(pid)
        .filter(|_| !created)
        .map(|n| Rc::clone(&n.style));
    let had_prev_target = inner.node(pid).is_some_and(|n| n.is_style_initialized());
    let mut text_changed = false;
    let CompiledStyle {
        layout,
        text,
        paint,
    } = *style;
    if let Some(node) = inner.node_mut(pid) {
        if let Some(m) = meta {
            node.set_visibility_hidden(m.visibility_hidden);
            node.set_pointer_events_none(m.pointer_events_none);
        }
        node.style = style;
        node.set_style_initialized(true);
        if node.text != sanitized {
            node.text = sanitized.to_string();
            text_changed = true;
        }
    }
    if text_changed {
        inner.dom.clear_cached_text_layout(pid, Some(0), true);
    }
    let layout_changed = created || prev_styles.is_none_or(|(pl, _)| pl != layout);
    let text_style_changed = created || prev_styles.is_none_or(|(_, pt)| pt != text);
    let host_flow_changed = created
        || prev_styles
            .is_some_and(|(pl, _)| (pl.position, pl.display) != (layout.position, layout.display));
    if layout_changed {
        inner.layout_engine.set_layout_style(taffy_node, &layout);
    }
    if text_changed || text_style_changed || layout_changed {
        sync_node_text_context(inner, pid);
    }
    sync_semantic_visibility(inner, pid);
    if host_flow_changed {
        sync_node_text_context(inner, host_id);
    }
    if created {
        sync_container_taffy_children(inner, Some(host_id));
        inner.dom.sync_last_target_style(pid);
    } else if had_prev_target {
        commit_node_transitions_from_style(inner, pid, prev_node_style.as_deref());
    }
    sync_node_css_animations(inner, pid, paint.animations);
    inner.sync_node_stacking_counters(pid);
    inner.mark_node_structure_dirty(host_id);
    true
}

fn sync_backdrop_pseudo(
    inner: &mut ViewTreeInner,
    host_id: NodeId,
    host_stylo: CssNodeId,
    existing: Option<NodeId>,
) -> bool {
    let is_top_layer_candidate = super::stacking_env::is_top_layer_node(inner, host_id);
    if !is_top_layer_candidate {
        if let Some(bd_id) = existing {
            clear_backdrop_link(inner, host_id);
            remove_pseudo_helper(inner, host_id, bd_id, false);
            return true;
        }
        return false;
    }
    let paint_opt = inner
        .style
        .stylo()
        .pseudo_paint_style(host_stylo, PseudoElementKind::Backdrop);
    let meta = inner
        .style
        .stylo()
        .pseudo_box_meta(host_stylo, PseudoElementKind::Backdrop);
    let visible = paint_opt.is_some_and(|p| {
        meta.is_none_or(|m| m.display != DisplayMode::None) && p.has_visible_backdrop()
    });
    if !visible {
        if let Some(bd_id) = existing {
            clear_backdrop_link(inner, host_id);
            remove_pseudo_helper(inner, host_id, bd_id, false);
            return true;
        }
        return false;
    }
    let paint = paint_opt.unwrap_or_default();
    let style = Rc::new(CompiledStyle {
        layout: Default::default(),
        text: Default::default(),
        paint,
    });
    let (bd_id, _, created) = match existing {
        Some(id) => (id, inner.node(id).and_then(|n| n.taffy_node), false),
        None => {
            let (id, tn, c) = alloc_pseudo_node(
                inner,
                host_id,
                "::backdrop",
                Rc::clone(&style),
                PseudoKind::Backdrop,
            );
            inner.ensure_pseudo_pointer(host_id).backdrop_pseudo = Some(id);
            (id, Some(tn), c)
        }
    };
    let prev_style = inner
        .node(bd_id)
        .filter(|_| !created)
        .map(|n| Rc::clone(&n.style));
    if !created && prev_style.as_deref() == Some(style.as_ref()) {
        return false;
    }
    if let Some(node) = inner.node_mut(bd_id) {
        node.style = style;
        node.set_style_initialized(true);
    }
    sync_semantic_visibility(inner, bd_id);
    if created {
        inner.dom.sync_last_target_style(bd_id);
    } else {
        commit_node_transitions_from_style(inner, bd_id, prev_style.as_deref());
    }
    inner.sync_node_stacking_counters(bd_id);
    inner.mark_node_structure_dirty(bd_id);
    true
}

fn alloc_pseudo_node(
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
    if !is_backdrop && let Some(host) = inner.node_mut(host_id) {
        if kind == PseudoKind::Before {
            host.children.insert(0, pid);
        } else {
            host.children.push(pid);
        }
    }
    inner.dirty.push_unseeded_transition_node(pid);
    (pid, taffy_node, true)
}

fn remove_pseudo_helper(inner: &mut ViewTreeInner, host_id: NodeId, pid: NodeId, sync_taffy: bool) {
    unmount_node_subtree(inner, pid);
    if sync_taffy {
        sync_container_taffy_children(inner, Some(host_id));
        sync_node_text_context(inner, host_id);
    }
    inner.mark_node_structure_dirty(host_id);
}

fn clear_backdrop_link(inner: &mut ViewTreeInner, host_id: NodeId) {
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
    if let Some(ctrl) = inner.control(node_id)
        && ctrl.is_required
    {
        state = state.union(DomElementState::REQUIRED);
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
