//! Pure-Rust Taffy 0.15 layout tree adapter over `CssEngine` computed styles and `TaffyLayoutHost`.

mod calc_table;
mod tree_impl;
use calc_table::{CalcTable, apply_deferred_calcs};

use crate::CssEngine;
use crate::layout_to_taffy::layout_style_to_taffy;
use crate::taffy_host::style_slot::{CachedTaffyStyle, is_inline_display};
use crate::taffy_host::{
    CacheInvariance, NeutralIdent, TaffyLayoutHost, resolve_lp_or_zero, round_layout_with_skip,
    style_cache_invariance_override,
};
use std::collections::{HashMap, HashSet};
use taffy::{
    AlignItems, AvailableSpace, AxisStaticEdge, AxisStaticPosition, BlockContext,
    BoxGenerationMode, CoreStyle, Display, FlexDirection, FlexWrap, Layout, LayoutInput,
    LayoutOutput, NodeId, OofCandidate, OofPositioningArea, Point, RunMode, Size, Style,
    TraversePartialTree,
};

/// Runs Taffy 0.15 layout (Block, Flexbox, Grid, `calc()`, OOF) directly against [`CssEngine`].
pub fn run_taffy_layout(
    engine: &CssEngine,
    host: &mut impl TaffyLayoutHost,
    root: NodeId,
    available_space: Size<AvailableSpace>,
    use_rounding: bool,
) {
    run_engine_taffy_layout(engine, host, root, available_space, use_rounding);
}

impl CssEngine {
    /// Runs Taffy 0.15 layout directly against this engine's computed styles.
    pub fn run_taffy_layout<H: TaffyLayoutHost>(
        &self,
        host: &mut H,
        root: NodeId,
        available_space: Size<AvailableSpace>,
        use_rounding: bool,
    ) {
        run_engine_taffy_layout(self, host, root, available_space, use_rounding);
    }
}

/// Runs Taffy 0.15 layout over the [`TaffyLayoutHost`] tree using styles computed in [`CssEngine`].
pub(crate) fn run_engine_taffy_layout<H: TaffyLayoutHost>(
    engine: &CssEngine,
    host: &mut H,
    root: NodeId,
    available_space: Size<AvailableSpace>,
    use_rounding: bool,
) {
    let default_style = Style::<NeutralIdent>::default();
    let default_cache_invariance = style_cache_invariance_override(&default_style);
    let override_styles = collect_engine_overrides(host, root);

    let mut tree = EngineTaffyTree {
        engine,
        host,
        default_style,
        default_cache_invariance,
        override_styles,
        deferred_calc_styles: HashMap::new(),
        inline_wrap_stack: Vec::new(),
        calc_table: CalcTable::default(),
        hoisted_children: HashMap::new(),
        in_inline_flex_parent: false,
    };
    tree.ensure_deferred_calc(root);
    taffy::compute_root_layout(&mut tree, root, available_space);
    if use_rounding {
        round_layout_with_skip(&mut tree, root, 0.0, 0.0, &mut |t, nid, cx, cy| {
            t.host.can_skip_round_subtree(nid, cx, cy)
        });
    } else {
        let mut visited = HashSet::new();
        copy_unrounded_subtree(&mut tree, root, &mut visited);
    }
}

fn collect_engine_overrides<H: TaffyLayoutHost>(
    host: &H,
    root: NodeId,
) -> HashMap<NodeId, CachedTaffyStyle> {
    if let Some(ids) = host.override_node_ids() {
        let mut overrides = HashMap::with_capacity(ids.len());
        for &nid in ids {
            if let Some(ov) = host.layout_style_override(nid) {
                overrides.insert(nid, *CachedTaffyStyle::from_layout(ov));
            }
        }
        return overrides;
    }
    let mut overrides = HashMap::new();
    let mut visited = HashSet::new();
    let mut stack = vec![root];
    while let Some(nid) = stack.pop() {
        if !visited.insert(nid) {
            continue;
        }
        if let Some(ov) = host.layout_style_override(nid) {
            overrides.insert(nid, *CachedTaffyStyle::from_layout(ov));
        }
        stack.extend_from_slice(host.layout_children(nid));
    }
    overrides
}

fn copy_unrounded_subtree<H: TaffyLayoutHost>(
    tree: &mut EngineTaffyTree<'_, H>,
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
        copy_unrounded_subtree(tree, child, visited);
    }
    if let Some(hoisted) = tree
        .host
        .persisted_hoisted_children(node_id)
        .map(<[NodeId]>::to_vec)
    {
        for child in hoisted {
            copy_unrounded_subtree(tree, child, visited);
        }
    } else if let Some(hoisted) = tree.hoisted_children.get(&node_id).cloned() {
        for child in hoisted {
            copy_unrounded_subtree(tree, child, visited);
        }
    }
}

