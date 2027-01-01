//! `DisplayMode::Contents`, `PositionMode::Fixed`, rich inline `StyledTextSpan` paragraph
//! bindings, and subtree mount batching helpers for `ViewTree`.

use crate::view_tree::content_box::sync_node_text_context;
use crate::view_tree::node::is_node_text_selectable;
use crate::view_tree::{HoveredCursorKind, NodeId, ViewTree, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_signals::Effect;
use krui_style::{DisplayMode, PositionMode, StyledTextSpan, sanitize_untrusted_text};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

impl ViewTree {
    /// Begins a subtree mount batch, deferring Stylo restyle passes until
    /// the matching outermost [`ViewTree::end_mount_batch`] call completes.
    pub fn begin_mount_batch(&mut self) {
        self.inner.borrow_mut().dom.begin_mount_batch();
    }

    /// Ends the active mount batch and flushes any pending Stylo cascade updates.
    pub fn end_mount_batch(&mut self) {
        let mut inner = self.inner.borrow_mut();
        if inner.dom.end_mount_batch() {
            let (vw, vh) = inner.style.last_viewport();
            crate::view_tree::sync::sync_viewport_and_flush_restyle(&mut inner, vw, vh);
        }
    }

    /// Attaches static styled rich paragraph spans to `node_id` for unified single-paragraph wrapping.
    pub fn set_rich_spans(&mut self, node_id: NodeId, spans: Vec<StyledTextSpan>) {
        let mut inner = self.inner.borrow_mut();
        apply_rich_spans_inner(&mut inner, node_id, spans);
    }

    /// Reactively updates multi-span rich paragraph runs on `node_id` from `eval`.
    pub fn bind_dynamic_rich_spans(
        &mut self,
        node_id: NodeId,
        eval: impl Fn() -> Vec<StyledTextSpan> + 'static,
    ) {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let next_spans = eval();
            if let Some(rc) = tree_weak.upgrade() {
                let mut inner = rc.borrow_mut();
                apply_rich_spans_inner(&mut inner, node_id, next_spans);
            }
        });
        self.attach_effect(node_id, effect);
    }
}

fn apply_rich_spans_inner(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    mut spans: Vec<StyledTextSpan>,
) {
    let mut plain = String::new();
    for sp in &mut spans {
        sp.text = sanitize_untrusted_text(&sp.text);
        plain.push_str(&sp.text);
    }
    if spans.is_empty() {
        inner.dom.set_rich_spans(node_id, None);
    } else {
        inner.dom.set_rich_spans(node_id, Some(Arc::from(spans)));
    }
    let mut node_alive = false;
    if let Some(node) = inner.node_mut(node_id) {
        node.text = plain;
        node.set_text_dirty(true);
        node_alive = true;
    }
    if !node_alive {
        return;
    }
    inner.dom.clear_cached_text_layout(node_id, Some(0), true);
    sync_node_text_context(inner, node_id);
    inner.mark_node_structure_dirty(node_id);
}

pub(crate) fn hash_rich_spans(spans: &[StyledTextSpan]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    spans.len().hash(&mut h);
    for sp in spans {
        sp.text.hash(&mut h);
        sp.font_weight.hash(&mut h);
        sp.italic.hash(&mut h);
        sp.font_family.hash(&mut h);
        sp.color.map(|c| [c.r, c.g, c.b, c.a]).hash(&mut h);
    }
    h.finish()
}

fn has_contents_ancestor(inner: &ViewTreeInner, start: NodeId) -> bool {
    let mut cur = Some(start);
    while let Some(cid) = cur {
        let Some(n) = inner.node(cid) else {
            break;
        };
        if n.style.layout.display == DisplayMode::Contents {
            return true;
        }
        cur = n.parent;
    }
    false
}

fn find_concrete_layout_container(inner: &ViewTreeInner, start: Option<NodeId>) -> Option<NodeId> {
    let mut cur = start;
    while let Some(cid) = cur {
        let n = inner.node(cid)?;
        if n.style.layout.display != DisplayMode::Contents {
            return Some(cid);
        }
        cur = n.parent;
    }
    None
}

