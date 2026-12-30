use super::super::node::NodeFlags;
use super::DomStore;
use super::components::StackingCounterDelta;
use crate::view_tree::NodeId;
use krui_text::ShapedTextLayout;

impl DomStore {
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

    pub(crate) fn mark_unbounded_visual_for_index(&mut self, index: u32) {
        let Some(id) = self
            .nodes
            .get(index as usize)
            .filter(|n| n.alive())
            .map(|n| n.id)
        else {
            return;
        };
        self.mark_unbounded_visual_upward(id);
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
    pub(crate) fn mark_all_alive_text_dirty(&mut self) {
        for node in self.nodes.iter_mut().filter(|n| n.alive()) {
            node.set_text_dirty(true);
        }
    }

    pub(crate) fn invalidate_all_text_caches(
        &mut self,
        mut on_taffy: impl FnMut(krui_css_engine::layout::LayoutNodeId),
    ) {
        for n in &mut self.nodes {
            if n.alive() && !n.is_anchor() {
                if n.cached_text_layout.take().is_some() {
                    self.cached_text_layout_entries =
                        self.cached_text_layout_entries.saturating_sub(1);
                }
                n.last_shaped_key = 0;
                if let Some(tn) = n.taffy_node {
                    on_taffy(tn);
                }
            }
        }
    }

    pub(crate) fn mark_subtree_paint_dirty_ancestors(&mut self, start: NodeId) {
        let mut cur = Some(start);
        while let Some(id) = cur {
            let Some(node) = self.nodes.get_mut(id.index as usize) else {
                break;
            };
            if !node.alive() || node.id.generation != id.generation {
                break;
            }
            node.set_subtree_paint_dirty(true);
            cur = node.parent;
        }
    }

    /// Reclaims trailing dead `ElementNode` slots and shrinks over-allocated sparse tables.
    /// Intentionally keeps `self.generations` intact so previously issued `NodeId` handles stay ABA-safe.
    pub(crate) fn maybe_compact_after_unmount(&mut self) -> bool {
        let len = self.nodes.len();
        let cap = self.nodes.capacity();
        if !((len > 256 && self.alive_count * 4 < len) || (cap > 512 && self.alive_count * 4 < cap))
        {
            return false;
        }
        while self.nodes.last().is_some_and(|n| !n.alive()) {
            drop(self.nodes.pop());
        }
        let new_len = self.nodes.len() as u32;
        self.free_nodes.retain(|&idx| idx < new_len);
        if self.nodes.capacity() > 256 && self.nodes.len() * 4 < self.nodes.capacity() {
            self.nodes.shrink_to((self.nodes.len() * 2).max(64));
        }
        if self.free_nodes.capacity() > 256
            && self.free_nodes.len() * 4 < self.free_nodes.capacity()
        {
            self.free_nodes
                .shrink_to((self.free_nodes.len() * 2).max(64));
        }
        self.sparse.shrink_after_unmount();
        true
    }

    pub(crate) fn node_arena_capacity(&self) -> usize {
        self.nodes.capacity()
    }

    pub(crate) fn node_cached_text_layout_count(&self) -> usize {
        self.cached_text_layout_entries
    }

    pub(crate) fn trim_idle_caches(&mut self) {
        // [Perf Why]: Generational idle trim (I13) preserves recently visible text layouts so
        // the first interaction after idle never re-shapes the active viewport.
        for n in &mut self.nodes {
            if n.text_cache_recent() {
                n.set_text_cache_recent(false);
            } else if n.cached_text_layout.take().is_some() {
                self.cached_text_layout_entries = self.cached_text_layout_entries.saturating_sub(1);
            }
        }
        self.text_layout_evict_cursor = 0;
        let _ = self.maybe_compact_after_unmount();
        self.sparse.shrink_after_unmount();
    }

    pub(crate) fn set_max_cached_text_layouts(&mut self, max_entries: usize) {
        let bounded = max_entries.max(32);
        self.max_cached_text_layouts = bounded;
        self.evict_cached_text_layouts_to(bounded, None);
    }

    pub(crate) fn set_cached_text_layout(
        &mut self,
        id: NodeId,
        shaped: std::sync::Arc<ShapedTextLayout>,
        shaped_key: u64,
    ) {
        let already_cached = self
            .node(id)
            .is_some_and(|n| n.cached_text_layout.is_some());
        if !already_cached {
            let target = self.max_cached_text_layouts.saturating_sub(1);
            self.evict_cached_text_layouts_to(target, Some(id.index as usize));
        }
        let cached = std::sync::Arc::new(
            crate::view_tree::node::CachedNodeTextLayout::from_shaped(shaped),
        );
        let inserted_new = if let Some(node) = self.node_mut(id) {
            let was_none = node.cached_text_layout.is_none();
            node.cached_text_layout = Some(cached);
            node.last_shaped_key = shaped_key;
            node.set_text_dirty(false);
            node.set_text_cache_recent(true);
            was_none
        } else {
            false
        };
        if inserted_new {
            self.cached_text_layout_entries += 1;
        }
    }

    pub(crate) fn clear_cached_text_layout(
        &mut self,
        id: NodeId,
        shaped_key: Option<u64>,
        mark_dirty: bool,
    ) {
        let had_cached = if let Some(node) = self.node_mut(id) {
            let took = node.cached_text_layout.take().is_some();
            if let Some(key) = shaped_key {
                node.last_shaped_key = key;
            }
            node.set_text_dirty(mark_dirty);
            took
        } else {
            false
        };
        if had_cached {
            self.cached_text_layout_entries = self.cached_text_layout_entries.saturating_sub(1);
        }
    }

    #[inline]
    pub(crate) fn node_flags_quarantined(&self, id: NodeId) -> bool {
        self.node(id).is_some_and(|n| n.is_quarantined())
    }

    pub(crate) fn clear_subtree_cached_text_layouts(&mut self, root: NodeId) {
        let mut stack = vec![root];
        let mut cleared = 0_usize;
        while let Some(cur) = stack.pop() {
            let Some(node) = self.node_mut(cur) else {
                continue;
            };
            if node.cached_text_layout.take().is_some() {
                cleared += 1;
            }
            node.last_shaped_key = 0;
            stack.extend_from_slice(&node.children);
        }
        self.cached_text_layout_entries = self.cached_text_layout_entries.saturating_sub(cleared);
    }

    fn evict_cached_text_layouts_to(&mut self, keep_at_most: usize, skip_idx: Option<usize>) {
        let len = self.nodes.len();
        if len == 0 || self.cached_text_layout_entries <= keep_at_most {
            return;
        }
        let mut checked = 0_usize;
        let max_checks = len.saturating_mul(2);
        while self.cached_text_layout_entries > keep_at_most && checked < max_checks {
            let idx = self.text_layout_evict_cursor % len;
            self.text_layout_evict_cursor = idx + 1;
            checked += 1;
            if skip_idx == Some(idx) {
                continue;
            }
            if let Some(n) = self.nodes.get_mut(idx)
                && n.cached_text_layout.is_some()
            {
                if n.text_cache_recent() {
                    n.set_text_cache_recent(false);
                    continue;
                }
                n.cached_text_layout = None;
                self.cached_text_layout_entries = self.cached_text_layout_entries.saturating_sub(1);
            }
        }
    }
}
