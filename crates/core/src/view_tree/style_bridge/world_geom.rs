//! Layer-1 pure world-space transform, AABB, clip intersection, shadow padding, and scroll-bound helpers.

use super::clip_shape::{
    compute_padding_box_clip, intersect_clip_states, transform_rect_aabb, ClipState,
};
use super::content_visibility::is_node_cv_skipped;
use super::semantic_visibility::is_node_semantically_hidden;
use super::stacking_env::is_top_layer_node;
use super::sticky_pos::resolve_sticky_world_rect;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::{Affine2, DisplayMode, PositionMode};

fn collect_ancestor_chain(inner: &ViewTreeInner, node_id: NodeId) -> Vec<NodeId> {
    let mut chain = Vec::with_capacity(8);
    let mut cur = Some(node_id);
    while let Some(cid) = cur {
        let Some(n) = inner.node(cid) else {
            break;
        };
        chain.push(cid);
        cur = n.parent;
    }
    chain.reverse();
    chain
}

pub(crate) fn effective_node_world_matrix_rect_and_clip_state(
    inner: &ViewTreeInner,
    node_id: NodeId,
) -> (Affine2, LayoutRect, ClipState) {
    let chain = collect_ancestor_chain(inner, node_id);
    let (mut scroll_offset_x, mut scroll_offset_y) = (0.0, 0.0);
    let mut accum_affine = Affine2::IDENTITY;
    let mut current_rect = LayoutRect::default();
    let mut clip_state = ClipState::NONE;
    let mut current_node_clip = ClipState::NONE;

    for cid in chain {
        let Some(n) = inner.node(cid) else {
            break;
        };
        if n.style.layout.display == DisplayMode::Contents {
            continue;
        }
        if n.style.layout.position == PositionMode::Fixed {
            scroll_offset_x = 0.0;
            scroll_offset_y = 0.0;
            clip_state = ClipState::NONE;
        } else if is_top_layer_node(inner, cid) {
            clip_state = ClipState::NONE;
        }
        current_node_clip = clip_state;
        let eff_paint = inner.active_transition_paint(cid, n.style.paint);
        let mut rect = n.world_rect;
        rect.x -= scroll_offset_x;
        rect.y -= scroll_offset_y;
        let (rect, sticky_d) =
            resolve_sticky_world_rect(inner, cid, (scroll_offset_x, scroll_offset_y), rect);
        scroll_offset_x -= sticky_d.0;
        scroll_offset_y -= sticky_d.1;
        accum_affine = accum_affine
            * eff_paint.effective_affine_for_rect(rect.x, rect.y, rect.width, rect.height);
        current_rect = rect;

        let is_scroll = n.style.layout.is_scroll_container();
        if n.style.layout.clips_overflow() {
            let (pad_rect, pad_radii) = compute_padding_box_clip(rect, &eff_paint, &n.style.layout);
            let transformed_clip = transform_rect_aabb(accum_affine, pad_rect);
            clip_state = intersect_clip_states(clip_state, transformed_clip, pad_radii);
        }
        if is_scroll {
            if let Some(sc) = inner.scroll(cid) {
                scroll_offset_x += sc.scroll_x;
                scroll_offset_y += sc.scroll_y;
            }
        }
    }

    (accum_affine, current_rect, current_node_clip)
}

/// Computes the cumulative `Affine2` world transform matrix, un-transformed scrolled `world_rect`,
/// and inherited `clip: Option<LayoutRect>` for `node_id`.
pub(crate) fn effective_node_world_matrix_rect_and_clip(
    inner: &ViewTreeInner,
    node_id: NodeId,
) -> (Affine2, LayoutRect, Option<LayoutRect>) {
    let (aff, rect, cs) = effective_node_world_matrix_rect_and_clip_state(inner, node_id);
    (aff, rect, cs.rect)
}

pub(crate) fn effective_node_world_matrix_and_rect(
    inner: &ViewTreeInner,
    node_id: NodeId,
) -> (Affine2, LayoutRect) {
    let (aff, rect, _) = effective_node_world_matrix_rect_and_clip(inner, node_id);
    (aff, rect)
}

pub(crate) fn compute_max_scroll_y(inner: &ViewTreeInner, nid: NodeId) -> f32 {
    let Some(container) = inner.node(nid) else {
        return 0.0;
    };
    let top = container.world_rect.y;
    let vh = container.world_rect.height;
    if vh <= 0.0 {
        return 0.0;
    }
    let edges = container.style.layout.effective_border_edges();
    let trail_y = container.style.layout.padding.bottom.max(0.0) + edges.bottom.max(0.0);
    let mut max_bottom = top + vh;
    let mut stack = container.children.clone();
    while let Some(cid) = stack.pop() {
        let Some(ch) = inner.node(cid) else {
            continue;
        };
        if ch.is_anchor()
            || ch.style.layout.display == DisplayMode::None
            || ch.style.layout.position == PositionMode::Fixed
            || is_node_semantically_hidden(inner, cid)
        {
            continue;
        }
        let child_mb = if ch.parent == Some(nid) {
            ch.style.layout.margin.bottom.max(0.0)
        } else {
            0.0
        };
        max_bottom = max_bottom.max(ch.world_rect.y + ch.world_rect.height + child_mb + trail_y);
        if !ch.style.layout.clips_overflow() && !is_node_cv_skipped(inner, cid) {
            stack.extend_from_slice(&ch.children);
        }
    }
    (max_bottom - (top + vh)).max(0.0)
}

pub(crate) fn compute_max_scroll_x(inner: &ViewTreeInner, nid: NodeId) -> f32 {
    let Some(container) = inner.node(nid) else {
        return 0.0;
    };
    let left = container.world_rect.x;
    let vw = container.world_rect.width;
    if vw <= 0.0 {
        return 0.0;
    }
    let edges = container.style.layout.effective_border_edges();
    let trail_x = container.style.layout.padding.right.max(0.0) + edges.right.max(0.0);
    let mut max_right = left + vw;
    let mut stack = container.children.clone();
    while let Some(cid) = stack.pop() {
        let Some(ch) = inner.node(cid) else {
            continue;
        };
        if ch.is_anchor()
            || ch.style.layout.display == DisplayMode::None
            || ch.style.layout.position == PositionMode::Fixed
            || is_node_semantically_hidden(inner, cid)
        {
            continue;
        }
        let child_mr = if ch.parent == Some(nid) {
            ch.style.layout.margin.right.max(0.0)
        } else {
            0.0
        };
        max_right = max_right.max(ch.world_rect.x + ch.world_rect.width + child_mr + trail_x);
        if !ch.style.layout.clips_overflow() && !is_node_cv_skipped(inner, cid) {
            stack.extend_from_slice(&ch.children);
        }
    }
    (max_right - (left + vw)).max(0.0)
}