fn collect_flow_taffy_children(
    inner: &ViewTreeInner,
    dom_ids: &[NodeId],
    out: &mut Vec<krui_css_engine::layout::LayoutNodeId>,
) {
    for &cid in dom_ids {
        let Some(n) = inner.node(cid) else {
            continue;
        };
        if n.is_anchor() || n.style.layout.position == PositionMode::Fixed {
            continue;
        }
        if n.style.layout.display == DisplayMode::Contents {
            collect_flow_taffy_children(inner, &n.children, out);
        } else if let Some(tn) = n.taffy_node {
            out.push(tn);
        }
    }
}

pub(crate) fn sync_root_and_fixed_taffy(inner: &mut ViewTreeInner) {
    let roots = inner.dom.roots().to_vec();
    let mut flow_roots = Vec::with_capacity(roots.len());
    collect_flow_taffy_children(inner, &roots, &mut flow_roots);
    let fixed_taffy = inner.dom.prune_and_collect_fixed_taffy();
    inner
        .layout_engine
        .set_root_and_fixed_children(&flow_roots, &fixed_taffy);
}

pub(crate) fn sync_container_taffy_children(inner: &mut ViewTreeInner, container: Option<NodeId>) {
    let Some(pid) = find_concrete_layout_container(inner, container) else {
        sync_root_and_fixed_taffy(inner);
        return;
    };
    let Some((parent_taffy, taffy_children)) = inner.node(pid).and_then(|p| {
        let tn = p.taffy_node?;
        let mut out = Vec::with_capacity(p.children.len());
        collect_flow_taffy_children(inner, &p.children, &mut out);
        Some((tn, out))
    }) else {
        return;
    };
    inner
        .layout_engine
        .set_children(Some(parent_taffy), &taffy_children);
}

pub(crate) fn sync_after_dom_attach(
    inner: &mut ViewTreeInner,
    parent: Option<NodeId>,
    node_id: NodeId,
    taffy_node: krui_css_engine::layout::LayoutNodeId,
) {
    let (disp, pos) = inner
        .node(node_id)
        .map_or((DisplayMode::Flex, PositionMode::Relative), |n| {
            (n.style.layout.display, n.style.layout.position)
        });
    if pos == PositionMode::Fixed {
        inner.dom.register_fixed_node(node_id);
        sync_root_and_fixed_taffy(inner);
        return;
    }
    let Some(pid) = parent else {
        sync_root_and_fixed_taffy(inner);
        return;
    };
    if disp == DisplayMode::Contents || has_contents_ancestor(inner, pid) {
        sync_container_taffy_children(inner, Some(pid));
    } else if let Some(parent_taffy) = inner.node(pid).and_then(|p| p.taffy_node) {
        inner.layout_engine.append_child(parent_taffy, taffy_node);
    }
}

pub(crate) fn sync_after_dom_detach(
    inner: &mut ViewTreeInner,
    parent: Option<NodeId>,
    was_fixed: bool,
) {
    if was_fixed || parent.is_none() {
        sync_root_and_fixed_taffy(inner);
    }
    if let Some(pid) = parent
        && has_contents_ancestor(inner, pid)
    {
        sync_container_taffy_children(inner, Some(pid));
    }
}

pub(crate) fn sync_flow_children_effective_layout(inner: &mut ViewTreeInner, container_id: NodeId) {
    let child_ids = inner
        .node(container_id)
        .map(|n| n.children.clone())
        .unwrap_or_default();
    for cid in child_ids {
        sync_flow_child_recursive(inner, cid);
    }
}

fn sync_flow_child_recursive(inner: &mut ViewTreeInner, cid: NodeId) {
    let Some((is_anchor, disp, tn_opt, lay)) = inner.node(cid).filter(|n| n.alive()).map(|n| {
        (
            n.is_anchor(),
            n.style.layout.display,
            n.taffy_node,
            n.style.layout,
        )
    }) else {
        return;
    };
    if is_anchor {
        let mounted = inner
            .anchor(cid)
            .map(|a| a.mounted_nodes.clone())
            .unwrap_or_default();
        for mid in mounted {
            sync_flow_child_recursive(inner, mid);
        }
        return;
    }
    if disp == DisplayMode::Contents {
        sync_flow_children_effective_layout(inner, cid);
    } else if let Some(tn) = tn_opt {
        super::semantic_visibility::set_effective_taffy_layout(inner, cid, tn, lay);
    }
}

