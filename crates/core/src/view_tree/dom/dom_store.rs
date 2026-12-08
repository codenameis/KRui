//! Retained DOM slot storage, secondary sparse component table ownership,
//! root/top-layer registries, and node lifecycle state for `ViewTreeInner`.

use super::media_nodes::MediaData;
use super::node::ElementNode;
use super::sparse_tables::{CanvasData, NodeFlags, SparseComponents, TextEditData};
#[cfg(any(feature = "preview", feature = "studio-host"))]
use super::sparse_tables::{PreviewNodeMeta, ScrollData};
use crate::view_tree::paint_scene::dirty_tracker::StackingCounterDelta;
use crate::view_tree::pointer_vars::PointerAndPseudoData;
use crate::view_tree::transitions::ActivePaintTransition;
use crate::view_tree::transitions_layout::ActiveLayoutTransition;
use crate::view_tree::NodeId;
use krui_signals::{Effect, Scope};
use krui_style::{AnimationListRef, LayoutStyle, PaintStyle, PositionMode, StyledTextSpan};
use krui_stylo_bridge::StyloNodeId;
#[cfg(any(feature = "preview", feature = "studio-host"))]
use std::collections::HashMap;
use std::sync::Arc;

const INITIAL_NODE_SLOT_CAPACITY: usize = 64;

/// Outcome of releasing a single DOM node slot so callers can teardown Taffy/Stylo/effects.
pub(crate) struct ReleasedNodeSlot {
    pub(crate) taffy_node: Option<krui_layout::LayoutNodeId>,
    pub(crate) stylo_node: Option<StyloNodeId>,
    pub(crate) text_stylo_node: Option<StyloNodeId>,
    pub(crate) effects: Vec<Effect>,
    pub(crate) scopes: Vec<Scope>,
}

/// Outcome of resetting the entire DOM for `replace_root` / `transition_to`.
pub(crate) struct ResetDomOutput {
    pub(crate) old_scope: Scope,
    pub(crate) stylo_to_dispose: Vec<StyloNodeId>,
    pub(crate) leftover_effects: Vec<Effect>,
    pub(crate) leftover_scopes: Vec<Scope>,
}

/// Snapshot extracted from `DomStore` when hot-reloading a preview tree.
#[cfg(any(feature = "preview", feature = "studio-host"))]
pub(crate) struct PreviewRemountDomSnapshot {
    pub(crate) old_scope: Scope,
    pub(crate) stylo_to_dispose: Vec<StyloNodeId>,
    pub(crate) old_nodes: Vec<ElementNode>,
    pub(crate) old_edits: HashMap<NodeId, TextEditData>,
    pub(crate) old_scrolls: HashMap<NodeId, ScrollData>,
    pub(crate) old_media: HashMap<NodeId, MediaData>,
    pub(crate) old_preview_meta: HashMap<NodeId, PreviewNodeMeta>,
    pub(crate) effects: Vec<Effect>,
    pub(crate) scopes: Vec<Scope>,
}

/// Consolidated retained DOM arena, sparse secondary component tables, root lists,
/// top-layer popovers/fixed nodes, and mount batch tracking owned by `ViewTreeInner`.
pub(crate) struct DomStore {
    nodes: Vec<ElementNode>,
    sparse: SparseComponents,
    generations: Vec<u32>,
    free_nodes: Vec<u32>,
    roots: Vec<NodeId>,
    root_scope: Scope,
    fixed_nodes: Vec<NodeId>,
    open_popovers: Vec<NodeId>,
    mount_batch_depth: u32,
}

impl DomStore {
    pub(crate) fn new() -> Self {
        Self {
            nodes: Vec::with_capacity(INITIAL_NODE_SLOT_CAPACITY),
            sparse: SparseComponents::default(),
            generations: Vec::with_capacity(INITIAL_NODE_SLOT_CAPACITY),
            free_nodes: Vec::new(),
            roots: Vec::new(),
            root_scope: Scope::new(),
            fixed_nodes: Vec::new(),
            open_popovers: Vec::new(),
            mount_batch_depth: 0,
        }
    }

    #[inline]
    pub(crate) fn node(&self, id: NodeId) -> Option<&ElementNode> {
        self.nodes
            .get(id.index as usize)
            .filter(|n| n.alive() && n.id.generation == id.generation)
    }

    #[inline]
    pub(crate) fn node_mut(&mut self, id: NodeId) -> Option<&mut ElementNode> {
        self.nodes
            .get_mut(id.index as usize)
            .filter(|n| n.alive() && n.id.generation == id.generation)
    }