struct EngineTaffyTree<'a, H: TaffyLayoutHost> {
    engine: &'a CssEngine,
    host: &'a mut H,
    default_style: Style<NeutralIdent>,
    default_cache_invariance: CacheInvariance,
    override_styles: HashMap<NodeId, CachedTaffyStyle>,
    deferred_calc_styles: HashMap<NodeId, CachedTaffyStyle>,
    inline_wrap_stack: Vec<(NodeId, Style<NeutralIdent>)>,
    calc_table: CalcTable,
    hoisted_children: HashMap<NodeId, Vec<NodeId>>,
    in_inline_flex_parent: bool,
}

impl<H: TaffyLayoutHost> EngineTaffyTree<'_, H> {
    #[inline]
    fn inline_wrap_style(&self, node: NodeId) -> Option<&Style<NeutralIdent>> {
        if self.inline_wrap_stack.is_empty() {
            return None;
        }
        self.inline_wrap_stack
            .iter()
            .rev()
            .find(|(wid, _)| *wid == node)
            .map(|(_, st)| st)
    }

    #[inline]
    fn lookup_cached(&self, node: NodeId) -> Option<&CachedTaffyStyle> {
        if !self.override_styles.is_empty()
            && let Some(ov) = self.override_styles.get(&node)
        {
            return Some(ov);
        }
        if !self.deferred_calc_styles.is_empty()
            && let Some(dc) = self.deferred_calc_styles.get(&node)
        {
            return Some(dc);
        }
        self.host
            .css_node_for_layout(node)
            .and_then(|cid| self.engine.computed_style_borrowed(cid))
            .map(|comp| comp.taffy_cache.get_or_init(&comp.layout))
    }

    #[inline]
    fn style_for(&self, node: NodeId) -> &Style<NeutralIdent> {
        if let Some(st) = self.inline_wrap_style(node) {
            return st;
        }
        self.lookup_cached(node)
            .map_or(&self.default_style, |c| &c.style)
    }

    #[inline]
    fn cache_invariance_for(&self, node: NodeId) -> CacheInvariance {
        if let Some(st) = self.inline_wrap_style(node) {
            return style_cache_invariance_override(st);
        }
        self.lookup_cached(node)
            .map_or(self.default_cache_invariance, |c| c.cache_invariance)
    }

    #[inline]
    fn is_inline_node(&self, node: NodeId) -> bool {
        if !self.override_styles.is_empty()
            && let Some(ov) = self.override_styles.get(&node)
        {
            return ov.is_inline;
        }
        if let Some(comp) = self
            .host
            .css_node_for_layout(node)
            .and_then(|cid| self.engine.computed_style_borrowed(cid))
        {
            return is_inline_display(comp.layout.display);
        }
        true
    }

    fn ensure_deferred_calc(&mut self, nid: NodeId) {
        if !self.override_styles.is_empty() && self.override_styles.contains_key(&nid) {
            return;
        }
        let Some(comp) = self
            .host
            .css_node_for_layout(nid)
            .and_then(|cid| self.engine.computed_style_borrowed(cid))
        else {
            return;
        };
        if !comp.has_deferred_calc || self.deferred_calc_styles.contains_key(&nid) {
            return;
        }
        let mut st = layout_style_to_taffy(&comp.layout);
        apply_deferred_calcs(comp, &mut st, &mut self.calc_table);
        self.deferred_calc_styles
            .insert(nid, CachedTaffyStyle::from_taffy(st, comp.layout.display));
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
            tree.ensure_deferred_calc(id);
            let child_len = tree.host.layout_children(id).len();
            for i in 0..child_len {
                let cid = tree.host.layout_children(id)[i];
                tree.ensure_deferred_calc(cid);
            }
            let prev_inline_flex = tree.in_inline_flex_parent;
            tree.in_inline_flex_parent = false;
            let mut output = compute_engine_node_layout(tree, id, inputs, block_ctx);
            if inputs.run_mode == RunMode::PerformLayout {
                let mut hoisted: smallvec::SmallVec<[NodeId; 8]> = smallvec::SmallVec::new();
                if let Some(p) = tree.host.persisted_hoisted_children(id) {
                    hoisted.extend_from_slice(p);
                }
                if let Some(h) = tree.hoisted_children.get(&id) {
                    hoisted.extend_from_slice(h);
                }
                for oof_id in hoisted {
                    tree.ensure_deferred_calc(oof_id);
                }
                for cand in &output.oof_candidates {
                    tree.ensure_deferred_calc(cand.node);
                }
                taffy::compute_oof_layout(tree, id, &mut output);
            }
            tree.in_inline_flex_parent = prev_inline_flex;
            output
        })
    }

    fn all_in_flow_children_inline(&self, id: NodeId) -> bool {
        let children = self.host.layout_children(id);
        let mut count = 0usize;
        for &cid in children {
            let cs = self.style_for(cid);
            if CoreStyle::box_generation_mode(cs) == BoxGenerationMode::None
                || cs.position.is_out_of_flow()
            {
                continue;
            }
            if !self.is_inline_node(cid) {
                return false;
            }
            count += 1;
        }
        count > 0
    }
}

