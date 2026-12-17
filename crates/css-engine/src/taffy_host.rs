//! Engine-neutral Taffy 0.15 host trait, standalone layout runner, cache invariance, and
//! incremental rounding shared across layout integrations with [`CssEngine`].

mod rounding_cache;
pub(crate) mod style_slot;
pub(crate) use rounding_cache::{
    normalize_cache_input, resolve_lp_or_zero, round_layout_with_skip,
    style_cache_invariance_override, HostChildIter,
};

use crate::layout_to_taffy::layout_style_to_taffy;
use crate::{CssEngine, CssNodeId};
use krui_style::LayoutStyle;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use taffy::{
    AvailableSpace, AxisStaticEdge, AxisStaticPosition, BlockContext, BoxGenerationMode, Cache,
    CacheTree, CheapCloneStr, CoreStyle, Display, Layout, LayoutBlockContainer,
    LayoutContainingBlock, LayoutFlexboxContainer, LayoutGridContainer, LayoutInput, LayoutOutput,
    LayoutPartialTree, NodeId, OofCandidate, OofPositioningArea, Point, RoundTree, RunMode, Size,
    Style, TraversePartialTree, TraverseTree,
};

pub(crate) type NeutralIdent = Arc<str>;

/// Safe host interface implemented by `krui-layout` / `krui-core` using only `taffy` 0.15 and
/// `krui_style` types.
pub trait TaffyLayoutHost {
    /// Returns the paired [`CssNodeId`] for `node`, if any.
    fn css_node_for_layout(&self, node: NodeId) -> Option<CssNodeId>;

    /// Optional explicit [`LayoutStyle`] override taking precedence over CSS styles.
    fn layout_style_override(&self, _node: NodeId) -> Option<&LayoutStyle> {
        None
    }

    /// Optional flat slice of `NodeId`s that currently require `layout_style_override`.
    fn override_node_ids(&self) -> Option<&[NodeId]> {
        None
    }

    fn layout_children(&self, node: NodeId) -> &[NodeId];
    fn layout_cache_mut(&mut self, node: NodeId) -> &mut Cache;
    fn unrounded_layout(&self, node: NodeId) -> &Layout;
    fn set_unrounded_layout(&mut self, node: NodeId, layout: &Layout);
    fn set_final_layout(&mut self, node: NodeId, layout: &Layout);
    /// Notifies the host that `node` missed Taffy's cache and recomputed its own layout.
    fn mark_node_layout_recomputed(&mut self, _node: NodeId) {}
    /// Returns `true` when `node`'s subtree can skip pixel rounding at cumulative `(cum_x, cum_y)`.
    fn can_skip_round_subtree(&mut self, _node: NodeId, _cum_x: f32, _cum_y: f32) -> bool {
        false
    }
    fn measure_leaf(
        &mut self,
        node: NodeId,
        known_dimensions: Size<Option<f32>>,
        available_space: Size<AvailableSpace>,
        run_mode: RunMode,
    ) -> Size<f32>;
}

/// Runs Taffy 0.15 layout (Block, Flexbox, Grid, `calc()`, OOF) directly against [`CssEngine`].
pub fn run_taffy_layout(
    engine: &CssEngine,
    host: &mut impl TaffyLayoutHost,
    root: NodeId,
    available_space: Size<AvailableSpace>,
    use_rounding: bool,
) {
    engine.run_taffy_layout(host, root, available_space, use_rounding);
}

/// Runs standalone Taffy 0.15 layout using only [`TaffyLayoutHost::layout_style_override`] nodes.
pub fn run_taffy_layout_standalone(
    host: &mut impl TaffyLayoutHost,
    root: NodeId,
    available_space: Size<AvailableSpace>,
    use_rounding: bool,
) {
    let override_styles = collect_override_styles::<NeutralIdent>(host, root);
    let mut tree = StandaloneTaffyTree {
        host,
        default_style: Rc::new(Style::<NeutralIdent>::DEFAULT),
        override_styles,
        hoisted_children: HashMap::new(),
    };
    taffy::compute_root_layout(&mut tree, root, available_space);
    if use_rounding {
        round_layout_with_skip(&mut tree, root, 0.0, 0.0, &mut |t, nid, px, py| {
            t.host.can_skip_round_subtree(nid, px, py)
        });
    }
}

#[inline]
pub(crate) fn collect_override_styles<S: CheapCloneStr>(
    host: &impl TaffyLayoutHost,
    root: NodeId,
) -> HashMap<NodeId, Rc<Style<S>>> {
    if let Some(ids) = host.override_node_ids() {
        let mut overrides = HashMap::with_capacity(ids.len());
        for &node in ids {
            if let Some(layout_style) = host.layout_style_override(node) {
                overrides.insert(node, Rc::new(layout_style_to_taffy(layout_style)));
            }
        }
        return overrides;
    }
    let mut overrides = HashMap::new();
    let mut visited = HashSet::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if !visited.insert(node) {
            continue;
        }
        if let Some(layout_style) = host.layout_style_override(node) {
            overrides.insert(node, Rc::new(layout_style_to_taffy(layout_style)));
        }
        stack.extend_from_slice(host.layout_children(node));
    }
    overrides
}