    #[inline]
    pub(crate) fn nodes(&self) -> &[ElementNode] {
        &self.nodes
    }

    #[inline]
    pub(crate) fn sparse(&self) -> &SparseComponents {
        &self.sparse
    }

    #[inline]
    pub(super) fn sparse_mut(&mut self) -> &mut SparseComponents {
        &mut self.sparse
    }

    #[inline]
    pub(super) fn node_and_sparse_mut(
        &mut self,
        id: NodeId,
    ) -> (Option<&mut ElementNode>, &mut SparseComponents) {
        let node = self
            .nodes
            .get_mut(id.index as usize)
            .filter(|n| n.alive() && n.id.generation == id.generation);
        (node, &mut self.sparse)
    }

    pub(crate) fn alloc_node(&mut self, build: impl FnOnce(NodeId) -> ElementNode) -> NodeId {
        let (slot_idx, generation) = if let Some(free_idx) = self.free_nodes.pop() {
            let gen = self
                .generations
                .get(free_idx as usize)
                .copied()
                .unwrap_or(0);
            (free_idx, gen)
        } else {
            let idx = self.nodes.len() as u32;
            if (idx as usize) >= self.generations.len() {
                self.generations.push(0);
            }
            let gen = self.generations.get(idx as usize).copied().unwrap_or(0);
            (idx, gen)
        };
        let node_id = NodeId::new(slot_idx, generation);
        let node = build(node_id);
        debug_assert_eq!(node.id, node_id);
        let idx = slot_idx as usize;
        if let Some(slot) = self.nodes.get_mut(idx) {
            *slot = node;
        } else {
            self.nodes.push(node);
        }
        node_id
    }

    pub(crate) fn release_slot(&mut self, id: NodeId) -> ReleasedNodeSlot {
        self.fixed_nodes.retain(|&fid| fid != id);
        self.open_popovers.retain(|&pid| pid != id);
        let (effects, scopes) = self.sparse.purge_node(id);
        let idx = id.index as usize;
        let (taffy_node, stylo_node, text_stylo_node) = self
            .nodes
            .get_mut(idx)
            .map(|node| {
                let sn = node.stylo_node.take();
                let ts = node.text_stylo_node.take();
                let tn = node.clear_for_unmount();
                if let Some(gen) = self.generations.get_mut(idx) {
                    *gen = gen.wrapping_add(1);
                }
                self.free_nodes.push(id.index);
                (tn, sn, ts)
            })
            .unwrap_or((None, None, None));
        ReleasedNodeSlot {
            taffy_node,
            stylo_node,
            text_stylo_node,
            effects,
            scopes,
        }
    }

    pub(crate) fn release_orphan_slot(
        &mut self,
        id: NodeId,
    ) -> (Option<StyloNodeId>, Option<StyloNodeId>) {
        let _ = self.sparse.purge_node(id);
        let idx = id.index as usize;
        self.nodes
            .get_mut(idx)
            .map(|orphan| {
                let sn = orphan.stylo_node.take();
                let ts = orphan.text_stylo_node.take();
                let _ = orphan.clear_for_unmount();
                if let Some(gen) = self.generations.get_mut(idx) {
                    *gen = gen.wrapping_add(1);
                }
                self.free_nodes.push(id.index);
                (sn, ts)
            })
            .unwrap_or((None, None))
    }

    fn prepare_reset(&mut self, next_scope: Scope) -> (Scope, Vec<StyloNodeId>) {
        let old_scope = std::mem::replace(&mut self.root_scope, next_scope);
        let mut stylo_to_dispose = Vec::new();
        for (node, gen) in self.nodes.iter_mut().zip(self.generations.iter_mut()) {
            if node.alive() {
                *gen = gen.wrapping_add(1);
                if let Some(tid) = node.text_stylo_node.take() {
                    stylo_to_dispose.push(tid);
                }
                if let Some(sid) = node.stylo_node.take() {
                    stylo_to_dispose.push(sid);
                }
            }
        }
        self.fixed_nodes.clear();
        self.open_popovers.clear();
        self.mount_batch_depth = 0;
        self.free_nodes.clear();
        self.roots.clear();
        (old_scope, stylo_to_dispose)
    }

    pub(crate) fn reset_for_replace_root(&mut self, next_scope: Scope) -> ResetDomOutput {
        let (old_scope, stylo_to_dispose) = self.prepare_reset(next_scope);
        let (leftover_effects, leftover_scopes) = self.sparse.clear_all_for_reset();
        self.nodes.clear();
        ResetDomOutput {
            old_scope,
            stylo_to_dispose,
            leftover_effects,
            leftover_scopes,
        }
    }

