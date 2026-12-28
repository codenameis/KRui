//! `SlotMap` layout node storage and [`TaffyLayoutHost`] adapter for [`crate::layout::LayoutEngine`].

use crate::layout::TextContext;
use crate::layout::measure::measure_taffy_leaf;
use crate::{CssNodeId, TaffyLayoutHost};
use krui_style::{AlignItems, Dimension, DisplayMode, FlexDirection, LayoutStyle, PositionMode};
use slotmap::{DefaultKey, Key, SlotMap, SparseSecondaryMap};
use taffy::prelude::{AvailableSpace, Size};
use taffy::{Cache, Layout, NodeId, RunMode};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CompactFinalLayout {
    pub(crate) location: [f32; 2],
    pub(crate) size: [f32; 2],
    pub(crate) padding: [f32; 4],
    pub(crate) border: [f32; 4],
    pub(crate) overflow_max: [f32; 2],
}

impl CompactFinalLayout {
    #[inline]
    pub(crate) fn from_taffy(layout: &Layout) -> Self {
        Self {
            location: [layout.location.x, layout.location.y],
            size: [layout.size.width, layout.size.height],
            padding: [
                layout.padding.top,
                layout.padding.right,
                layout.padding.bottom,
                layout.padding.left,
            ],
            border: [
                layout.border.top,
                layout.border.right,
                layout.border.bottom,
                layout.border.left,
            ],
            overflow_max: [
                layout.scrollable_overflow_rect.right.max(layout.size.width),
                layout
                    .scrollable_overflow_rect
                    .bottom
                    .max(layout.size.height),
            ],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LayoutSlotFlags(u8);

impl LayoutSlotFlags {
    const UNROUNDED_CHANGED: u8 = 1 << 0;
    const CONTENT_VISIBILITY_SKIPPED: u8 = 1 << 1;
    const HAS_STYLE_OVERRIDE: u8 = 1 << 2;
    const HAS_FALLBACK_STYLE: u8 = 1 << 3;
    const DIRTY_WHILE_SKIPPED: u8 = 1 << 4;

    #[inline]
    pub(crate) const fn initial() -> Self {
        Self(Self::UNROUNDED_CHANGED)
    }

    #[inline]
    const fn has(self, bit: u8) -> bool {
        (self.0 & bit) != 0
    }

    #[inline]
    fn set(&mut self, bit: u8, val: bool) {
        if val {
            self.0 |= bit;
        } else {
            self.0 &= !bit;
        }
    }

    #[inline]
    pub(crate) const fn is_unrounded_changed(self) -> bool {
        self.has(Self::UNROUNDED_CHANGED)
    }

    #[inline]
    pub(crate) fn set_unrounded_changed(&mut self, val: bool) {
        self.set(Self::UNROUNDED_CHANGED, val);
    }

    #[inline]
    pub(crate) const fn is_cv_skipped(self) -> bool {
        self.has(Self::CONTENT_VISIBILITY_SKIPPED)
    }

    #[inline]
    pub(crate) const fn is_dirty_while_skipped(self) -> bool {
        self.has(Self::DIRTY_WHILE_SKIPPED)
    }

    #[inline]
    pub(crate) fn set_dirty_while_skipped(&mut self, val: bool) {
        self.set(Self::DIRTY_WHILE_SKIPPED, val);
    }

    #[inline]
    pub(crate) fn set_cv_skipped(&mut self, val: bool) {
        self.set(Self::CONTENT_VISIBILITY_SKIPPED, val);
    }

    #[inline]
    pub(crate) const fn has_override(self) -> bool {
        self.has(Self::HAS_STYLE_OVERRIDE)
    }

    #[inline]
    pub(crate) fn set_override(&mut self, val: bool) {
        self.set(Self::HAS_STYLE_OVERRIDE, val);
    }

    #[inline]
    pub(crate) const fn has_fallback(self) -> bool {
        self.has(Self::HAS_FALLBACK_STYLE)
    }

    #[inline]
    pub(crate) fn set_fallback(&mut self, val: bool) {
        self.set(Self::HAS_FALLBACK_STYLE, val);
    }
}

#[derive(Default)]
pub(crate) struct LayoutSparseTables {
    pub(crate) fallback_styles: SparseSecondaryMap<DefaultKey, Box<LayoutStyle>>,
    pub(crate) override_styles: SparseSecondaryMap<DefaultKey, Box<LayoutStyle>>,
    pub(crate) intrinsic_skip_sizes: SparseSecondaryMap<DefaultKey, (Option<f32>, Option<f32>)>,
    pub(crate) hoisted_children: SparseSecondaryMap<DefaultKey, Vec<NodeId>>,
}

impl LayoutSparseTables {
    pub(crate) fn remove(&mut self, key: DefaultKey) {
        self.fallback_styles.remove(key);
        self.override_styles.remove(key);
        self.intrinsic_skip_sizes.remove(key);
        self.hoisted_children.remove(key);
    }
}

pub(crate) struct LayoutNodeSlot {
    pub(crate) parent: DefaultKey,
    pub(crate) children: Vec<NodeId>,
    pub(crate) cache: Option<Box<Cache>>,
    pub(crate) text_context: Option<Box<TextContext>>,
    pub(crate) unrounded: Layout,
    pub(crate) final_layout: CompactFinalLayout,
    pub(crate) stylo_node: Option<CssNodeId>,
    pub(crate) last_round_origin: [f32; 2],
    pub(crate) last_unrounded_pass: u32,
    pub(crate) last_recomputed_pass: u32,
    pub(crate) flags: LayoutSlotFlags,
}

impl LayoutNodeSlot {
    pub(crate) fn new(stylo_node: Option<CssNodeId>) -> Self {
        Self {
            parent: DefaultKey::null(),
            children: Vec::new(),
            cache: None,
            text_context: None,
            unrounded: Layout::new(),
            final_layout: CompactFinalLayout::default(),
            stylo_node,
            last_round_origin: [f32::NAN, f32::NAN],
            last_unrounded_pass: 0,
            last_recomputed_pass: 0,
            flags: LayoutSlotFlags::initial(),
        }
    }

    #[inline]
    pub(crate) fn parent_id(&self) -> Option<NodeId> {
        (!self.parent.is_null()).then(|| NodeId::from(self.parent))
    }
}

pub(crate) fn remove_override_node_o1(
    override_nodes: &mut Vec<NodeId>,
    override_pos: &mut std::collections::HashMap<NodeId, usize>,
    node: NodeId,
) {
    if let Some(idx) = override_pos.remove(&node) {
        let _ = override_nodes.swap_remove(idx);
        if let Some(&moved) = override_nodes.get(idx) {
            override_pos.insert(moved, idx);
        }
    }
}

pub(crate) fn push_override_node_o1(
    override_nodes: &mut Vec<NodeId>,
    override_pos: &mut std::collections::HashMap<NodeId, usize>,
    node: NodeId,
) {
    if let std::collections::hash_map::Entry::Vacant(e) = override_pos.entry(node) {
        e.insert(override_nodes.len());
        override_nodes.push(node);
    }
}

pub(crate) fn sync_override_membership_slot(
    slots: &SlotMap<DefaultKey, LayoutNodeSlot>,
    override_nodes: &mut Vec<NodeId>,
    override_pos: &mut std::collections::HashMap<NodeId, usize>,
    node: NodeId,
) {
    let needs = slots
        .get(node.into())
        .is_some_and(|s| s.flags.has_override() || s.stylo_node.is_none());
    if needs {
        push_override_node_o1(override_nodes, override_pos, node);
    } else {
        remove_override_node_o1(override_nodes, override_pos, node);
    }
}

pub(crate) fn synthetic_root_layout_style(
    viewport_width: f32,
    viewport_height: f32,
) -> LayoutStyle {
    LayoutStyle {
        display: DisplayMode::Flex,
        position: PositionMode::Relative,
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Stretch,
        width: Dimension::Px(viewport_width),
        height: Dimension::Px(viewport_height),
        ..LayoutStyle::default()
    }
}

pub(crate) struct LayoutHost<'a, F> {
    pub(crate) slots: &'a mut SlotMap<DefaultKey, LayoutNodeSlot>,
    pub(crate) sparse: &'a mut LayoutSparseTables,
    pub(crate) measure: &'a mut F,
    pub(crate) orphan_cache: Cache,
    pub(crate) orphan_layout: Layout,
    pub(crate) current_pass: u32,
    pub(crate) override_nodes: &'a [NodeId],
}

impl<F> TaffyLayoutHost for LayoutHost<'_, F>
where
    F: FnMut(&TextContext, Option<f32>) -> (f32, f32),
{
    fn css_node_for_layout(&self, node: NodeId) -> Option<CssNodeId> {
        self.slots.get(node.into()).and_then(|s| s.stylo_node)
    }

    fn override_node_ids(&self) -> Option<&[NodeId]> {
        Some(self.override_nodes)
    }

    fn layout_style_override(&self, node: NodeId) -> Option<&LayoutStyle> {
        let key: DefaultKey = node.into();
        let slot = self.slots.get(key)?;
        if slot.flags.has_override() {
            self.sparse.override_styles.get(key).map(Box::as_ref)
        } else if slot.stylo_node.is_none() && slot.flags.has_fallback() {
            self.sparse.fallback_styles.get(key).map(Box::as_ref)
        } else {
            None
        }
    }

    fn layout_children(&self, node: NodeId) -> &[NodeId] {
        self.slots
            .get(node.into())
            .filter(|s| !s.flags.is_cv_skipped())
            .map_or(&[], |s| s.children.as_slice())
    }

    fn layout_cache_mut(&mut self, node: NodeId) -> &mut Cache {
        self.slots
            .get_mut(node.into())
            .map_or(&mut self.orphan_cache, |s| {
                s.cache.get_or_insert_with(|| Box::new(Cache::new()))
            })
    }

    fn unrounded_layout(&self, node: NodeId) -> &Layout {
        self.slots
            .get(node.into())
            .map_or(&self.orphan_layout, |s| &s.unrounded)
    }

    fn set_unrounded_layout(&mut self, node: NodeId, layout: &Layout) {
        if let Some(slot) = self.slots.get_mut(node.into()) {
            if slot.unrounded != *layout {
                slot.unrounded = *layout;
                slot.flags.set_unrounded_changed(true);
            }
            slot.last_unrounded_pass = self.current_pass;
        }
    }

    fn set_final_layout(&mut self, node: NodeId, layout: &Layout) {
        if let Some(slot) = self.slots.get_mut(node.into()) {
            slot.final_layout = CompactFinalLayout::from_taffy(layout);
        }
    }

    fn mark_node_layout_recomputed(&mut self, node: NodeId) {
        if let Some(slot) = self.slots.get_mut(node.into()) {
            slot.last_recomputed_pass = self.current_pass;
        }
    }

    fn persisted_hoisted_children(&self, node: NodeId) -> Option<&[NodeId]> {
        self.sparse
            .hoisted_children
            .get(node.into())
            .map(Vec::as_slice)
    }

    fn clear_persisted_hoisted_children(&mut self, node: NodeId) {
        self.sparse.hoisted_children.remove(node.into());
    }

    fn add_persisted_hoisted_children(&mut self, node: NodeId, hoisted: &[NodeId]) {
        let key: DefaultKey = node.into();
        if let Some(list) = self.sparse.hoisted_children.get_mut(key) {
            list.extend_from_slice(hoisted);
        } else {
            self.sparse.hoisted_children.insert(key, hoisted.to_vec());
        }
    }

    fn can_skip_round_subtree(&mut self, node: NodeId, cum_x: f32, cum_y: f32) -> bool {
        let Some(slot) = self.slots.get_mut(node.into()) else {
            return false;
        };
        let same_origin = !slot.last_round_origin[0].is_nan()
            && slot.last_round_origin[0].to_bits() == cum_x.to_bits()
            && slot.last_round_origin[1].to_bits() == cum_y.to_bits();
        if slot.last_recomputed_pass != self.current_pass
            && !slot.flags.is_unrounded_changed()
            && same_origin
        {
            return true;
        }
        slot.last_round_origin = [cum_x, cum_y];
        slot.flags.set_unrounded_changed(false);
        false
    }

    fn measure_leaf(
        &mut self,
        node: NodeId,
        known_dimensions: Size<Option<f32>>,
        available_space: Size<AvailableSpace>,
        _run_mode: RunMode,
    ) -> Size<f32> {
        let key: DefaultKey = node.into();
        let slot = self.slots.get(key);
        if slot.is_some_and(|s| s.flags.is_cv_skipped()) {
            let (iw, ih) = self
                .sparse
                .intrinsic_skip_sizes
                .get(key)
                .copied()
                .unwrap_or((None, None));
            let w = known_dimensions
                .width
                .unwrap_or_else(|| iw.unwrap_or(0.0))
                .max(0.0);
            let h = known_dimensions
                .height
                .unwrap_or_else(|| ih.unwrap_or(0.0))
                .max(0.0);
            return Size {
                width: if w.is_finite() { w } else { 0.0 },
                height: if h.is_finite() { h } else { 0.0 },
            };
        }
        let ctx = slot.and_then(|s| s.text_context.as_deref());
        measure_taffy_leaf(known_dimensions, available_space, ctx, self.measure)
    }
}

#[cfg(test)]
mod tests {
    use super::LayoutNodeSlot;

    #[test]
    fn layout_node_slot_stays_compact() {
        let size = std::mem::size_of::<LayoutNodeSlot>();
        #[cfg(target_pointer_width = "64")]
        assert!(
            size <= 800,
            "LayoutNodeSlot must stay compact (<= 800B), got {size}"
        );
        assert!(size > 0);
    }

    #[test]
    fn layout_node_slot_wave2_budget() {
        let size = std::mem::size_of::<LayoutNodeSlot>();
        #[cfg(target_pointer_width = "64")]
        assert!(
            size <= 240,
            "LayoutNodeSlot must stay <= 240B after sparse extraction, got {size}"
        );
    }
}
