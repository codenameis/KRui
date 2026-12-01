//! Parent-size-invariant Taffy cache key normalization and zero-clone Stylo queries.

use crate::hybrid_iter::OverrideStyle;
use crate::taffy_conv::TaffyBridgeTree;
use crate::{StyloNodeId, StyloStyleEngine, TaffyLayoutHost};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use style::Atom;
use stylo_taffy::{StyleFlags, TaffyStyloStyle};
use taffy::{
    AvailableSpace, BoxGenerationMode, CoreStyle, Display, ExpandedDimension,
    ExpandedLengthPercentage, ExpandedLengthPercentageAuto, FlexboxContainerStyle,
    FlexboxItemStyle, Layout, LayoutInput, LengthPercentage, LengthPercentageAuto, NodeId,
    RoundTree, SizingMode, Style, TraversePartialTree,
};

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

fn core_style_cache_invariance<S>(style: &S, display: Display) -> (bool, bool)
where
    S: CoreStyle + FlexboxContainerStyle + FlexboxItemStyle,
{
    if matches!(display, Display::Grid | Display::None)
        || style.box_generation_mode() == BoxGenerationMode::None
        || style.position().is_out_of_flow()
    {
        return (false, false);
    }
    let sz = style.size();
    let min_sz = style.min_size();
    let max_sz = style.max_size();
    let m = style.margin();
    let p = style.padding();
    let b = style.border();
    let ins = style.inset();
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
pub(crate) fn style_cache_invariance_override(ov: &OverrideStyle) -> (bool, bool) {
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

pub(crate) fn collect_override_styles(
    host: &impl TaffyLayoutHost,
    root: NodeId,
) -> HashMap<NodeId, Rc<Style<Atom>>> {
    if let Some(ids) = host.override_node_ids() {
        let mut overrides = HashMap::with_capacity(ids.len());
        for &node in ids {
            if let Some(layout_style) = host.layout_style_override(node) {
                overrides.insert(
                    node,
                    Rc::new(crate::layout_to_taffy::layout_style_to_taffy(layout_style)),
                );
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
            overrides.insert(
                node,
                Rc::new(crate::layout_to_taffy::layout_style_to_taffy(layout_style)),
            );
        }
        stack.extend_from_slice(host.layout_children(node));
    }
    overrides
}

impl StyloStyleEngine {
    /// Checks `position` and `box_generation_mode` without cloning `StyloArc<ComputedValues>`.
    pub(crate) fn is_node_out_of_flow(&self, id: StyloNodeId) -> bool {
        let Some(idx) = self.dom.resolve_live(id) else {
            return false;
        };
        let slot = &self.dom.slots[idx as usize];
        if slot.is_text || !slot.has_style_data.load(Ordering::Relaxed) {
            return false;
        }
        let borrowed = slot.style_data.borrow();
        let Some(cv) = borrowed.styles.get_primary() else {
            return false;
        };
        let s = TaffyStyloStyle::new(&**cv, StyleFlags::empty());
        s.position().is_out_of_flow() && s.box_generation_mode() != BoxGenerationMode::None
    }

    /// Returns `(parent_size_independent, has_fixed_px_width)` without cloning `StyloArc<ComputedValues>`.
    pub(crate) fn node_cache_invariance(&self, id: StyloNodeId) -> (bool, bool) {
        let Some(idx) = self.dom.resolve_live(id) else {
            return (false, false);
        };
        let slot = &self.dom.slots[idx as usize];
        if slot.is_text {
            return (true, false);
        }
        if !slot.has_style_data.load(Ordering::Relaxed) {
            return (false, false);
        }
        let borrowed = slot.style_data.borrow();
        let Some(cv) = borrowed.styles.get_primary() else {
            return (false, false);
        };
        let s = TaffyStyloStyle::new(&**cv, StyleFlags::empty());
        let display = stylo_taffy::convert::display(s.effective_display());
        core_style_cache_invariance(&s, display)
    }
}

pub(crate) fn resolve_calc_safe(val: *const (), parent_size: f32) -> f32 {
    if val.is_null() {
        0.0
    } else {
        stylo_taffy::convert::resolve_calc_value(val, parent_size)
    }
}

pub(crate) fn resolve_lp_or_zero(lp: LengthPercentage, basis: Option<f32>) -> f32 {
    match lp.expand() {
        ExpandedLengthPercentage::Length(v) => v,
        ExpandedLengthPercentage::Percent(p) => basis.map_or(0.0, |b| b * p),
        ExpandedLengthPercentage::Calc(ptr) => basis.map_or(0.0, |b| resolve_calc_safe(ptr, b)),
    }
}

fn compute_rounded_layout(unrounded: &Layout, parent_x: f32, parent_y: f32) -> (Layout, f32, f32) {
    let mut layout = *unrounded;
    let cum_x = parent_x + unrounded.location.x;
    let cum_y = parent_y + unrounded.location.y;
    let r_px = parent_x.round();
    let r_py = parent_y.round();
    let r_cx = cum_x.round();
    let r_cy = cum_y.round();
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

/// Incrementally rounds `node_id` matching Taffy 0.15 pixel rounding while skipping clean cached subtrees.
pub(crate) fn round_layout_with_skip<H: TaffyLayoutHost>(
    tree: &mut TaffyBridgeTree<'_, H>,
    node_id: NodeId,
    parent_x: f32,
    parent_y: f32,
) {
    if tree
        .host
        .can_skip_round_subtree(node_id, parent_x, parent_y)
    {
        return;
    }
    let unrounded = *tree.host.unrounded_layout(node_id);
    let (rounded, cum_x, cum_y) = compute_rounded_layout(&unrounded, parent_x, parent_y);
    tree.host.set_final_layout(node_id, &rounded);
    let child_count = tree.child_count(node_id);
    for idx in 0..child_count {
        let child = tree.get_child_id(node_id, idx);
        if !tree.is_out_of_flow(child) {
            round_layout_with_skip(tree, child, cum_x, cum_y);
        }
    }
    let hoisted_count = tree.hoisted_child_count(node_id);
    for idx in 0..hoisted_count {
        let child = tree.get_hoisted_child_id(node_id, idx);
        round_layout_with_skip(tree, child, cum_x, cum_y);
    }
}
