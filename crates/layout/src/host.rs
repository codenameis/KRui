//! `SlotMap` layout node storage and [`TaffyLayoutHost`] adapter for [`crate::LayoutEngine`].

use crate::measure::measure_taffy_leaf;
use crate::TextContext;
use krui_css_engine::{CssNodeId, TaffyLayoutHost};
use krui_style::{AlignItems, Dimension, DisplayMode, FlexDirection, LayoutStyle, PositionMode};
use slotmap::{DefaultKey, SlotMap};
use taffy::prelude::{AvailableSpace, Size};
use taffy::{Cache, Layout, NodeId, RunMode};

pub(crate) struct LayoutNodeSlot {
    pub(crate) parent: Option<NodeId>,
    pub(crate) children: Vec<NodeId>,
    pub(crate) cache: Option<Box<Cache>>,
    pub(crate) unrounded: Layout,
    pub(crate) final_layout: Layout,
    pub(crate) last_unrounded_pass: u64,
    pub(crate) last_recomputed_pass: u64,
    pub(crate) unrounded_changed: bool,
    pub(crate) last_round_origin: Option<(f32, f32)>,
    pub(crate) text_context: Option<Box<TextContext>>,
    pub(crate) stylo_node: Option<CssNodeId>,
    pub(crate) fallback_style: Option<Box<LayoutStyle>>,
    pub(crate) override_style: Option<Box<LayoutStyle>>,
    pub(crate) content_visibility_skipped: bool,
    pub(crate) intrinsic_skip_size: (Option<f32>, Option<f32>),
}

impl LayoutNodeSlot {
    pub(crate) fn new(
        stylo_node: Option<CssNodeId>,
        fallback_style: Option<LayoutStyle>,
        override_style: Option<LayoutStyle>,
        text_context: Option<TextContext>,
    ) -> Self {
        Self {
            parent: None,
            children: Vec::new(),
            cache: None,
            unrounded: Layout::new(),
            final_layout: Layout::new(),
            last_unrounded_pass: 0,
            last_recomputed_pass: 0,
            unrounded_changed: true,
            last_round_origin: None,
            text_context: text_context.map(Box::new),
            stylo_node,
            fallback_style: fallback_style.map(Box::new),
            override_style: override_style.map(Box::new),
            content_visibility_skipped: false,
            intrinsic_skip_size: (None, None),
        }
    }
}

pub(crate) fn sync_override_membership_slot(
    slots: &SlotMap<DefaultKey, LayoutNodeSlot>,
    override_nodes: &mut Vec<NodeId>,
    node: NodeId,
) {
    let needs = slots
        .get(node.into())
        .is_some_and(|s| s.override_style.is_some() || s.stylo_node.is_none());
    let pos = override_nodes.iter().position(|&id| id == node);
    match (needs, pos) {
        (true, None) => override_nodes.push(node),
        (false, Some(idx)) => {
            override_nodes.swap_remove(idx);
        }
        _ => {}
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
    pub(crate) measure: &'a mut F,
    pub(crate) orphan_cache: Cache,
    pub(crate) orphan_layout: Layout,
    pub(crate) current_pass: u64,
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
        let slot = self.slots.get(node.into())?;
        if let Some(ov) = slot.override_style.as_deref() {
            Some(ov)
        } else if slot.stylo_node.is_none() {
            slot.fallback_style.as_deref()
        } else {
            None
        }
    }

    fn layout_children(&self, node: NodeId) -> &[NodeId] {
        self.slots
            .get(node.into())
            .filter(|s| !s.content_visibility_skipped)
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
                slot.unrounded_changed = true;
            }
            slot.last_unrounded_pass = self.current_pass;
        }
    }

    fn set_final_layout(&mut self, node: NodeId, layout: &Layout) {
        if let Some(slot) = self.slots.get_mut(node.into()) {
            slot.final_layout = *layout;
        }
    }

    fn mark_node_layout_recomputed(&mut self, node: NodeId) {
        if let Some(slot) = self.slots.get_mut(node.into()) {
            slot.last_recomputed_pass = self.current_pass;
        }
    }

    fn can_skip_round_subtree(&mut self, node: NodeId, cum_x: f32, cum_y: f32) -> bool {
        let Some(slot) = self.slots.get_mut(node.into()) else {
            return false;
        };
        let same_origin = slot.last_round_origin.is_some_and(|(px, py)| {
            px.to_bits() == cum_x.to_bits() && py.to_bits() == cum_y.to_bits()
        });
        if slot.last_recomputed_pass != self.current_pass && !slot.unrounded_changed && same_origin
        {
            return true;
        }
        slot.last_round_origin = Some((cum_x, cum_y));
        slot.unrounded_changed = false;
        false
    }

    fn measure_leaf(
        &mut self,
        node: NodeId,
        known_dimensions: Size<Option<f32>>,
        available_space: Size<AvailableSpace>,
        _run_mode: RunMode,
    ) -> Size<f32> {
        let slot = self.slots.get(node.into());
        if let Some(s) = slot.filter(|s| s.content_visibility_skipped) {
            let (iw, ih) = s.intrinsic_skip_size;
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
}