fn compute_inline_container_as_flex<H: TaffyLayoutHost>(
    tree: &mut EngineTaffyTree<'_, H>,
    id: NodeId,
    mut inline_wrap: Style<NeutralIdent>,
    inputs: LayoutInput,
) -> LayoutOutput {
    inline_wrap.display = Display::Flex;
    inline_wrap.flex_direction = FlexDirection::Row;
    inline_wrap.flex_wrap = FlexWrap::Wrap;
    inline_wrap.align_items = AlignItems::FLEX_START;
    tree.inline_wrap_stack.push((id, inline_wrap));
    let prev_flag = tree.in_inline_flex_parent;
    tree.in_inline_flex_parent = true;
    let out = taffy::compute_flexbox_layout(tree, id, inputs);
    tree.in_inline_flex_parent = prev_flag;
    tree.inline_wrap_stack.pop();
    out
}

fn compute_engine_node_layout<H: TaffyLayoutHost>(
    tree: &mut EngineTaffyTree<'_, H>,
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
        return taffy::compute_hidden_layout(tree, id);
    }
    match (display, has_in_flow_child) {
        (Display::None, _) => taffy::compute_hidden_layout(tree, id),
        (Display::Block | Display::FlowRoot, true) if tree.all_in_flow_children_inline(id) => {
            let st = tree.style_for(id).clone();
            compute_inline_container_as_flex(tree, id, st, inputs)
        }
        (Display::Block, true) => taffy::compute_block_layout(tree, id, inputs, block_ctx),
        (Display::FlowRoot, true) => taffy::compute_block_layout(tree, id, inputs, None),
        (Display::Flex, true) => taffy::compute_flexbox_layout(tree, id, inputs),
        (Display::Grid, true) => taffy::compute_grid_layout(tree, id, inputs),
        (_, false) => {
            let css_id = tree.host.css_node_for_layout(id);
            let st_ref = resolve_engine_style_ref(
                StyleRefSources {
                    inline_wrap_stack: &tree.inline_wrap_stack,
                    override_styles: &tree.override_styles,
                    deferred_calc_styles: &tree.deferred_calc_styles,
                    engine: tree.engine,
                    default_style: &tree.default_style,
                },
                id,
                css_id,
            );
            let run_mode = inputs.run_mode;
            let mut leaf_out = taffy::compute_leaf_layout(
                inputs,
                st_ref,
                |val, basis| tree.calc_table.resolve(val, basis),
                |k, a| tree.host.measure_leaf(id, k, a, run_mode),
            );
            if child_count > 0 && run_mode == RunMode::PerformLayout {
                let borders = [
                    resolve_lp_or_zero(st_ref.border.left, inputs.parent_size.width, |v, b| {
                        tree.calc_table.resolve(v, b)
                    }),
                    resolve_lp_or_zero(st_ref.border.right, inputs.parent_size.width, |v, b| {
                        tree.calc_table.resolve(v, b)
                    }),
                    resolve_lp_or_zero(st_ref.border.top, inputs.parent_size.width, |v, b| {
                        tree.calc_table.resolve(v, b)
                    }),
                    resolve_lp_or_zero(st_ref.border.bottom, inputs.parent_size.width, |v, b| {
                        tree.calc_table.resolve(v, b)
                    }),
                ];
                populate_engine_leaf_oof(tree, id, borders, &mut leaf_out);
            }
            leaf_out
        }
    }
}

struct StyleRefSources<'a> {
    inline_wrap_stack: &'a [(NodeId, Style<NeutralIdent>)],
    override_styles: &'a HashMap<NodeId, CachedTaffyStyle>,
    deferred_calc_styles: &'a HashMap<NodeId, CachedTaffyStyle>,
    engine: &'a CssEngine,
    default_style: &'a Style<NeutralIdent>,
}

fn resolve_engine_style_ref<'a>(
    src: StyleRefSources<'a>,
    id: NodeId,
    css_id: Option<crate::CssNodeId>,
) -> &'a Style<NeutralIdent> {
    if let Some((_, st)) = src
        .inline_wrap_stack
        .iter()
        .rev()
        .find(|(wid, _)| *wid == id)
    {
        return st;
    }
    if let Some(ov) = src.override_styles.get(&id) {
        return &ov.style;
    }
    if let Some(dc) = src.deferred_calc_styles.get(&id) {
        return &dc.style;
    }
    css_id
        .and_then(|cid| src.engine.computed_style_borrowed(cid))
        .map_or(src.default_style, |comp| {
            &comp.taffy_cache.get_or_init(&comp.layout).style
        })
}

fn populate_engine_leaf_oof<H: TaffyLayoutHost>(
    tree: &mut EngineTaffyTree<'_, H>,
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