struct StandaloneTaffyTree<'a, H: TaffyLayoutHost> {
    host: &'a mut H,
    default_style: Rc<Style<NeutralIdent>>,
    override_styles: HashMap<NodeId, Rc<Style<NeutralIdent>>>,
    hoisted_children: HashMap<NodeId, Vec<NodeId>>,
}

impl<H: TaffyLayoutHost> StandaloneTaffyTree<'_, H> {
    fn style_for(&self, node: NodeId) -> &Style<NeutralIdent> {
        self.override_styles
            .get(&node)
            .map_or(self.default_style.as_ref(), Rc::as_ref)
    }

    fn run_child_layout(
        &mut self,
        node_id: NodeId,
        inputs: LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> LayoutOutput {
        if inputs.run_mode == RunMode::PerformHiddenLayout {
            self.host.mark_node_layout_recomputed(node_id);
            self.host.set_final_layout(node_id, &Layout::with_order(0));
            return taffy::compute_hidden_layout(self, node_id);
        }
        taffy::compute_cached_layout(self, node_id, inputs, |tree, id, inputs| {
            tree.host.mark_node_layout_recomputed(id);
            let mut output = compute_standalone_node_layout(tree, id, inputs, block_ctx);
            if inputs.run_mode == RunMode::PerformLayout {
                taffy::compute_oof_layout(tree, id, &mut output);
            }
            output
        })
    }
}

fn compute_standalone_node_layout<H: TaffyLayoutHost>(
    tree: &mut StandaloneTaffyTree<'_, H>,
    id: NodeId,
    inputs: LayoutInput,
    block_ctx: Option<&mut BlockContext<'_>>,
) -> LayoutOutput {
    let child_count = tree.child_count(id);
    let has_in_flow_child = (0..child_count).any(|i| {
        let cs = tree.style_for(tree.get_child_id(id, i));
        CoreStyle::box_generation_mode(cs) != BoxGenerationMode::None
            && !cs.position.is_out_of_flow()
    });
    let st = tree.style_for(id).clone();
    if CoreStyle::box_generation_mode(&st) == BoxGenerationMode::None {
        return taffy::compute_hidden_layout(tree, id);
    }
    match (st.display, has_in_flow_child) {
        (Display::None, _) => taffy::compute_hidden_layout(tree, id),
        (Display::Block, true) => taffy::compute_block_layout(tree, id, inputs, block_ctx),
        (Display::FlowRoot, true) => taffy::compute_block_layout(tree, id, inputs, None),
        (Display::Flex, true) => taffy::compute_flexbox_layout(tree, id, inputs),
        (Display::Grid, true) => taffy::compute_grid_layout(tree, id, inputs),
        (_, false) => {
            let run_mode = inputs.run_mode;
            let mut leaf_out = taffy::compute_leaf_layout(
                inputs,
                &st,
                |_, _| 0.0,
                |k, a| tree.host.measure_leaf(id, k, a, run_mode),
            );
            if child_count > 0 && run_mode == RunMode::PerformLayout {
                populate_standalone_leaf_oof(tree, id, &st, inputs.parent_size, &mut leaf_out);
            }
            leaf_out
        }
    }
}

fn populate_standalone_leaf_oof<H: TaffyLayoutHost>(
    tree: &mut StandaloneTaffyTree<'_, H>,
    id: NodeId,
    style: &Style<NeutralIdent>,
    parent_size: Size<Option<f32>>,
    output: &mut LayoutOutput,
) {
    let pw = parent_size.width;
    let bl = resolve_lp_or_zero(style.border.left, pw, |_, _| 0.0);
    let br = resolve_lp_or_zero(style.border.right, pw, |_, _| 0.0);
    let bt = resolve_lp_or_zero(style.border.top, pw, |_, _| 0.0);
    let bb = resolve_lp_or_zero(style.border.bottom, pw, |_, _| 0.0);
    output.oof_positioning_area = Some(OofPositioningArea {
        size: Size {
            width: (output.size.width - bl - br).max(0.0),
            height: (output.size.height - bt - bb).max(0.0),
        },
        offset: Point { x: bl, y: bt },
    });
    let child_count = tree.child_count(id);
    for order in 0..child_count {
        let child = tree.get_child_id(id, order);
        let cs = tree.style_for(child);
        if CoreStyle::box_generation_mode(cs) == BoxGenerationMode::None {
            tree.host
                .set_unrounded_layout(child, &Layout::with_order(order as u32));
            let _ = taffy::compute_hidden_layout(tree, child);
        } else if cs.position.is_out_of_flow() {
            output.oof_candidates.push(OofCandidate {
                node: child,
                order: order as u32,
                position: cs.position,
                static_position: Point {
                    x: AxisStaticPosition::from_edge(bl, AxisStaticEdge::Start),
                    y: AxisStaticPosition::from_edge(bt, AxisStaticEdge::Start),
                },
            });
        }
    }
}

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
    }

    fn add_hoisted_children(&mut self, node_id: NodeId, hoisted: &[NodeId]) {
        self.hoisted_children
            .entry(node_id)
            .or_default()
            .extend_from_slice(hoisted);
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
        if self.hoisted_children.is_empty() {
            0
        } else {
            self.hoisted_children.get(&node_id).map_or(0, Vec::len)
        }
    }

    fn get_hoisted_child_id(&self, node_id: NodeId, index: usize) -> NodeId {
        self.hoisted_children[&node_id][index]
    }
}
