use super::super::media_nodes::MediaData;
use super::sparse::CanvasData;
use super::DomStore;
use crate::view_tree::ime::text_edit::TextEditData;
use crate::view_tree::pointer_vars::PointerAndPseudoData;
use crate::view_tree::transitions::ActivePaintTransition;
use crate::view_tree::transitions_layout::ActiveLayoutTransition;
use crate::view_tree::NodeId;
use krui_signals::Scope;
use krui_style::{AnimationListRef, CompiledStyle, StyledTextSpan};
use std::rc::Rc;
use std::sync::Arc;

impl DomStore {
    #[inline]
    pub(crate) fn text_edit_mut(&mut self, id: NodeId) -> Option<&mut TextEditData> {
        self.sparse.text_edits.get_mut(&id)
    }

    #[inline]
    pub(crate) fn remove_text_edit(&mut self, id: NodeId) {
        self.sparse.text_edits.remove(&id);
    }

    #[inline]
    pub(crate) fn text_edits_iter_mut(
        &mut self,
    ) -> impl Iterator<Item = (&NodeId, &mut TextEditData)> {
        self.sparse.text_edits.iter_mut()
    }

    #[inline]
    pub(crate) fn pseudo_pointer_mut(&mut self, id: NodeId) -> Option<&mut PointerAndPseudoData> {
        self.sparse.pseudo_pointer.get_mut(&id)
    }

    #[inline]
    pub(crate) fn canvas_mut(&mut self, id: NodeId) -> Option<&mut CanvasData> {
        self.sparse.canvases.get_mut(&id)
    }

    #[inline]
    pub(crate) fn media_mut(&mut self, id: NodeId) -> Option<&mut MediaData> {
        self.sparse.media.get_mut(&id)
    }

    #[inline]
    pub(crate) fn set_aria_label(&mut self, id: NodeId, label: String) {
        self.sparse.aria_labels.insert(id, label);
    }

    #[inline]
    pub(crate) fn clear_aria_label(&mut self, id: NodeId) {
        self.sparse.aria_labels.remove(&id);
    }

    #[inline]
    pub(crate) fn set_rich_spans(&mut self, id: NodeId, spans: Option<Arc<[StyledTextSpan]>>) {
        match spans {
            Some(s) => {
                self.sparse.rich_spans.insert(id, s);
            }
            None => {
                self.sparse.rich_spans.remove(&id);
            }
        }
    }

    #[inline]
    pub(crate) fn set_last_target_style(&mut self, id: NodeId, style: Rc<CompiledStyle>) {
        self.sparse.last_target_styles.insert(id, style);
    }

    #[inline]
    pub(crate) fn remove_last_target_style(&mut self, id: NodeId) {
        self.sparse.last_target_styles.remove(&id);
    }

    #[inline]
    pub(crate) fn sync_last_target_style(&mut self, id: NodeId) {
        let keep = self.node(id).and_then(|n| {
            let needs = n.style.paint.transition.is_active()
                || n.animate_flip()
                || self.sparse.active_transitions.contains_key(&id)
                || self.sparse.active_layout_transitions.contains_key(&id);
            needs.then(|| Rc::clone(&n.style))
        });
        match keep {
            Some(rc) => {
                self.sparse.last_target_styles.insert(id, rc);
            }
            None => {
                self.sparse.last_target_styles.remove(&id);
            }
        }
    }

    #[inline]
    pub(crate) fn take_active_paint_transition(
        &mut self,
        id: NodeId,
    ) -> Option<ActivePaintTransition> {
        self.sparse.active_transitions.remove(&id)
    }

    #[inline]
    pub(crate) fn set_active_paint_transition(&mut self, id: NodeId, tr: ActivePaintTransition) {
        self.sparse.active_transitions.insert(id, tr);
    }

    #[inline]
    pub(crate) fn remove_active_paint_transition(&mut self, id: NodeId) {
        self.sparse.active_transitions.remove(&id);
    }

    #[inline]
    pub(crate) fn active_paint_transitions_iter_mut(
        &mut self,
    ) -> impl Iterator<Item = (&NodeId, &mut ActivePaintTransition)> {
        self.sparse.active_transitions.iter_mut()
    }

    #[inline]
    pub(crate) fn take_active_layout_transition(
        &mut self,
        id: NodeId,
    ) -> Option<ActiveLayoutTransition> {
        self.sparse.active_layout_transitions.remove(&id)
    }

    #[inline]
    pub(crate) fn set_active_layout_transition(&mut self, id: NodeId, tr: ActiveLayoutTransition) {
        self.sparse.active_layout_transitions.insert(id, tr);
    }

    #[inline]
    pub(crate) fn remove_active_layout_transition(&mut self, id: NodeId) {
        self.sparse.active_layout_transitions.remove(&id);
    }

    #[inline]
    pub(crate) fn active_layout_transition_mut(
        &mut self,
        id: NodeId,
    ) -> Option<&mut ActiveLayoutTransition> {
        self.sparse.active_layout_transitions.get_mut(&id)
    }

    #[inline]
    pub(crate) fn set_last_cascaded_animations(&mut self, id: NodeId, anims: AnimationListRef) {
        if anims.is_empty() {
            self.sparse.last_cascaded_animations.remove(&id);
        } else {
            self.sparse.last_cascaded_animations.insert(id, anims);
        }
    }

    #[inline]
    pub(crate) fn clear_transitions(&mut self) {
        self.sparse.clear_transitions();
        for node in &mut self.nodes {
            if node.alive() {
                node.set_style_initialized(false);
            }
        }
    }

    #[inline]
    pub(crate) fn push_directive_scope(&mut self, id: NodeId, scope: Scope) {
        self.sparse
            .directive_scopes
            .entry(id)
            .or_default()
            .push(scope);
    }

    #[inline]
    pub(crate) fn record_flip_origin(&mut self, id: NodeId, origin: (f32, f32)) {
        self.sparse.pending_flip_origins.insert(id, origin);
    }

    #[inline]
    pub(crate) fn has_pending_flip_origins(&self) -> bool {
        !self.sparse.pending_flip_origins.is_empty()
    }

    #[inline]
    pub(crate) fn take_pending_flip_origins(&mut self) -> Vec<(NodeId, (f32, f32))> {
        self.sparse.pending_flip_origins.drain().collect()
    }

    #[inline]
    pub(crate) fn add_active_hover_pointer_node(&mut self, id: NodeId) {
        if !self.sparse.active_hover_pointer_nodes.contains(&id) {
            self.sparse.active_hover_pointer_nodes.push(id);
        }
    }

    #[inline]
    pub(crate) fn retain_active_hover_pointer_nodes(&mut self, keep: impl FnMut(&NodeId) -> bool) {
        self.sparse.active_hover_pointer_nodes.retain(keep);
    }
}
