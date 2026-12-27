//! # `krui-layout`
//!
//! Taffy 0.15 Flexbox, Block, and CSS Grid solver integration for KRui.
//!
//! Backs each layout node in a `SlotMap` slot that implements [`krui_css_engine::TaffyLayoutHost`],
//! reading CSS properties zero-copy from [`CssEngine`] while allowing explicit [`LayoutStyle`]
//! overrides for the synthetic root, `LayoutSlot` bindings, Tier-2 transitions, and standalone tests.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

mod host;
mod measure;
mod quarantine;
mod tree;

use host::{
    push_override_node_o1, sync_override_membership_slot, synthetic_root_layout_style, LayoutHost,
    LayoutNodeSlot, LayoutSparseTables,
};
use krui_css_engine::{run_taffy_layout, run_taffy_layout_standalone, CssEngine, CssNodeId};
pub use krui_style::LayoutRect;
use krui_style::LayoutStyle;
pub use measure::MIN_MEASURED_FONT_SIZE_PX;
use quarantine::{
    content_size_in_slot, detach_child_from_parent_in_slots, evict_subtree_caches_in_slots,
    mark_dirty_in_slots, resolved_border_in_slot, resolved_padding_in_slot,
};
pub use quarantine::{QuarantineInvalidation, TextContext};
use slotmap::{DefaultKey, SlotMap};
use taffy::prelude::{AvailableSpace, Size};
pub use taffy::NodeId as LayoutNodeId;
use taffy::{Cache, Layout, NodeId};

fn sanitize_viewport(width: f32, height: f32) -> (f32, f32) {
    (
        if width.is_finite() {
            width.max(0.0)
        } else {
            0.0
        },
        if height.is_finite() {
            height.max(0.0)
        } else {
            0.0
        },
    )
}

/// Manages the Taffy 0.15 layout tree with a synthetic viewport root and incremental cache clearing.
pub struct LayoutEngine {
    slots: SlotMap<DefaultKey, LayoutNodeSlot>,
    sparse: LayoutSparseTables,
    synthetic_root: NodeId,
    last_viewport_size: (f32, f32),
    relayout_passes: u64,
    pass_token: u32,
    override_nodes: Vec<NodeId>,
    override_pos: std::collections::HashMap<NodeId, usize>,
    cv_skipped_count: usize,
}

impl Default for LayoutEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl LayoutEngine {
    /// Creates a new [`LayoutEngine`] with an initial empty synthetic viewport root.
    pub fn new() -> Self {
        let mut slots = SlotMap::new();
        let mut sparse = LayoutSparseTables::default();
        let mut root_slot = LayoutNodeSlot::new(None);
        root_slot.flags.set_override(true);
        let root_key = slots.insert(root_slot);
        sparse
            .override_styles
            .insert(root_key, Box::new(synthetic_root_layout_style(0.0, 0.0)));
        let synthetic_root = NodeId::from(root_key);
        let mut override_pos = std::collections::HashMap::new();
        override_pos.insert(synthetic_root, 0);
        Self {
            slots,
            sparse,
            synthetic_root,
            last_viewport_size: (0.0, 0.0),
            relayout_passes: 0,
            pass_token: 0,
            override_nodes: vec![synthetic_root],
            override_pos,
            cv_skipped_count: 0,
        }
    }

    /// Returns the total number of Taffy layout passes executed since creation.
    pub fn relayout_passes(&self) -> u64 {
        self.relayout_passes
    }

    /// Returns `true` if `node`'s unrounded layout was updated during the latest layout pass.
    pub fn was_touched_in_last_pass(&self, node: NodeId) -> bool {
        self.pass_token > 0
            && self
                .slots
                .get(node.into())
                .is_some_and(|s| s.last_unrounded_pass == self.pass_token)
    }

