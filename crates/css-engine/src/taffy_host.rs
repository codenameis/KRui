//! Engine-neutral Taffy 0.15 host trait, standalone layout runner, cache invariance, and
//! incremental rounding shared across layout integrations with [`CssEngine`].

use krui_style::LayoutStyle;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use taffy::{
    AvailableSpace, AxisStaticEdge, AxisStaticPosition, BlockContext, BoxGenerationMode, Cache,
    CacheTree, CheapCloneStr, CoreStyle, Display, ExpandedDimension, ExpandedLengthPercentage,
    ExpandedLengthPercentageAuto, FlexboxContainerStyle, FlexboxItemStyle, Layout,
    LayoutBlockContainer, LayoutContainingBlock, LayoutFlexboxContainer, LayoutGridContainer,
    LayoutInput, LayoutOutput, LayoutPartialTree, LengthPercentage, LengthPercentageAuto, NodeId,
    OofCandidate, OofPositioningArea, Point, RoundTree, RunMode, Size, SizingMode, Style,
    TraversePartialTree, TraverseTree,
};

pub(crate) type NeutralIdent = Arc<str>;

use crate::layout_to_taffy::layout_style_to_taffy;
use crate::{CssEngine, CssNodeId};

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
fn is_lp_fixed(lp: LengthPercentage) -> bool {
    matches!(lp.expand(), ExpandedLengthPercentage::Length(_))
}

#[inline]
fn is_lpa_parent_independent(lpa: LengthPercentageAuto) -> bool {
    matches!(
        lpa.expand(),
        ExpandedLengthPercentageAuto::Length(_) | ExpandedLengthPercentageAuto::Auto
    )
}

#[inline]
fn is_dim_parent_independent(dim: taffy::style::Dimension) -> bool {
    matches!(
        dim.expand(),
        ExpandedDimension::Length(_)
            | ExpandedDimension::Auto
            | ExpandedDimension::MinContent
            | ExpandedDimension::MaxContent
    )
}

/// Returns `(parent_size_independent, has_fixed_px_width)` for Taffy cache key normalization.
pub(crate) fn core_style_cache_invariance<S>(style: &S, display: Display) -> (bool, bool)
where
    S: CoreStyle + FlexboxContainerStyle + FlexboxItemStyle,
{
    if matches!(display, Display::Grid | Display::None)
        || style.box_generation_mode() == BoxGenerationMode::None
        || style.position().is_out_of_flow()
    {
        return (false, false);
    }
    let (sz, min_sz, max_sz) = (style.size(), style.min_size(), style.max_size());
    let (m, p, b, ins) = (
        style.margin(),
        style.padding(),
        style.border(),
        style.inset(),
    );
    let mut indep = is_dim_parent_independent(sz.width)
        && is_dim_parent_independent(sz.height)
        && is_lpa_parent_independent(min_sz.width)
        && is_lpa_parent_independent(min_sz.height)
        && is_lpa_parent_independent(max_sz.width)
        && is_lpa_parent_independent(max_sz.height)
        && is_lpa_parent_independent(m.left)
        && is_lpa_parent_independent(m.right)
        && is_lpa_parent_independent(m.top)
        && is_lpa_parent_independent(m.bottom)
        && is_lp_fixed(p.left)
        && is_lp_fixed(p.right)
        && is_lp_fixed(p.top)
        && is_lp_fixed(p.bottom)
        && is_lp_fixed(b.left)
        && is_lp_fixed(b.right)
        && is_lp_fixed(b.top)
        && is_lp_fixed(b.bottom)
        && is_lpa_parent_independent(ins.left)
        && is_lpa_parent_independent(ins.right)
        && is_lpa_parent_independent(ins.top)
        && is_lpa_parent_independent(ins.bottom)
        && is_dim_parent_independent(style.flex_basis());
    if display == Display::Flex {
        let gap = FlexboxContainerStyle::gap(style);
        indep &= is_lp_fixed(gap.width) && is_lp_fixed(gap.height);
    }
    if !indep {
        return (false, false);
    }
    let has_fixed_px_width =
        matches!(sz.width.expand(), ExpandedDimension::Length(v) if v.is_finite());
    (true, has_fixed_px_width)
}

#[inline]
pub(crate) fn style_cache_invariance_override<S: CheapCloneStr>(ov: &Style<S>) -> (bool, bool) {
    core_style_cache_invariance(ov, ov.display)
}

