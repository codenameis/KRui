//! Pure-Rust Taffy 0.15 layout tree adapter over `CssEngine` computed styles and `TaffyLayoutHost`.

use crate::calc_expr::{CssDimValue, DeferredCalc};
use crate::computed_style::ComputedNodeStyle;
use crate::layout_to_taffy::layout_style_to_taffy;
use crate::taffy_host::{
    normalize_cache_input, resolve_lp_or_zero, round_layout_with_skip,
    style_cache_invariance_override, HostChildIter, NeutralIdent, TaffyLayoutHost,
};
use crate::CssEngine;
use krui_style::DisplayMode;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use taffy::{
    AlignItems, AvailableSpace, AxisStaticEdge, AxisStaticPosition, BlockContext,
    BoxGenerationMode, CacheTree, CoreStyle, Dimension as TaffyDim, Display, FlexDirection,
    FlexWrap, Layout, LayoutBlockContainer, LayoutContainingBlock, LayoutFlexboxContainer,
    LayoutGridContainer, LayoutInput, LayoutOutput, LayoutPartialTree, LengthPercentage,
    LengthPercentageAuto, NodeId, OofCandidate, OofPositioningArea, Point, Rect, RoundTree,
    RunMode, Size, Style, TraversePartialTree, TraverseTree,
};

#[derive(Default)]
struct CalcTable {
    entries: Vec<DeferredCalc>,
}

impl CalcTable {
    fn alloc(&mut self, expr: DeferredCalc) -> *const () {
        let idx = self.entries.len();
        self.entries.push(expr);
        ((idx + 1) << 3) as *const ()
    }

    fn resolve(&self, val: *const (), basis: f32) -> f32 {
        let raw = val as usize;
        if raw < 8 || (raw & 7) != 0 {
            return 0.0;
        }
        let idx = (raw >> 3) - 1;
        self.entries.get(idx).map_or(0.0, |e| e.eval(basis))
    }
}

#[derive(Debug)]
pub(crate) struct CachedTaffyStyle {
    pub(crate) style: Style<NeutralIdent>,
    pub(crate) no_shrink: Option<Style<NeutralIdent>>,
    pub(crate) cache_invariance: (bool, bool),
    pub(crate) is_inline: bool,
}

impl CachedTaffyStyle {
    fn from_taffy(style: Style<NeutralIdent>, display: DisplayMode) -> Self {
        let no_shrink = (style.flex_shrink != 0.0).then(|| {
            let mut ns = style.clone();
            ns.flex_shrink = 0.0;
            ns
        });
        let cache_invariance = style_cache_invariance_override(&style);
        Self {
            style,
            no_shrink,
            cache_invariance,
            is_inline: is_inline_display(display),
        }
    }

    fn from_layout(layout: &krui_style::LayoutStyle) -> Box<Self> {
        Box::new(Self::from_taffy(
            layout_style_to_taffy(layout),
            layout.display,
        ))
    }
}

#[inline]
fn is_inline_display(dm: DisplayMode) -> bool {
    matches!(
        dm,
        DisplayMode::Inline
            | DisplayMode::InlineBlock
            | DisplayMode::InlineFlex
            | DisplayMode::InlineGrid
    )
}

#[derive(Default)]
pub(crate) struct TaffyStyleSlot(OnceCell<Box<CachedTaffyStyle>>);

impl Clone for TaffyStyleSlot {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl PartialEq for TaffyStyleSlot {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for TaffyStyleSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TaffyStyleSlot(..)")
    }
}

