//! `ViewTree` / `ViewTreeInner` sparse component accessors and compiled-node initialization.

use super::{
    AnchorData, CanvasData, ControlData, Effect, ElementNode, EventListeners, InputKind, NodeId,
    Rc, ScrollData, SemanticRole, TextEditData, ViewTree, ViewTreeInner,
};

/// Split mutable borrow bundle combining an [`ElementNode`] with its [`TextEditData`] and input listener.
pub(crate) struct NodeEditBorrow<'a> {
    pub(crate) node: &'a mut ElementNode,
    pub(crate) edit: &'a mut TextEditData,
    pub(crate) on_input: Option<Rc<dyn Fn(String)>>,
}

impl ViewTreeInner {
    #[inline]
    pub(crate) fn text_edit(&self, id: NodeId) -> Option<&TextEditData> {
        self.dom.sparse().text_edits.get(&id)
    }

    #[inline]
    pub(crate) fn ensure_text_edit(&mut self, id: NodeId) -> &mut TextEditData {
        self.dom.sparse_mut().text_edits.entry(id).or_default()
    }

    #[inline]
    pub(crate) fn control(&self, id: NodeId) -> Option<&ControlData> {
        self.dom.sparse().controls.get(&id)
    }

    #[inline]
    pub(crate) fn ensure_control(&mut self, id: NodeId) -> &mut ControlData {
        self.dom.sparse_mut().controls.entry(id).or_default()
    }

    #[inline]
    pub(crate) fn ensure_pseudo_pointer(
        &mut self,
        id: NodeId,
    ) -> &mut crate::view_tree::pointer_vars::PointerAndPseudoData {
        self.dom.sparse_mut().pseudo_pointer.entry(id).or_default()
    }

    #[inline]
    pub(crate) fn listeners(&self, id: NodeId) -> Option<&EventListeners> {
        self.dom.sparse().listeners.get(&id)
    }

    #[inline]
    pub(crate) fn ensure_listeners(&mut self, id: NodeId) -> &mut EventListeners {
        self.dom.sparse_mut().listeners.entry(id).or_default()
    }

    #[inline]
    pub(crate) fn scroll(&self, id: NodeId) -> Option<&ScrollData> {
        self.dom.sparse().scrolls.get(&id)
    }

    #[inline]
    pub(crate) fn ensure_scroll(&mut self, id: NodeId) -> &mut ScrollData {
        self.dom.sparse_mut().scrolls.entry(id).or_default()
    }

    #[inline]
    pub(crate) fn ensure_canvas(&mut self, id: NodeId) -> &mut CanvasData {
        self.dom.sparse_mut().canvases.entry(id).or_default()
    }

    #[inline]
    pub(crate) fn anchor(&self, id: NodeId) -> Option<&AnchorData> {
        self.dom.sparse().anchors.get(&id)
    }

    #[inline]
    pub(crate) fn ensure_anchor(&mut self, id: NodeId) -> &mut AnchorData {
        self.dom.sparse_mut().anchors.entry(id).or_default()
    }

    #[inline]
    pub(crate) fn push_effect(&mut self, id: NodeId, effect: Effect) {
        if self.node(id).is_some() {
            self.dom
                .sparse_mut()
                .effects
                .entry(id)
                .or_default()
                .push(effect);
        } else {
            effect.dispose();
        }
    }

    #[inline]
    pub(crate) fn node_edit_mut(&mut self, id: NodeId) -> Option<NodeEditBorrow<'_>> {
        let (node_opt, sparse) = self.dom.node_and_sparse_mut(id);
        let node = node_opt?;
        let edit = sparse.text_edits.entry(id).or_default();
        let on_input = sparse.listeners.get(&id).and_then(|l| l.on_input.clone());
        Some(NodeEditBorrow {
            node,
            edit,
            on_input,
        })
    }
}

impl ViewTree {
    /// Returns the number of live entries across the 6 secondary behavior tables
    /// (`TextEditData`, `ControlData`, `EventListeners`, `ScrollData`, `CanvasData`, `AnchorData`).
    pub fn sparse_behavior_entry_count(&self) -> usize {
        self.inner.borrow().dom.sparse().behavior_entry_count()
    }
}

#[derive(Clone, Copy)]
pub(crate) struct CompiledNodeSparseInit {
    pub(crate) role: SemanticRole,
    pub(crate) input_kind: Option<InputKind>,
    pub(crate) is_canvas: bool,
    pub(crate) is_scroll: bool,
}

pub(crate) fn init_sparse_for_compiled_node(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    init: CompiledNodeSparseInit,
) {
    if init.role.is_text_editable() {
        let _ = inner.ensure_text_edit(node_id);
    }
    if let Some(kind) = init.input_kind {
        inner.ensure_control(node_id).input_kind = kind;
    }
    if init.is_canvas {
        inner.ensure_canvas(node_id).canvas_dirty = true;
    }
    if init.is_scroll {
        let _ = inner.ensure_scroll(node_id);
    }
}

pub(crate) fn attach_compiled_node_to_parent(
    inner: &mut ViewTreeInner,
    parent: Option<NodeId>,
    node_id: NodeId,
    taffy_node: krui_layout::LayoutNodeId,
) -> bool {
    if let Some(pid) = parent {
        if inner.node(pid).and_then(|p| p.taffy_node).is_some() {
            if let Some(pnode) = inner.node_mut(pid) {
                pnode.children.push(node_id);
            }
            crate::view_tree::layout_modes::sync_after_dom_attach(
                inner,
                Some(pid),
                node_id,
                taffy_node,
            );
            inner.style.auto_quarantine_mut().mark_needs_rescan();
            true
        } else {
            inner
                .a11y_engine
                .unregister_focusable(crate::view_tree::A11yId::from(node_id).0);
            let idx = node_id.index as usize;
            crate::view_tree::paint_scene::retained_cache::dec_stacking_counters_before_unmount(
                inner, idx,
            );
            let (orphan_sn, orphan_ts) = inner.dom.release_orphan_slot(node_id);
            inner.style.dispose_stylo_subtrees(orphan_sn, orphan_ts);
            inner.layout_engine.remove_node(taffy_node);
            false
        }
    } else {
        inner.dom.push_root(node_id);
        crate::view_tree::layout_modes::sync_after_dom_attach(inner, None, node_id, taffy_node);
        inner.style.auto_quarantine_mut().mark_needs_rescan();
        true
    }
}
