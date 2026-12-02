//! Retained DOM slot storage, secondary sparse component table ownership,
//! root/top-layer registries, and node lifecycle state for `ViewTreeInner`.

#[cfg(feature = "preview")]
use super::media_nodes::MediaData;
use super::node::ElementNode;
use super::sparse_tables::{NodeFlags, SparseComponents};
#[cfg(feature = "preview")]
use super::sparse_tables::{ScrollData, TextEditData};
use crate::view_tree::paint_scene::dirty_tracker::StackingCounterDelta;
use crate::view_tree::NodeId;
use krui_signals::{Effect, Scope};
use krui_style::PositionMode;
use krui_stylo_bridge::StyloNodeId;
#[cfg(feature = "preview")]
use std::collections::HashMap;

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
#[cfg(feature = "preview")]
pub(crate) struct PreviewRemountDomSnapshot {
    pub(crate) old_scope: Scope,
    pub(crate) stylo_to_dispose: Vec<StyloNodeId>,
    pub(crate) old_nodes: Vec<ElementNode>,
    pub(crate) old_edits: HashMap<NodeId, TextEditData>,
    pub(crate) old_scrolls: HashMap<NodeId, ScrollData>,
    pub(crate) old_media: HashMap<NodeId, MediaData>,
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
    pending_mount_selector_eval: bool,
}

impl DomStore {
    pub(crate) fn new() -> Self {
        Self {
            nodes: Vec::with_capacity(64),
            sparse: SparseComponents::default(),
            generations: Vec::with_capacity(64),
            free_nodes: Vec::new(),
            roots: Vec::new(),
            root_scope: Scope::new(),
            fixed_nodes: Vec::new(),
            open_popovers: Vec::new(),
            mount_batch_depth: 0,
            pending_mount_selector_eval: false,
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
    pub(crate) fn nodes_mut(&mut self) -> &mut [ElementNode] {
        &mut self.nodes
    }

    #[inline]
    pub(crate) fn sparse(&self) -> &SparseComponents {
        &self.sparse
    }

    #[inline]
    pub(crate) fn sparse_mut(&mut self) -> &mut SparseComponents {
        &mut self.sparse
    }

    #[inline]
    pub(crate) fn node_and_sparse_mut(
        &mut self,
        id: NodeId,
    ) -> (Option<&mut ElementNode>, &mut SparseComponents) {
        let node = self
            .nodes
            .get_mut(id.index as usize)
            .filter(|n| n.alive() && n.id.generation == id.generation);
        (node, &mut self.sparse)
    }

    pub(crate) fn allocate_slot(&mut self) -> (u32, u32) {
        if let Some(free_idx) = self.free_nodes.pop() {
            (free_idx, self.generations[free_idx as usize])
        } else {
            let idx = self.nodes.len() as u32;
            if (idx as usize) >= self.generations.len() {
                self.generations.push(0);
            }
            (idx, self.generations[idx as usize])
        }
    }

    pub(crate) fn insert_node_at_slot(&mut self, slot_idx: u32, node: ElementNode) {
        let idx = slot_idx as usize;
        if idx < self.nodes.len() {
            self.nodes[idx] = node;
        } else {
            self.nodes.push(node);
        }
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
        self.pending_mount_selector_eval = false;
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

    #[cfg(feature = "preview")]
    pub(crate) fn take_for_preview_remount(
        &mut self,
        next_scope: Scope,
    ) -> PreviewRemountDomSnapshot {
        let (old_scope, stylo_to_dispose) = self.prepare_reset(next_scope);
        let old_nodes = std::mem::take(&mut self.nodes);
        let old_edits = std::mem::take(&mut self.sparse.text_edits);
        let old_scrolls = std::mem::take(&mut self.sparse.scrolls);
        let old_media = std::mem::take(&mut self.sparse.media);
        let (effects, scopes) = self.sparse.clear_all_for_reset();
        PreviewRemountDomSnapshot {
            old_scope,
            stylo_to_dispose,
            old_nodes,
            old_edits,
            old_scrolls,
            old_media,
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
        if self.mount_batch_depth == 0 {
            self.pending_mount_selector_eval = false;
            true
        } else {
            false
        }
    }

    #[inline]
    pub(crate) fn in_mount_batch(&self) -> bool {
        self.mount_batch_depth > 0
    }
}
