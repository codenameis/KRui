//! Retained DOM slot storage, secondary sparse component table ownership,
//! root/top-layer registries, and node lifecycle state for `ViewTreeInner`.

mod cache_compact;
mod sparse_ops;

#[cfg(any(feature = "preview", feature = "studio-host"))]
use super::media_nodes::MediaData;
use super::node::ElementNode;
use super::sparse_tables::SparseComponents;
#[cfg(any(feature = "preview", feature = "studio-host"))]
use super::sparse_tables::{PreviewNodeMeta, ScrollData, TextEditData};
use crate::view_tree::NodeId;
use krui_css_engine::CssNodeId;
use krui_signals::{Effect, Scope};
use krui_style::PositionMode;
#[cfg(any(feature = "preview", feature = "studio-host"))]
use std::collections::HashMap;

const INITIAL_NODE_SLOT_CAPACITY: usize = 64;

/// Outcome of releasing a single DOM node slot so callers can teardown Taffy/Stylo/effects.
pub(crate) struct ReleasedNodeSlot {
    pub(crate) taffy_node: Option<krui_layout::LayoutNodeId>,
    pub(crate) stylo_node: Option<CssNodeId>,
    pub(crate) text_stylo_node: Option<CssNodeId>,
    pub(crate) effects: Vec<Effect>,
    pub(crate) scopes: Vec<Scope>,
}

/// Outcome of resetting the entire DOM for `replace_root` / `transition_to`.
pub(crate) struct ResetDomOutput {
    pub(crate) old_scope: Scope,
    pub(crate) stylo_to_dispose: Vec<CssNodeId>,
    pub(crate) leftover_effects: Vec<Effect>,
    pub(crate) leftover_scopes: Vec<Scope>,
}

/// Snapshot extracted from `DomStore` when hot-reloading a preview tree.
#[cfg(any(feature = "preview", feature = "studio-host"))]
pub(crate) struct PreviewRemountDomSnapshot {
    pub(crate) old_scope: Scope,
    pub(crate) stylo_to_dispose: Vec<CssNodeId>,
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
    pub(super) nodes: Vec<ElementNode>,
    pub(super) sparse: SparseComponents,
    generations: Vec<u32>,
    pub(super) free_nodes: Vec<u32>,
    pub(super) alive_count: usize,
    pub(super) cached_text_layout_entries: usize,
    pub(super) max_cached_text_layouts: usize,
    pub(super) text_layout_evict_cursor: usize,
    roots: Vec<NodeId>,
    root_scope: Scope,
    fixed_nodes: Vec<NodeId>,
    open_popovers: Vec<NodeId>,
    mount_batch_depth: u32,
}

impl DomStore {
    pub(crate) fn new_with_text_layout_cap(max_cached_text_layouts: usize) -> Self {
        Self {
            nodes: Vec::with_capacity(INITIAL_NODE_SLOT_CAPACITY),
            sparse: SparseComponents::default(),
            generations: Vec::with_capacity(INITIAL_NODE_SLOT_CAPACITY),
            free_nodes: Vec::new(),
            alive_count: 0,
            cached_text_layout_entries: 0,
            max_cached_text_layouts: max_cached_text_layouts.max(32),
            text_layout_evict_cursor: 0,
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
        if node.alive() {
            self.alive_count += 1;
        }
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
                if node.alive() {
                    self.alive_count = self.alive_count.saturating_sub(1);
                }
                if node.cached_text_layout.is_some() {
                    self.cached_text_layout_entries =
                        self.cached_text_layout_entries.saturating_sub(1);
                }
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
    ) -> (Option<CssNodeId>, Option<CssNodeId>) {
        let _ = self.sparse.purge_node(id);
        let idx = id.index as usize;
        self.nodes
            .get_mut(idx)
            .map(|orphan| {
                if orphan.alive() {
                    self.alive_count = self.alive_count.saturating_sub(1);
                }
                if orphan.cached_text_layout.is_some() {
                    self.cached_text_layout_entries =
                        self.cached_text_layout_entries.saturating_sub(1);
                }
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

    fn prepare_reset(&mut self, next_scope: Scope) -> (Scope, Vec<CssNodeId>) {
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
        self.alive_count = 0;
        self.cached_text_layout_entries = 0;
        self.text_layout_evict_cursor = 0;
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
        if self.nodes.capacity() > 512 {
            self.nodes.shrink_to(INITIAL_NODE_SLOT_CAPACITY);
        }
        if self.free_nodes.capacity() > 256 {
            self.free_nodes.shrink_to(64);
        }
        self.sparse.shrink_after_unmount();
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

    pub(crate) fn remove_roots_batch(&mut self, remove_set: &std::collections::HashSet<NodeId>) {
        self.roots.retain(|r| !remove_set.contains(r));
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
}