    #[cfg(any(feature = "preview", feature = "studio-host"))]
    pub(crate) fn take_for_preview_remount(
        &mut self,
        next_scope: Scope,
    ) -> PreviewRemountDomSnapshot {
        let (old_scope, stylo_to_dispose) = self.prepare_reset(next_scope);
        let old_nodes = std::mem::take(&mut self.nodes);
        let old_edits = std::mem::take(&mut self.sparse.text_edits);
        let old_scrolls = std::mem::take(&mut self.sparse.scrolls);
        let old_media = std::mem::take(&mut self.sparse.media);
        let old_preview_meta = std::mem::take(&mut self.sparse.preview_meta);
        let (effects, scopes) = self.sparse.clear_all_for_reset();
        PreviewRemountDomSnapshot {
            old_scope,
            stylo_to_dispose,
            old_nodes,
            old_edits,
            old_scrolls,
            old_media,
            old_preview_meta,
            effects,
            scopes,
        }
    }

    pub(crate) fn drop_cleanup(&mut self) {
        let (effs, scopes) = self.sparse.clear_all_for_reset();
        self.root_scope.dispose();
        for eff in effs {
            eff.dispose();
        }
        for scope in scopes {
            scope.dispose();
        }
    }

    #[inline]
    pub(crate) fn roots(&self) -> &[NodeId] {
        &self.roots
    }

    #[inline]
    pub(crate) fn push_root(&mut self, id: NodeId) {
        self.roots.push(id);
    }

    pub(crate) fn remove_root(&mut self, id: NodeId) {
        self.roots.retain(|&r| r != id);
    }

    pub(crate) fn splice_roots_before_anchor(
        &mut self,
        anchor_id: NodeId,
        flat_nodes: Vec<NodeId>,
    ) {
        super::control_flow::remove_flattened_nodes(&mut self.roots, &flat_nodes);
        let pos = self
            .roots
            .iter()
            .position(|&c| c == anchor_id)
            .unwrap_or(self.roots.len());
        self.roots.splice(pos..pos, flat_nodes);
    }

    pub(crate) fn mark_unbounded_visual_upward(&mut self, start: NodeId) {
        let mut cur = Some(start);
        while let Some(id) = cur {
            let Some(n) = self.nodes.get_mut(id.index as usize) else {
                break;
            };
            if !n.alive() || n.id.generation != id.generation || n.has_unbounded_visual() {
                break;
            }
            n.flags.set(NodeFlags::HAS_UNBOUNDED_VISUAL, true);
            cur = n.parent;
        }
    }

    pub(crate) fn sync_node_stacking_flags(&mut self, id: NodeId) -> StackingCounterDelta {
        let idx = id.index as usize;
        let Some(n) = self.nodes.get_mut(idx) else {
            return StackingCounterDelta::default();
        };
        let alive = n.alive() && n.id.generation == id.generation;
        let want_dialog = alive && !n.is_anchor() && n.is_dialog();
        let want_neg_z =
            alive && !n.is_anchor() && n.style.layout.has_z_index && n.style.layout.z_index < 0;
        let was_dialog = n.flags.contains(NodeFlags::COUNTED_DIALOG);
        let was_neg_z = n.flags.contains(NodeFlags::COUNTED_NEG_Z);
        n.flags.set(NodeFlags::COUNTED_DIALOG, want_dialog);
        n.flags.set(NodeFlags::COUNTED_NEG_Z, want_neg_z);
        let dialog = match (was_dialog, want_dialog) {
            (false, true) => 1,
            (true, false) => -1,
            _ => 0,
        };
        let neg_z = match (was_neg_z, want_neg_z) {
            (false, true) => 1,
            (true, false) => -1,
            _ => 0,
        };
        StackingCounterDelta { dialog, neg_z }
    }

    pub(crate) fn clear_unmounted_stacking_flags(&mut self, idx: usize) -> StackingCounterDelta {
        let Some(n) = self.nodes.get_mut(idx) else {
            return StackingCounterDelta::default();
        };
        let mut delta = StackingCounterDelta::default();
        if n.flags.contains(NodeFlags::COUNTED_DIALOG) {
            n.flags.set(NodeFlags::COUNTED_DIALOG, false);
            delta.dialog -= 1;
        }
        if n.flags.contains(NodeFlags::COUNTED_NEG_Z) {
            n.flags.set(NodeFlags::COUNTED_NEG_Z, false);
            delta.neg_z -= 1;
        }
        delta
    }