/// Normalizes Taffy `LayoutInput` keys for nodes whose own geometry is invariant to parent size.
#[inline]
pub(crate) fn normalize_cache_input(indep: (bool, bool), input: &LayoutInput) -> LayoutInput {
    let mut out = *input;
    if indep.0 {
        out.parent_size = taffy::Size::NONE;
    }
    if indep.1
        && input.sizing_mode == SizingMode::InherentSize
        && input.known_dimensions.width.is_none()
        && matches!(input.available_space.width, AvailableSpace::Definite(_))
    {
        out.available_space.width = AvailableSpace::Definite(0.0);
    }
    out
}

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

#[inline]
pub(crate) fn resolve_lp_or_zero(
    lp: LengthPercentage,
    basis: Option<f32>,
    resolve_calc: impl FnOnce(*const (), f32) -> f32,
) -> f32 {
    match lp.expand() {
        ExpandedLengthPercentage::Length(v) => v,
        ExpandedLengthPercentage::Percent(p) => basis.map_or(0.0, |b| b * p),
        ExpandedLengthPercentage::Calc(ptr) => basis.map_or(0.0, |b| resolve_calc(ptr, b)),
    }
}

pub(crate) fn compute_rounded_layout(
    unrounded: &Layout,
    parent_x: f32,
    parent_y: f32,
) -> (Layout, f32, f32) {
    let mut layout = *unrounded;
    let cum_x = parent_x + unrounded.location.x;
    let cum_y = parent_y + unrounded.location.y;
    let (r_px, r_py) = (parent_x.round(), parent_y.round());
    let (r_cx, r_cy) = (cum_x.round(), cum_y.round());
    let r_right = (cum_x + unrounded.size.width).round();
    let r_bottom = (cum_y + unrounded.size.height).round();
    layout.location.x = r_cx - r_px;
    layout.location.y = r_cy - r_py;
    layout.size.width = r_right - r_cx;
    layout.size.height = r_bottom - r_cy;
    layout.scrollbar_size.width = unrounded.scrollbar_size.width.round();
    layout.scrollbar_size.height = unrounded.scrollbar_size.height.round();
    layout.border.left = (cum_x + unrounded.border.left).round() - r_cx;
    layout.border.right = r_right - (cum_x + unrounded.size.width - unrounded.border.right).round();
    layout.border.top = (cum_y + unrounded.border.top).round() - r_cy;
    layout.border.bottom =
        r_bottom - (cum_y + unrounded.size.height - unrounded.border.bottom).round();
    layout.padding.left = (cum_x + unrounded.padding.left).round() - r_cx;
    layout.padding.right =
        r_right - (cum_x + unrounded.size.width - unrounded.padding.right).round();
    layout.padding.top = (cum_y + unrounded.padding.top).round() - r_cy;
    layout.padding.bottom =
        r_bottom - (cum_y + unrounded.size.height - unrounded.padding.bottom).round();
    layout.scrollable_overflow_rect.left =
        (cum_x + unrounded.scrollable_overflow_rect.left).round() - r_cx;
    layout.scrollable_overflow_rect.right =
        (cum_x + unrounded.scrollable_overflow_rect.right).round() - r_cx;
    layout.scrollable_overflow_rect.top =
        (cum_y + unrounded.scrollable_overflow_rect.top).round() - r_cy;
    layout.scrollable_overflow_rect.bottom =
        (cum_y + unrounded.scrollable_overflow_rect.bottom).round() - r_cy;
    (layout, cum_x, cum_y)
}

/// Incrementally rounds `node_id` matching Taffy 0.15 pixel rounding while skipping clean subtrees.
pub(crate) fn round_layout_with_skip<T>(
    tree: &mut T,
    node_id: NodeId,
    parent_x: f32,
    parent_y: f32,
    can_skip: &mut impl FnMut(&mut T, NodeId, f32, f32) -> bool,
) where
    T: RoundTree + TraversePartialTree,
{
    if can_skip(tree, node_id, parent_x, parent_y) {
        return;
    }
    let unrounded = tree.get_unrounded_layout(node_id);
    let (rounded, cum_x, cum_y) = compute_rounded_layout(&unrounded, parent_x, parent_y);
    tree.set_final_layout(node_id, &rounded);
    let child_count = tree.child_count(node_id);
    for idx in 0..child_count {
        let child = tree.get_child_id(node_id, idx);
        if !tree.is_out_of_flow(child) {
            round_layout_with_skip(tree, child, cum_x, cum_y, can_skip);
        }
    }
    let hoisted_count = tree.hoisted_child_count(node_id);
    for idx in 0..hoisted_count {
        let child = tree.get_hoisted_child_id(node_id, idx);
        round_layout_with_skip(tree, child, cum_x, cum_y, can_skip);
    }
}

pub(crate) struct HostChildIter<'a>(pub(crate) std::slice::Iter<'a, NodeId>);

impl Iterator for HostChildIter<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().copied()
    }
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