    /// Returns `true` if `node` missed Taffy's cache and recomputed its own layout during the latest pass.
    pub fn was_recomputed_in_last_pass(&self, node: NodeId) -> bool {
        self.pass_token > 0
            && self
                .slots
                .get(node.into())
                .is_some_and(|s| s.last_recomputed_pass == self.pass_token)
    }

    /// Returns `true` if `node` has completed at least one layout pass.
    pub fn has_ever_laid_out(&self, node: NodeId) -> bool {
        self.slots
            .get(node.into())
            .is_some_and(|s| s.last_unrounded_pass > 0)
    }

    /// Returns `true` if any node in the layout tree is dirty or if the viewport dimensions changed.
    pub fn needs_layout(&self, viewport_width: f32, viewport_height: f32) -> bool {
        let (vw, vh) = sanitize_viewport(viewport_width, viewport_height);
        let size_changed = self.last_viewport_size.0.to_bits() != vw.to_bits()
            || self.last_viewport_size.1.to_bits() != vh.to_bits();
        size_changed
            || self
                .slots
                .get(self.synthetic_root.into())
                .is_some_and(|s| s.cache.as_deref().is_none_or(Cache::is_empty))
    }

    /// Allocates a new leaf node using an explicit fallback [`LayoutStyle`] (without Stylo binding).
    pub fn create_node(&mut self, style: &LayoutStyle) -> NodeId {
        let mut slot = LayoutNodeSlot::new(None);
        slot.flags.set_fallback(true);
        let key = self.slots.insert(slot);
        self.sparse.fallback_styles.insert(key, Box::new(*style));
        let id = NodeId::from(key);
        push_override_node_o1(&mut self.override_nodes, &mut self.override_pos, id);
        id
    }

    /// Allocates a new leaf node paired directly with a Stylo DOM node.
    pub fn create_stylo_node(&mut self, stylo_node: CssNodeId) -> NodeId {
        let slot = LayoutNodeSlot::new(Some(stylo_node));
        NodeId::from(self.slots.insert(slot))
    }

    /// Allocates a new leaf node with an initial [`TextContext`].
    pub fn create_node_with_context(
        &mut self,
        style: &LayoutStyle,
        context: TextContext,
    ) -> NodeId {
        let mut slot = LayoutNodeSlot::new(None);
        slot.flags.set_fallback(true);
        slot.text_context = Some(Box::new(context));
        let key = self.slots.insert(slot);
        self.sparse.fallback_styles.insert(key, Box::new(*style));
        let id = NodeId::from(key);
        push_override_node_o1(&mut self.override_nodes, &mut self.override_pos, id);
        id
    }

    /// Associates or clears the paired [`CssNodeId`] for `node` and marks it dirty if changed.
    pub fn set_stylo_node(&mut self, node: NodeId, stylo_node: Option<CssNodeId>) {
        let key: DefaultKey = node.into();
        if let Some(slot) = self.slots.get_mut(key) {
            if slot.stylo_node != stylo_node {
                slot.stylo_node = stylo_node;
                if stylo_node.is_none() && !slot.flags.has_fallback() {
                    slot.flags.set_fallback(true);
                    self.sparse.fallback_styles.insert(key, Box::default());
                } else if stylo_node.is_some() && slot.flags.has_fallback() {
                    slot.flags.set_fallback(false);
                    self.sparse.fallback_styles.remove(key);
                }
                sync_override_membership_slot(
                    &self.slots,
                    &mut self.override_nodes,
                    &mut self.override_pos,
                    node,
                );
                self.mark_dirty(node);
            }
        }
    }

    /// Sets an explicit [`LayoutStyle`] override on `node` (used by `LayoutSlot` and Tier-2 transitions).
    pub fn set_layout_override(&mut self, node: NodeId, style: LayoutStyle) {
        let key: DefaultKey = node.into();
        if let Some(slot) = self.slots.get_mut(key) {
            if self.sparse.override_styles.get(key).map(Box::as_ref) != Some(&style) {
                match self.sparse.override_styles.get_mut(key) {
                    Some(existing) => **existing = style,
                    None => {
                        self.sparse.override_styles.insert(key, Box::new(style));
                    }
                }
                slot.flags.set_override(true);
                sync_override_membership_slot(
                    &self.slots,
                    &mut self.override_nodes,
                    &mut self.override_pos,
                    node,
                );
                self.mark_dirty(node);
            }
        }
    }

