//! Engine-neutral Taffy 0.15 host trait, standalone layout runner, cache invariance, and
//! incremental rounding shared across layout integrations with [`CssEngine`].

mod rounding_cache;
pub(crate) mod style_slot;
mod tree_impl;
pub(crate) use rounding_cache::{
    CacheInvariance, HostChildIter, normalize_cache_input, resolve_lp_or_zero,
    round_layout_with_skip, style_cache_invariance_override,
};

use crate::CssNodeId;
use crate::layout_to_taffy::layout_style_to_taffy;
use krui_style::LayoutStyle;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use taffy::{
    AvailableSpace, AxisStaticEdge, AxisStaticPosition, BlockContext, BoxGenerationMode, Cache,
    CheapCloneStr, CoreStyle, Display, Layout, LayoutInput, LayoutOutput, NodeId, OofCandidate,
    OofPositioningArea, Point, RunMode, Size, Style, TraversePartialTree,
};

pub(crate) type NeutralIdent = Arc<str>;

/// Safe host interface implemented by `krui-css-engine::layout` / `krui-core` using only `taffy` 0.15 and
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
    /// Returns cached hoisted out-of-flow descendants anchored to containing block `node`.
    fn persisted_hoisted_children(&self, _node: NodeId) -> Option<&[NodeId]> {
        None
    }
    /// Clears cached hoisted out-of-flow descendants for containing block `node`.
    fn clear_persisted_hoisted_children(&mut self, _node: NodeId) {}
    /// Appends hoisted out-of-flow descendants for containing block `node`.
    fn add_persisted_hoisted_children(&mut self, _node: NodeId, _hoisted: &[NodeId]) {}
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
    } else {
        let mut visited = HashSet::new();
        copy_unrounded_standalone(&mut tree, root, &mut visited);
    }
}

fn copy_unrounded_standalone<H: TaffyLayoutHost>(
    tree: &mut StandaloneTaffyTree<'_, H>,
    node_id: NodeId,
    visited: &mut HashSet<NodeId>,
) {
    if !visited.insert(node_id) {
        return;
    }
    let layout = *tree.host.unrounded_layout(node_id);
    tree.host.set_final_layout(node_id, &layout);
    let children: Vec<NodeId> = tree.host.layout_children(node_id).to_vec();
    for child in children {
        copy_unrounded_standalone(tree, child, visited);
    }
    if let Some(persisted) = tree.host.persisted_hoisted_children(node_id) {
        let copy: Vec<NodeId> = persisted.to_vec();
        for child in copy {
            copy_unrounded_standalone(tree, child, visited);
        }
    } else if let Some(hoisted) = tree.hoisted_children.get(&node_id).cloned() {
        for child in hoisted {
            copy_unrounded_standalone(tree, child, visited);
        }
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
            self.hoisted_children.remove(&node_id);
            self.host.clear_persisted_hoisted_children(node_id);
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
    let (box_gen, display) = {
        let st_ref = tree.style_for(id);
        (CoreStyle::box_generation_mode(st_ref), st_ref.display)
    };
    if box_gen == BoxGenerationMode::None {
        tree.hoisted_children.remove(&id);
        tree.host.clear_persisted_hoisted_children(id);
        return taffy::compute_hidden_layout(tree, id);
    }
    match (display, has_in_flow_child) {
        (Display::None, _) => taffy::compute_hidden_layout(tree, id),
        (Display::Block, true) => taffy::compute_block_layout(tree, id, inputs, block_ctx),
        (Display::FlowRoot, true) => taffy::compute_block_layout(tree, id, inputs, None),
        (Display::Flex, true) => taffy::compute_flexbox_layout(tree, id, inputs),
        (Display::Grid, true) => taffy::compute_grid_layout(tree, id, inputs),
        (_, false) => {
            let st_ref = tree
                .override_styles
                .get(&id)
                .map_or(tree.default_style.as_ref(), Rc::as_ref);
            let run_mode = inputs.run_mode;
            let mut leaf_out = taffy::compute_leaf_layout(
                inputs,
                st_ref,
                |_, _| 0.0,
                |k, a| tree.host.measure_leaf(id, k, a, run_mode),
            );
            if child_count > 0 && run_mode == RunMode::PerformLayout {
                let pw = inputs.parent_size.width;
                let borders = [
                    resolve_lp_or_zero(st_ref.border.left, pw, |_, _| 0.0),
                    resolve_lp_or_zero(st_ref.border.right, pw, |_, _| 0.0),
                    resolve_lp_or_zero(st_ref.border.top, pw, |_, _| 0.0),
                    resolve_lp_or_zero(st_ref.border.bottom, pw, |_, _| 0.0),
                ];
                populate_standalone_leaf_oof(tree, id, borders, &mut leaf_out);
            }
            leaf_out
        }
    }
}

fn populate_standalone_leaf_oof<H: TaffyLayoutHost>(
    tree: &mut StandaloneTaffyTree<'_, H>,
    id: NodeId,
    [bl, br, bt, bb]: [f32; 4],
    output: &mut LayoutOutput,
) {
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
            drop(taffy::compute_hidden_layout(tree, child));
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
