//! Taffy 0.15 tree trait implementations for [`StandaloneTaffyTree`].

use super::{NeutralIdent, StandaloneTaffyTree, TaffyLayoutHost};
use crate::taffy_host::rounding_cache::{
    normalize_cache_input, style_cache_invariance_override, HostChildIter,
};
use taffy::{
    BlockContext, BoxGenerationMode, CacheTree, CoreStyle, Layout, LayoutBlockContainer,
    LayoutContainingBlock, LayoutFlexboxContainer, LayoutGridContainer, LayoutInput, LayoutOutput,
    LayoutPartialTree, NodeId, RoundTree, Style, TraversePartialTree, TraverseTree,
};

impl<H: TaffyLayoutHost> TraversePartialTree for StandaloneTaffyTree<'_, H> {
    type ChildIter<'c>
        = HostChildIter<'c>
    where
        Self: 'c;

    fn child_ids(&self, parent_node_id: NodeId) -> Self::ChildIter<'_> {
        HostChildIter(self.host.layout_children(parent_node_id).iter())
    }

    fn child_count(&self, parent_node_id: NodeId) -> usize {
        self.host.layout_children(parent_node_id).len()
    }

    fn get_child_id(&self, parent_node_id: NodeId, child_index: usize) -> NodeId {
        self.host.layout_children(parent_node_id)[child_index]
    }
}

impl<H: TaffyLayoutHost> TraverseTree for StandaloneTaffyTree<'_, H> {}

impl<H: TaffyLayoutHost> CacheTree for StandaloneTaffyTree<'_, H> {
    fn cache_get(&mut self, node_id: NodeId, input: &LayoutInput) -> Option<LayoutOutput> {
        let norm = normalize_cache_input(
            style_cache_invariance_override(self.style_for(node_id)),
            input,
        );
        self.host.layout_cache_mut(node_id).get(&norm)
    }

    fn cache_store(&mut self, node_id: NodeId, input: &LayoutInput, layout_output: LayoutOutput) {
        let norm = normalize_cache_input(
            style_cache_invariance_override(self.style_for(node_id)),
            input,
        );
        self.host
            .layout_cache_mut(node_id)
            .store(&norm, layout_output);
    }

    fn cache_clear(&mut self, node_id: NodeId) {
        self.host.layout_cache_mut(node_id).clear();
    }
}

impl<H: TaffyLayoutHost> LayoutPartialTree for StandaloneTaffyTree<'_, H> {
    type CoreContainerStyle<'c>
        = &'c Style<NeutralIdent>
    where
        Self: 'c;
    type CustomIdent = NeutralIdent;

    fn get_core_container_style(&self, node_id: NodeId) -> Self::CoreContainerStyle<'_> {
        self.style_for(node_id)
    }

    fn set_unrounded_layout(&mut self, node_id: NodeId, layout: &Layout) {
        self.host.set_unrounded_layout(node_id, layout);
    }

    fn resolve_calc_value(&self, _val: *const (), _basis: f32) -> f32 {
        0.0
    }

    fn compute_child_layout(&mut self, node_id: NodeId, inputs: LayoutInput) -> LayoutOutput {
        self.run_child_layout(node_id, inputs, None)
    }
}

impl<H: TaffyLayoutHost> LayoutContainingBlock for StandaloneTaffyTree<'_, H> {
    type OofItemStyle<'c>
        = &'c Style<NeutralIdent>
    where
        Self: 'c;

    fn get_oof_item_style(&self, node_id: NodeId) -> Self::OofItemStyle<'_> {
        self.style_for(node_id)
    }

    fn clear_hoisted_children(&mut self, node_id: NodeId) {
        self.hoisted_children.remove(&node_id);
        self.host.clear_persisted_hoisted_children(node_id);
    }

    fn add_hoisted_children(&mut self, node_id: NodeId, hoisted: &[NodeId]) {
        self.hoisted_children
            .entry(node_id)
            .or_default()
            .extend_from_slice(hoisted);
        self.host.add_persisted_hoisted_children(node_id, hoisted);
    }
}

impl<H: TaffyLayoutHost> LayoutBlockContainer for StandaloneTaffyTree<'_, H> {
    type BlockContainerStyle<'c>
        = &'c Style<NeutralIdent>
    where
        Self: 'c;
    type BlockItemStyle<'c>
        = &'c Style<NeutralIdent>
    where
        Self: 'c;

    fn get_block_container_style(&self, node_id: NodeId) -> Self::BlockContainerStyle<'_> {
        self.style_for(node_id)
    }

    fn get_block_child_style(&self, child_node_id: NodeId) -> Self::BlockItemStyle<'_> {
        self.style_for(child_node_id)
    }

    fn compute_block_child_layout(
        &mut self,
        node_id: NodeId,
        inputs: LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> LayoutOutput {
        self.run_child_layout(node_id, inputs, block_ctx)
    }
}

impl<H: TaffyLayoutHost> LayoutFlexboxContainer for StandaloneTaffyTree<'_, H> {
    type FlexboxContainerStyle<'c>
        = &'c Style<NeutralIdent>
    where
        Self: 'c;
    type FlexboxItemStyle<'c>
        = &'c Style<NeutralIdent>
    where
        Self: 'c;

    fn get_flexbox_container_style(&self, node_id: NodeId) -> Self::FlexboxContainerStyle<'_> {
        self.style_for(node_id)
    }

    fn get_flexbox_child_style(&self, child_node_id: NodeId) -> Self::FlexboxItemStyle<'_> {
        self.style_for(child_node_id)
    }
}

impl<H: TaffyLayoutHost> LayoutGridContainer for StandaloneTaffyTree<'_, H> {
    type GridContainerStyle<'c>
        = &'c Style<NeutralIdent>
    where
        Self: 'c;
    type GridItemStyle<'c>
        = &'c Style<NeutralIdent>
    where
        Self: 'c;

    fn get_grid_container_style(&self, node_id: NodeId) -> Self::GridContainerStyle<'_> {
        self.style_for(node_id)
    }

    fn get_grid_child_style(&self, child_node_id: NodeId) -> Self::GridItemStyle<'_> {
        self.style_for(child_node_id)
    }
}

impl<H: TaffyLayoutHost> RoundTree for StandaloneTaffyTree<'_, H> {
    fn get_unrounded_layout(&self, node_id: NodeId) -> Layout {
        *self.host.unrounded_layout(node_id)
    }

    fn set_final_layout(&mut self, node_id: NodeId, layout: &Layout) {
        self.host.set_final_layout(node_id, layout);
    }

    fn is_out_of_flow(&self, node_id: NodeId) -> bool {
        self.override_styles.get(&node_id).is_some_and(|ov| {
            ov.position.is_out_of_flow()
                && CoreStyle::box_generation_mode(ov.as_ref()) != BoxGenerationMode::None
        })
    }

    fn hoisted_child_count(&self, node_id: NodeId) -> usize {
        if let Some(persisted) = self.host.persisted_hoisted_children(node_id) {
            return persisted.len();
        }
        if self.hoisted_children.is_empty() {
            0
        } else {
            self.hoisted_children.get(&node_id).map_or(0, Vec::len)
        }
    }

    fn get_hoisted_child_id(&self, node_id: NodeId, index: usize) -> NodeId {
        if let Some(persisted) = self.host.persisted_hoisted_children(node_id) {
            return persisted[index];
        }
        self.hoisted_children[&node_id][index]
    }
}