impl TaffyStyleSlot {
    #[inline]
    pub(crate) fn get_or_init(&self, layout: &krui_style::LayoutStyle) -> &CachedTaffyStyle {
        self.0
            .get_or_init(|| CachedTaffyStyle::from_layout(layout))
            .as_ref()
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
        copy_unrounded_subtree(&mut tree, root);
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

fn apply_deferred_calcs(
    comp: &ComputedNodeStyle,
    style: &mut Style<NeutralIdent>,
    calc_table: &mut CalcTable,
) {
    let to_dim = |d: &CssDimValue, cur: TaffyDim, tbl: &mut CalcTable| match d {
        CssDimValue::Calc(expr) => TaffyDim::calc(tbl.alloc(expr.clone())),
        _ => cur,
    };
    let to_lpa = |d: &CssDimValue, cur: LengthPercentageAuto, tbl: &mut CalcTable| match d {
        CssDimValue::Calc(expr) => LengthPercentageAuto::calc(tbl.alloc(expr.clone())),
        _ => cur,
    };
    let to_lp = |d: &CssDimValue, cur: LengthPercentage, tbl: &mut CalcTable| match d {
        CssDimValue::Calc(expr) => LengthPercentage::calc(tbl.alloc(expr.clone())),
        _ => cur,
    };
    let def = &comp.deferred;
    style.size.width = to_dim(&def.width, style.size.width, calc_table);
    style.size.height = to_dim(&def.height, style.size.height, calc_table);
    style.min_size.width = to_lpa(&def.min_width, style.min_size.width, calc_table);
    style.min_size.height = to_lpa(&def.min_height, style.min_size.height, calc_table);
    style.max_size.width = to_lpa(&def.max_width, style.max_size.width, calc_table);
    style.max_size.height = to_lpa(&def.max_height, style.max_size.height, calc_table);
    style.flex_basis = to_dim(&def.flex_basis, style.flex_basis, calc_table);
    style.inset = Rect {
        top: to_lpa(&def.inset[0], style.inset.top, calc_table),
        right: to_lpa(&def.inset[1], style.inset.right, calc_table),
        bottom: to_lpa(&def.inset[2], style.inset.bottom, calc_table),
        left: to_lpa(&def.inset[3], style.inset.left, calc_table),
    };
    style.margin = Rect {
        top: to_lpa(&def.margin[0], style.margin.top, calc_table),
        right: to_lpa(&def.margin[1], style.margin.right, calc_table),
        bottom: to_lpa(&def.margin[2], style.margin.bottom, calc_table),
        left: to_lpa(&def.margin[3], style.margin.left, calc_table),
    };
    style.padding = Rect {
        top: to_lp(&def.padding[0], style.padding.top, calc_table),
        right: to_lp(&def.padding[1], style.padding.right, calc_table),
        bottom: to_lp(&def.padding[2], style.padding.bottom, calc_table),
        left: to_lp(&def.padding[3], style.padding.left, calc_table),
    };
}

fn copy_unrounded_subtree<H: TaffyLayoutHost>(tree: &mut EngineTaffyTree<'_, H>, node_id: NodeId) {
    let layout = *tree.host.unrounded_layout(node_id);
    tree.host.set_final_layout(node_id, &layout);
    let children: Vec<NodeId> = tree.host.layout_children(node_id).to_vec();
    for child in children {
        copy_unrounded_subtree(tree, child);
    }
    if let Some(hoisted) = tree.hoisted_children.get(&node_id).cloned() {
        for child in hoisted {
            copy_unrounded_subtree(tree, child);
        }
    }
}

struct EngineTaffyTree<'a, H: TaffyLayoutHost> {
    engine: &'a CssEngine,
    host: &'a mut H,
    default_style: Style<NeutralIdent>,
    default_cache_invariance: (bool, bool),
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
        if !self.override_styles.is_empty() {
            if let Some(ov) = self.override_styles.get(&node) {
                return Some(ov);
            }
        }
        if !self.deferred_calc_styles.is_empty() {
            if let Some(dc) = self.deferred_calc_styles.get(&node) {
                return Some(dc);
            }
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
    fn cache_invariance_for(&self, node: NodeId) -> (bool, bool) {
        if let Some(st) = self.inline_wrap_style(node) {
            return style_cache_invariance_override(st);
        }
        self.lookup_cached(node)
            .map_or(self.default_cache_invariance, |c| c.cache_invariance)
    }

    #[inline]
    fn is_inline_node(&self, node: NodeId) -> bool {
        if !self.override_styles.is_empty() {
            if let Some(ov) = self.override_styles.get(&node) {
                return ov.is_inline;
            }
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
    let st = tree.style_for(id).clone();
    if CoreStyle::box_generation_mode(&st) == BoxGenerationMode::None {
        return taffy::compute_hidden_layout(tree, id);
    }
    match (st.display, has_in_flow_child) {
        (Display::None, _) => taffy::compute_hidden_layout(tree, id),
        (Display::Block | Display::FlowRoot, true) if tree.all_in_flow_children_inline(id) => {
            compute_inline_container_as_flex(tree, id, st, inputs)
        }
        (Display::Block, true) => taffy::compute_block_layout(tree, id, inputs, block_ctx),
        (Display::FlowRoot, true) => taffy::compute_block_layout(tree, id, inputs, None),
        (Display::Flex, true) => taffy::compute_flexbox_layout(tree, id, inputs),
        (Display::Grid, true) => taffy::compute_grid_layout(tree, id, inputs),
        (_, false) => {
            let run_mode = inputs.run_mode;
            let mut leaf_out = taffy::compute_leaf_layout(
                inputs,
                &st,
                |val, basis| tree.calc_table.resolve(val, basis),
                |k, a| tree.host.measure_leaf(id, k, a, run_mode),
            );
            if child_count > 0 && run_mode == RunMode::PerformLayout {
                populate_engine_leaf_oof(tree, id, &st, inputs.parent_size, &mut leaf_out);
            }
            leaf_out
        }
    }
}

fn populate_engine_leaf_oof<H: TaffyLayoutHost>(
    tree: &mut EngineTaffyTree<'_, H>,
    id: NodeId,
    style: &Style<NeutralIdent>,
    parent_size: Size<Option<f32>>,
    output: &mut LayoutOutput,
) {
    let pw = parent_size.width;
    let bl = resolve_lp_or_zero(style.border.left, pw, |v, b| tree.calc_table.resolve(v, b));
    let br = resolve_lp_or_zero(style.border.right, pw, |v, b| tree.calc_table.resolve(v, b));
    let bt = resolve_lp_or_zero(style.border.top, pw, |v, b| tree.calc_table.resolve(v, b));
    let bb = resolve_lp_or_zero(style.border.bottom, pw, |v, b| {
        tree.calc_table.resolve(v, b)
    });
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

impl<H: TaffyLayoutHost> TraversePartialTree for EngineTaffyTree<'_, H> {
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

impl<H: TaffyLayoutHost> TraverseTree for EngineTaffyTree<'_, H> {}

impl<H: TaffyLayoutHost> CacheTree for EngineTaffyTree<'_, H> {
    fn cache_get(&mut self, node_id: NodeId, input: &LayoutInput) -> Option<LayoutOutput> {
        self.ensure_deferred_calc(node_id);
        let norm = normalize_cache_input(self.cache_invariance_for(node_id), input);
        self.host.layout_cache_mut(node_id).get(&norm)
    }

    fn cache_store(&mut self, node_id: NodeId, input: &LayoutInput, layout_output: LayoutOutput) {
        self.ensure_deferred_calc(node_id);
        let norm = normalize_cache_input(self.cache_invariance_for(node_id), input);
        self.host
            .layout_cache_mut(node_id)
            .store(&norm, layout_output);
    }

    fn cache_clear(&mut self, node_id: NodeId) {
        self.host.layout_cache_mut(node_id).clear();
    }
}

impl<H: TaffyLayoutHost> LayoutPartialTree for EngineTaffyTree<'_, H> {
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

    fn resolve_calc_value(&self, val: *const (), basis: f32) -> f32 {
        self.calc_table.resolve(val, basis)
    }

    fn compute_child_layout(&mut self, node_id: NodeId, inputs: LayoutInput) -> LayoutOutput {
        self.run_child_layout(node_id, inputs, None)
    }
}

impl<H: TaffyLayoutHost> LayoutContainingBlock for EngineTaffyTree<'_, H> {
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

impl<H: TaffyLayoutHost> LayoutBlockContainer for EngineTaffyTree<'_, H> {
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

impl<H: TaffyLayoutHost> LayoutFlexboxContainer for EngineTaffyTree<'_, H> {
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
        if self.in_inline_flex_parent {
            if let Some(st) = self.inline_wrap_style(child_node_id) {
                return st;
            }
            return self
                .lookup_cached(child_node_id)
                .map_or(&self.default_style, |c| {
                    c.no_shrink.as_ref().unwrap_or(&c.style)
                });
        }
        self.style_for(child_node_id)
    }
}

impl<H: TaffyLayoutHost> LayoutGridContainer for EngineTaffyTree<'_, H> {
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

impl<H: TaffyLayoutHost> RoundTree for EngineTaffyTree<'_, H> {
    fn get_unrounded_layout(&self, node_id: NodeId) -> Layout {
        *self.host.unrounded_layout(node_id)
    }

    fn set_final_layout(&mut self, node_id: NodeId, layout: &Layout) {
        self.host.set_final_layout(node_id, layout);
    }

    fn is_out_of_flow(&self, node_id: NodeId) -> bool {
        let st = self.style_for(node_id);
        st.position.is_out_of_flow()
            && CoreStyle::box_generation_mode(st) != BoxGenerationMode::None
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
