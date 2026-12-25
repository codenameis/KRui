//! Taffy 0.15 cache-key invariance normalization, incremental pixel rounding, and child iterator.

use taffy::{
    AvailableSpace, BoxGenerationMode, CheapCloneStr, CoreStyle, ExpandedDimension,
    ExpandedLengthPercentage, ExpandedLengthPercentageAuto, FlexboxContainerStyle,
    FlexboxItemStyle, Layout, LayoutInput, LengthPercentage, LengthPercentageAuto, NodeId,
    RoundTree, SizingMode, Style, TraversePartialTree,
};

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

/// Cache-key invariance flags for Taffy `LayoutInput` normalization.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CacheInvariance {
    pub(crate) parent_size_independent: bool,
    pub(crate) has_fixed_px_width: bool,
}

impl CacheInvariance {
    const NONE: Self = Self {
        parent_size_independent: false,
        has_fixed_px_width: false,
    };
}

/// Computes cache invariance flags for Taffy cache key normalization.
fn core_style_cache_invariance<S>(style: &S, display: taffy::Display) -> CacheInvariance
where
    S: CoreStyle + FlexboxContainerStyle + FlexboxItemStyle,
{
    if matches!(display, taffy::Display::Grid | taffy::Display::None)
        || style.box_generation_mode() == BoxGenerationMode::None
        || style.position().is_out_of_flow()
    {
        return CacheInvariance::NONE;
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
    if display == taffy::Display::Flex {
        let gap = FlexboxContainerStyle::gap(style);
        indep &= is_lp_fixed(gap.width) && is_lp_fixed(gap.height);
    }
    if !indep {
        return CacheInvariance::NONE;
    }
    let has_fixed_px_width =
        matches!(sz.width.expand(), ExpandedDimension::Length(v) if v.is_finite());
    CacheInvariance {
        parent_size_independent: true,
        has_fixed_px_width,
    }
}

#[inline]
pub(crate) fn style_cache_invariance_override<S: CheapCloneStr>(ov: &Style<S>) -> CacheInvariance {
    core_style_cache_invariance(ov, ov.display)
}

/// Normalizes Taffy `LayoutInput` keys for nodes whose own geometry is invariant to parent size.
#[inline]
pub(crate) fn normalize_cache_input(indep: CacheInvariance, input: &LayoutInput) -> LayoutInput {
    let mut out = *input;
    if indep.parent_size_independent {
        out.parent_size = taffy::Size::NONE;
    }
    if indep.has_fixed_px_width
        && input.sizing_mode == SizingMode::InherentSize
        && input.known_dimensions.width.is_none()
        && matches!(input.available_space.width, AvailableSpace::Definite(_))
    {
        out.available_space.width = AvailableSpace::Definite(0.0);
    }
    out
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