    #[inline]
    pub(crate) fn root_scope(&self) -> Scope {
        self.root_scope
    }

    #[inline]
    pub(crate) fn fixed_nodes(&self) -> &[NodeId] {
        &self.fixed_nodes
    }

    pub(crate) fn register_fixed_node(&mut self, id: NodeId) {
        if !self.fixed_nodes.contains(&id) {
            self.fixed_nodes.push(id);
        }
    }

    pub(crate) fn unregister_fixed_node(&mut self, id: NodeId) {
        self.fixed_nodes.retain(|&fid| fid != id);
    }

    pub(crate) fn prune_and_collect_fixed_taffy(&mut self) -> Vec<krui_layout::LayoutNodeId> {
        let nodes = &self.nodes;
        self.fixed_nodes.retain(|id| {
            nodes
                .get(id.index as usize)
                .filter(|n| n.alive() && n.id.generation == id.generation)
                .is_some_and(|n| !n.is_anchor() && n.style.layout.position == PositionMode::Fixed)
        });
        self.fixed_nodes
            .iter()
            .filter_map(|id| {
                nodes
                    .get(id.index as usize)
                    .filter(|n| n.alive() && n.id.generation == id.generation)
                    .and_then(|n| n.taffy_node)
            })
            .collect()
    }

    #[inline]
    pub(crate) fn open_popovers(&self) -> &[NodeId] {
        &self.open_popovers
    }

    pub(crate) fn open_popover(&mut self, id: NodeId) {
        self.open_popovers.retain(|&pid| pid != id);
        self.open_popovers.push(id);
    }

    pub(crate) fn close_popover(&mut self, id: NodeId) {
        self.open_popovers.retain(|&pid| pid != id);
    }

    #[inline]
    pub(crate) fn begin_mount_batch(&mut self) {
        self.mount_batch_depth = self.mount_batch_depth.saturating_add(1);
    }

    pub(crate) fn end_mount_batch(&mut self) -> bool {
        self.mount_batch_depth = self.mount_batch_depth.saturating_sub(1);
        self.mount_batch_depth == 0
    }

    #[inline]
    pub(crate) fn in_mount_batch(&self) -> bool {
        self.mount_batch_depth > 0
    }

    pub(crate) fn mark_all_alive_text_dirty(&mut self) {
        for node in self.nodes.iter_mut().filter(|n| n.alive()) {
            node.set_text_dirty(true);
        }
    }

    pub(crate) fn invalidate_all_text_caches(
        &mut self,
        mut on_taffy: impl FnMut(krui_layout::LayoutNodeId),
    ) {
        for n in &mut self.nodes {
            if n.alive() && !n.is_anchor() {
                n.cached_text_layout = None;
                n.last_shaped_key = 0;
                if let Some(tn) = n.taffy_node {
                    on_taffy(tn);
                }
            }
        }
    }

    pub(crate) fn mark_subtree_paint_dirty_ancestors(&mut self, start: NodeId) {
        let mut cur = Some(start);
        let mut is_first = true;
        while let Some(id) = cur {
            let Some(node) = self.nodes.get_mut(id.index as usize) else {
                break;
            };
            if !node.alive() || node.id.generation != id.generation {
                break;
            }
            let already_dirty = node.is_subtree_paint_dirty();
            node.set_subtree_paint_dirty(true);
            let next = node.parent;
            if !is_first && already_dirty {
                break;
            }
            is_first = false;
            cur = next;
        }
    }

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
    pub(crate) fn ensure_classes_mut(&mut self, id: NodeId) -> &mut Vec<String> {
        self.sparse.classes.entry(id).or_default()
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
    pub(crate) fn set_last_target_paint(&mut self, id: NodeId, paint: PaintStyle) {
        self.sparse.last_target_paints.insert(id, paint);
    }

    #[inline]
    pub(crate) fn remove_last_target_paint(&mut self, id: NodeId) {
        self.sparse.last_target_paints.remove(&id);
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
    pub(crate) fn set_last_target_layout(&mut self, id: NodeId, target: (LayoutStyle, f32)) {
        self.sparse.last_target_layouts.insert(id, target);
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
        self.sparse.last_cascaded_animations.insert(id, anims);
    }

    #[inline]
    pub(crate) fn clear_transitions(&mut self) {
        self.sparse.clear_transitions();
    }

    #[inline]
    pub(crate) fn clear_container_unit_cache(&mut self) {
        for entry in self.sparse.pseudo_pointer.values_mut() {
            entry.container_unit_px = (None, None);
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
}
