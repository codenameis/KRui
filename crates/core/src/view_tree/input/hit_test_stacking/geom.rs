//! Pure clip-bounds, visual-bounds culling, and self-behavior hit-testing helpers.

use crate::view_tree::clip_path_resolve::{point_in_resolved_clip_path, resolve_clip_path};
use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::hit_test::NodePaintGeom;
use crate::view_tree::hit_test_geom::point_inside_node_clip_pad;
use crate::view_tree::node::ElementNode;
use crate::view_tree::pointer_vars::is_pseudo_node;
use crate::view_tree::style_bridge::semantic_visibility::is_node_semantically_hidden;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_style::{Affine2, DisplayMode, OverflowMode, PositionMode};

#[derive(Clone, Copy)]
pub(super) struct ScHitSelfBehavior {
    pub(super) is_scroll: bool,
    pub(super) is_shielding: bool,
}

pub(super) fn compute_sc_in_child_clip(
    pt: (f32, f32),
    n: &ElementNode,
    geom: NodePaintGeom<'_>,
    is_scroll: bool,
) -> bool {
    let clips_self = is_scroll
        || n.style.layout.effective_overflow_y() == OverflowMode::Hidden
        || n.style.layout.effective_overflow_x() == OverflowMode::Hidden;
    point_inside_node_clip_pad(
        pt,
        clips_self,
        geom.world_rect,
        geom.eff_paint,
        &n.style.layout,
        geom.eff_transform,
    ) && geom.eff_paint.clip_path.is_none_or(|cp| {
        point_in_resolved_clip_path(
            pt.0,
            pt.1,
            &resolve_clip_path(cp, geom.world_rect, geom.eff_transform),
        )
    })
}

pub(super) fn node_culled_by_visual_bounds(
    inner: &ViewTreeInner,
    node_id: NodeId,
    scroll: (f32, f32),
    affine: Affine2,
    has_parent_3d: bool,
    pt: (f32, f32),
) -> bool {
    if has_parent_3d || affine != Affine2::IDENTITY {
        return false;
    }
    let Some(node) = inner.node(node_id) else {
        return false;
    };
    if !node.alive()
        || node.is_anchor()
        || node.has_fixed_or_top_layer_descendant()
        || node.has_unbounded_visual()
        || matches!(
            node.style.layout.position,
            PositionMode::Fixed | PositionMode::Sticky
        )
    {
        return false;
    }
    let b = inner.subtree_visual_bounds(node_id);
    if b.width == 0.0 && b.height == 0.0 && b.x == 0.0 && b.y == 0.0 {
        return false;
    }
    let sx = b.x - scroll.0;
    let sy = b.y - scroll.1;
    pt.0 < sx - 2.0 || pt.0 > sx + b.width + 2.0 || pt.1 < sy - 2.0 || pt.1 > sy + b.height + 2.0
}

pub(super) fn active_visible_hit_node(
    inner: &ViewTreeInner,
    node_id: NodeId,
) -> Option<&ElementNode> {
    let n = inner.node(node_id)?;
    if !n.alive()
        || n.is_anchor()
        || n.style.layout.display == DisplayMode::None
        || is_pseudo_node(inner, node_id)
        || is_node_semantically_hidden(inner, node_id)
    {
        return None;
    }
    Some(n)
}

pub(super) fn resolve_sc_scroll_and_clip(
    position: PositionMode,
    is_top_layer: bool,
    scroll: (f32, f32),
    clip: ClipState,
) -> ((f32, f32), ClipState) {
    match (position, is_top_layer) {
        (PositionMode::Fixed, _) => ((0.0, 0.0), ClipState::NONE),
        (_, true) => (scroll, ClipState::NONE),
        _ => (scroll, clip),
    }
}