    /// Removes any explicit [`LayoutStyle`] override on `node`, restoring its Stylo or fallback style.
    pub fn clear_layout_override(&mut self, node: NodeId) {
        let key: DefaultKey = node.into();
        if let Some(slot) = self.slots.get_mut(key) {
            if self.sparse.override_styles.remove(key).is_some() {
                slot.flags.set_override(false);
                sync_override_membership_slot(
                    &self.slots,
                    &mut self.override_nodes,
                    &mut self.override_pos,
                    node,
                );
                self.mark_dirty(node);
            }
        }
    }

    /// Returns the total number of live layout nodes (including the synthetic root).
    pub fn total_node_count(&self) -> usize {
        self.slots.len()
    }

    /// Updates a node's fallback [`LayoutStyle`] and marks it dirty only when changed.
    pub fn set_layout_style(&mut self, node: NodeId, style: &LayoutStyle) {
        let key: DefaultKey = node.into();
        let Some(slot) = self.slots.get_mut(key) else {
            return;
        };
        if self.sparse.fallback_styles.get(key).map(Box::as_ref) == Some(style) {
            return;
        }
        match self.sparse.fallback_styles.get_mut(key) {
            Some(existing) => **existing = *style,
            None => {
                self.sparse.fallback_styles.insert(key, Box::new(*style));
            }
        }
        slot.flags.set_fallback(true);
        self.mark_dirty(node);
    }

    /// Sets or clears the [`TextContext`] on `node` and marks `node` dirty when changed.
    pub fn set_text_context(&mut self, node: NodeId, context: Option<TextContext>) -> bool {
        self.set_text_context_with_dirty(node, context, true)
    }

    /// Sets or clears the [`TextContext`] on `node`, returning `true` when `node` was marked dirty.
    pub fn set_text_context_with_dirty(
        &mut self,
        node: NodeId,
        context: Option<TextContext>,
        mark_dirty: bool,
    ) -> bool {
        let Some(slot) = self.slots.get_mut(node.into()) else {
            return false;
        };
        if slot.text_context.as_deref() == context.as_ref() {
            return false;
        }
        match (&mut slot.text_context, context) {
            (Some(existing), Some(next)) => **existing = next,
            (slot_ctx, next) => *slot_ctx = next.map(Box::new),
        }
        if mark_dirty {
            self.mark_dirty(node);
            return true;
        }
        false
    }

    /// Marks `node` and its ancestors up to the synthetic root dirty for incremental relayout.
    pub fn mark_dirty(&mut self, node: NodeId) {
        mark_dirty_in_slots(&mut self.slots, node, self.cv_skipped_count > 0);
    }

    /// Drops boxed Taffy [`Cache`] allocations on strict descendants of `root` to reclaim offscreen memory.
    pub fn evict_subtree_caches(&mut self, root: NodeId) {
        evict_subtree_caches_in_slots(&mut self.slots, root);
    }

    /// Computes layout against [`CssEngine`] and any explicit overrides when dirty.
    pub fn compute_if_dirty_with_stylo(
        &mut self,
        engine: &CssEngine,
        viewport_width: f32,
        viewport_height: f32,
        measure: impl FnMut(&TextContext, Option<f32>) -> (f32, f32),
    ) -> bool {
        self.compute_if_dirty_inner(Some(engine), viewport_width, viewport_height, measure)
    }