pub(crate) fn sync_node_layout_mode_if_changed(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    (prev_d, prev_p): (DisplayMode, PositionMode),
    (next_d, next_p): (DisplayMode, PositionMode),
) {
    let fixed_changed =
        prev_p != next_p && (prev_p == PositionMode::Fixed || next_p == PositionMode::Fixed);
    let contents_changed =
        prev_d != next_d && (prev_d == DisplayMode::Contents || next_d == DisplayMode::Contents);
    if prev_d != next_d || contents_changed {
        sync_flow_children_effective_layout(inner, node_id);
    }
    if !fixed_changed && !contents_changed {
        return;
    }
    if next_p == PositionMode::Fixed {
        inner.dom.register_fixed_node(node_id);
    } else {
        inner.dom.unregister_fixed_node(node_id);
    }
    let mut parent = inner.node(node_id).and_then(|n| n.parent);
    while let Some(pid) = parent {
        if inner
            .node(pid)
            .is_some_and(|p| p.style.layout.display != DisplayMode::Contents)
        {
            break;
        }
        parent = inner.node(pid).and_then(|p| p.parent);
    }
    sync_root_and_fixed_taffy(inner);
    if parent.is_some() {
        sync_container_taffy_children(inner, parent);
    }
}

pub(crate) fn collect_visible_subtree_text(
    inner: &ViewTreeInner,
    root_id: NodeId,
) -> Option<String> {
    let mut buf = String::new();
    append_visible_subtree_text(inner, root_id, &mut buf);
    let trimmed = buf.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn append_visible_subtree_text(inner: &ViewTreeInner, nid: NodeId, out: &mut String) {
    let Some(n) = inner.node(nid) else {
        return;
    };
    if n.is_anchor() || n.style.layout.display == DisplayMode::None || n.is_secret() {
        return;
    }
    let t = n.text.trim();
    if !t.is_empty() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(t);
    }
    for &c in &n.children {
        append_visible_subtree_text(inner, c, out);
    }
}

impl ViewTree {
    /// Returns `true` when CSS style mutations are pending restyle flush.
    #[must_use]
    pub fn has_pending_restyle(&self) -> bool {
        self.inner.borrow().style.is_stylo_dirty()
    }

    /// Flushes pending CSS restyles when dirty and drains any deferred node disposals.
    pub fn flush_pending_restyle_if_dirty(&mut self) {
        let flushed = {
            let mut inner = self.inner.borrow_mut();
            if inner.style.is_stylo_dirty() {
                crate::view_tree::sync::flush_pending_restyle(&mut inner);
                true
            } else {
                false
            }
        };
        if flushed {
            self.drain_deferred_disposals();
        }
    }

    /// Returns the appropriate OS cursor shape for the captured or hovered element without mutating state.
    pub fn hovered_cursor_kind(&self) -> HoveredCursorKind {
        let inner = self.inner.borrow();
        if let Some(cap_id) = inner.interaction.pointer_capture()
            && let Some(node) = inner.node(cap_id).filter(|n| !n.is_disabled())
            && let Some(explicit) = HoveredCursorKind::from_css_cursor(node.style.paint.cursor)
        {
            return explicit;
        }
        if inner
            .interaction
            .select_popup()
            .is_some_and(|p| p.pointer_hovered)
        {
            return HoveredCursorKind::Pointer;
        }
        let Some(hid) = inner.interaction.hovered_node() else {
            return HoveredCursorKind::Default;
        };
        let Some(node) = inner.node(hid) else {
            return HoveredCursorKind::Default;
        };
        if node.is_disabled() {
            return if node.style.paint.cursor == krui_style::CursorStyle::NotAllowed {
                HoveredCursorKind::NotAllowed
            } else {
                HoveredCursorKind::Default
            };
        }
        if let Some(explicit) = HoveredCursorKind::from_css_cursor(node.style.paint.cursor) {
            return explicit;
        }
        let has_click = inner.listeners(hid).is_some_and(|l| l.on_click.is_some());
        let has_label_for = inner.control(hid).is_some_and(|c| c.label_for.is_some());
        if is_node_text_selectable(node) || node.role.is_text_editable() {
            HoveredCursorKind::Text
        } else if matches!(
            node.role,
            SemanticRole::Button
                | SemanticRole::Checkbox
                | SemanticRole::RadioButton
                | SemanticRole::Slider
                | SemanticRole::ComboBox
                | SemanticRole::Link
        ) || node._tag == "label"
            || has_label_for
            || has_click
        {
            HoveredCursorKind::Pointer
        } else {
            HoveredCursorKind::Default
        }
    }
}