    /// Computes standalone layout using explicit [`LayoutStyle`] nodes when dirty.
    pub fn compute_if_dirty_with_measure(
        &mut self,
        viewport_width: f32,
        viewport_height: f32,
        measure: impl FnMut(&TextContext, Option<f32>) -> (f32, f32),
    ) -> bool {
        self.compute_if_dirty_inner(None, viewport_width, viewport_height, measure)
    }

    /// Computes layout for `root` (attaching it under `synthetic_root` if needed) when dirty.
    pub fn compute_if_dirty(
        &mut self,
        root: NodeId,
        viewport_width: f32,
        viewport_height: f32,
    ) -> bool {
        if let Some(root_slot) = self.slots.get(self.synthetic_root.into()) {
            if !root_slot.children.contains(&root) {
                self.append_root(root);
            }
        }
        self.compute_if_dirty_with_measure(viewport_width, viewport_height, |_, _| (0.0, 0.0))
    }

    /// Reads the computed local layout rectangle of `node` relative to its parent.
    pub fn local_rect(&self, node: NodeId) -> LayoutRect {
        let Some(slot) = self.slots.get(node.into()) else {
            return LayoutRect::default();
        };
        LayoutRect {
            x: slot.final_layout.location[0],
            y: slot.final_layout.location[1],
            width: slot.final_layout.size[0],
            height: slot.final_layout.size[1],
        }
    }

    /// Returns resolved `(top, right, bottom, left)` padding pixels computed by Taffy for `node`.
    pub fn resolved_padding(&self, node: NodeId) -> [f32; 4] {
        resolved_padding_in_slot(&self.slots, node)
    }

    /// Returns resolved `(top, right, bottom, left)` border pixels computed by Taffy for `node`.
    pub fn resolved_border(&self, node: NodeId) -> [f32; 4] {
        resolved_border_in_slot(&self.slots, node)
    }

    /// Returns the scrollable content dimensions `(width, height)` computed by Taffy for `node`.
    pub fn content_size(&self, node: NodeId) -> (f32, f32) {
        content_size_in_slot(&self.slots, node)
    }

    fn detach_child_from_parent(&mut self, parent: NodeId, child: NodeId) {
        detach_child_from_parent_in_slots(
            &mut self.slots,
            parent,
            child,
            self.cv_skipped_count > 0,
        );
    }

    fn compute_if_dirty_inner(
        &mut self,
        engine: Option<&CssEngine>,
        viewport_width: f32,
        viewport_height: f32,
        mut measure: impl FnMut(&TextContext, Option<f32>) -> (f32, f32),
    ) -> bool {
        let (viewport_width, viewport_height) = sanitize_viewport(viewport_width, viewport_height);
        let size_changed = self.last_viewport_size.0.to_bits() != viewport_width.to_bits()
            || self.last_viewport_size.1.to_bits() != viewport_height.to_bits();
        if size_changed {
            self.set_layout_override(
                self.synthetic_root,
                synthetic_root_layout_style(viewport_width, viewport_height),
            );
        }
        if !self
            .slots
            .get(self.synthetic_root.into())
            .is_some_and(|s| s.cache.as_deref().is_none_or(Cache::is_empty))
        {
            return false;
        }
        let available = Size {
            width: AvailableSpace::Definite(viewport_width),
            height: AvailableSpace::Definite(viewport_height),
        };
        let next_pass = self.relayout_passes + 1;
        let next_token = self.pass_token.wrapping_add(1).max(1);
        let mut host = LayoutHost {
            slots: &mut self.slots,
            sparse: &mut self.sparse,
            measure: &mut measure,
            orphan_cache: Cache::new(),
            orphan_layout: Layout::new(),
            current_pass: next_token,
            override_nodes: &self.override_nodes,
        };
        match engine {
            Some(eng) => run_taffy_layout(eng, &mut host, self.synthetic_root, available, true),
            None => run_taffy_layout_standalone(&mut host, self.synthetic_root, available, true),
        }
        self.last_viewport_size = (viewport_width, viewport_height);
        self.relayout_passes = next_pass;
        self.pass_token = next_token;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sparse_total_entries(sparse: &LayoutSparseTables) -> usize {
        sparse.fallback_styles.len()
            + sparse.override_styles.len()
            + sparse.intrinsic_skip_sizes.len()
    }

    #[test]
    fn plain_stylo_nodes_allocate_zero_sparse_entries_and_remove_subtree_clears_sparse() {
        let mut engine = LayoutEngine::new();
        let baseline = sparse_total_entries(&engine.sparse); // synthetic root override only
        let mut css = krui_css_engine::CssEngine::new(krui_css_engine::DeviceConfig::default());
        let parent_css = css.alloc_element("div");
        let child_css = css.alloc_element("span");
        let parent = engine.create_stylo_node(parent_css);
        let child = engine.create_stylo_node(child_css);
        engine.append_child(parent, child);
        assert_eq!(sparse_total_entries(&engine.sparse), baseline);

        engine.set_layout_override(parent, LayoutStyle::default());
        engine.set_text_context(child, Some(TextContext::default()));
        engine.set_quarantine_skip(
            parent,
            true,
            (Some(10.0), Some(20.0)),
            QuarantineInvalidation::PreserveLayout,
        );
        assert!(sparse_total_entries(&engine.sparse) > baseline);

        engine.remove_subtree(parent);
        assert_eq!(sparse_total_entries(&engine.sparse), baseline);
    }

    #[test]
    fn override_pos_map_stays_consistent_across_swap_remove_and_readd() {
        let mut engine = LayoutEngine::new();
        let a = engine.create_node(&LayoutStyle::default());
        let b = engine.create_node(&LayoutStyle::default());
        let c = engine.create_node(&LayoutStyle::default());
        engine.remove_node(b);
        assert_eq!(engine.override_nodes.len(), engine.override_pos.len());
        for (i, &id) in engine.override_nodes.iter().enumerate() {
            assert_eq!(engine.override_pos.get(&id).copied(), Some(i));
        }
        let mut css = krui_css_engine::CssEngine::new(krui_css_engine::DeviceConfig::default());
        let sa = css.alloc_element("div");
        engine.set_stylo_node(a, Some(sa));
        engine.set_layout_override(a, LayoutStyle::default());
        engine.clear_layout_override(a);
        engine.remove_subtree(c);
        assert_eq!(engine.override_nodes.len(), engine.override_pos.len());
        assert!(!engine.override_pos.contains_key(&a));
        assert!(!engine.override_pos.contains_key(&b));
        assert!(!engine.override_pos.contains_key(&c));
        for (i, &id) in engine.override_nodes.iter().enumerate() {
            assert_eq!(engine.override_pos.get(&id).copied(), Some(i));
        }
    }

    #[test]
    fn unhiding_display_none_container_propagates_dirty_and_restores_child_size() {
        let mut engine = LayoutEngine::new();
        let wrap = engine.create_node(&LayoutStyle {
            display: krui_style::DisplayMode::Flex,
            ..LayoutStyle::default()
        });
        let child = engine.create_node(&LayoutStyle {
            width: krui_style::Dimension::Px(120.0),
            height: krui_style::Dimension::Px(28.0),
            ..LayoutStyle::default()
        });
        engine.append_root(wrap);
        engine.append_child(wrap, child);

        assert!(engine.compute_if_dirty(wrap, 400.0, 300.0));
        assert_eq!(engine.local_rect(child).width, 120.0);

        engine.set_layout_override(
            wrap,
            LayoutStyle {
                display: krui_style::DisplayMode::None,
                ..LayoutStyle::default()
            },
        );
        assert!(engine.compute_if_dirty(wrap, 400.0, 300.0));
        assert_eq!(engine.local_rect(child).width, 0.0);

        engine.clear_layout_override(wrap);
        assert!(engine.compute_if_dirty(wrap, 400.0, 300.0));
        assert_eq!(engine.local_rect(child).width, 120.0);
    }
}
