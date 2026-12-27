//! World bounding box hit-testing, pointer hover/drag tracking, and layout rect propagation.

use crate::view_tree::clip_path_resolve::{point_in_resolved_clip_path, resolve_clip_path};
use crate::view_tree::clip_shape::{
    compute_padding_box_clip, intersect_clip_states, resolve_node_visibility, ClipState,
    NodeClipScope,
};
use crate::view_tree::hit_test_geom::{point_inside_clip, point_inside_rounded_rect};
use crate::view_tree::node::{is_node_text_selectable, ElementNode};
use crate::view_tree::style_bridge::clip_shape::transform_rect_aabb;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_layout::LayoutRect;
use krui_style::Affine2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HitFilter {
    Interactive,
    Hover,
    Scrollable,
    AnyVisible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointerHit {
    Matched(NodeId),
    Occluded(NodeId),
}

/// Returns `true` when screen coordinate `(x, y)` lies inside `node_id`'s transformed and clipped hit rect.
pub(crate) fn node_contains_screen_point(
    inner: &ViewTreeInner,
    node_id: NodeId,
    x: f32,
    y: f32,
) -> bool {
    super::hit_test_3d::node_contains_point_3d(inner, node_id, x, y)
}

/// Finds the topmost interactive or selectable node containing `(x, y)` in reverse paint order.
pub(crate) fn hit_test_interactive_node(inner: &ViewTreeInner, x: f32, y: f32) -> Option<NodeId> {
    hit_test_with_filter(inner, x, y, HitFilter::Interactive)
}

/// Finds the topmost interactive, selectable, or `:hover`-styled node containing `(x, y)`.
pub(crate) fn hit_test_hover_node(inner: &ViewTreeInner, x: f32, y: f32) -> Option<NodeId> {
    hit_test_with_filter(inner, x, y, HitFilter::Hover)
}

/// Finds the topmost scrollable container (`overflow: scroll` or `<ul>`) containing `(x, y)`.
pub(crate) fn hit_test_scrollable_node(inner: &ViewTreeInner, x: f32, y: f32) -> Option<NodeId> {
    hit_test_with_filter(inner, x, y, HitFilter::Scrollable)
}

/// Finds the deepest visible non-anchor node containing `(x, y)` (used as start node for scroll chaining).
pub(crate) fn hit_test_any_node(inner: &ViewTreeInner, x: f32, y: f32) -> Option<NodeId> {
    hit_test_with_filter(inner, x, y, HitFilter::AnyVisible)
}

fn hit_test_with_filter(
    inner: &ViewTreeInner,
    x: f32,
    y: f32,
    filter: HitFilter,
) -> Option<NodeId> {
    super::hit_test_stacking::hit_test_stacked_scene(inner, x, y, filter)
}

#[derive(Clone, Copy)]
pub(crate) struct HitTransformState {
    pub(crate) scroll_offset: (f32, f32),
    pub(crate) clip_bounds: Option<LayoutRect>,
    pub(crate) parent_affine: Affine2,
    pub(crate) parent_opacity: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct NodePaintGeom<'a> {
    pub(crate) world_rect: LayoutRect,
    pub(crate) eff_paint: &'a krui_style::PaintStyle,
    pub(crate) eff_transform: Affine2,
    pub(crate) clip_state: ClipState,
}

#[derive(Clone, Copy)]
pub(crate) struct HitResolveContext {
    pub(crate) point: (f32, f32),
    pub(crate) filter: HitFilter,
    pub(crate) is_scroll: bool,
    pub(crate) is_shielding: bool,
    pub(crate) child_occluded: Option<NodeId>,
}

pub(crate) fn subtree_scroll_and_clip(
    inner: &ViewTreeInner,
    n: &ElementNode,
    node_id: NodeId,
    geom: NodePaintGeom<'_>,
) -> (bool, (f32, f32), ClipState) {
    let NodePaintGeom {
        world_rect,
        eff_paint,
        eff_transform,
        clip_state,
    } = geom;
    let is_scroll = n.style.layout.is_scroll_container();
    let self_scroll = if is_scroll {
        inner
            .scroll(node_id)
            .map_or((0.0, 0.0), |s| (s.scroll_x, s.scroll_y))
    } else {
        (0.0, 0.0)
    };
    let clips = n.style.layout.clips_overflow();
    let next_clip = if clips {
        let (pad_rect, pad_radii) =
            compute_padding_box_clip(world_rect, eff_paint, &n.style.layout);
        let pad_aabb = transform_rect_aabb(eff_transform, pad_rect);
        intersect_clip_states(clip_state, pad_aabb, pad_radii)
    } else {
        clip_state
    };
    (is_scroll, self_scroll, next_clip)
}

pub(crate) fn compute_node_hit_geometry(
    inner: &ViewTreeInner,
    n: &ElementNode,
    node_id: NodeId,
    state: HitTransformState,
) -> Option<(f32, Affine2, LayoutRect, krui_style::PaintStyle, bool)> {
    let HitTransformState {
        scroll_offset,
        clip_bounds,
        parent_affine,
        parent_opacity,
    } = state;
    let eff_paint = inner.active_transition_paint(node_id, n.style.paint);
    let eff_opacity = (parent_opacity * eff_paint.opacity).clamp(0.0, 1.0);
    let is_shielding = !n.is_pointer_events_none()
        && !n.is_visibility_hidden()
        && (eff_paint.background_color.a > 0
            || eff_paint.background_gradient.is_some()
            || eff_paint.radial_gradient.is_some()
            || eff_paint.conic_gradient.is_some()
            || eff_paint.backdrop_blur_px > 0.0
            || inner
                .media(node_id)
                .is_some_and(|m| m.image_source.is_some() || m.svg_template.is_some())
            || matches!(n.role, SemanticRole::Canvas));
    let mut world_rect = n.world_rect;
    world_rect.x -= scroll_offset.0;
    world_rect.y -= scroll_offset.1;
    let (world_rect, _) = crate::view_tree::sticky_pos::resolve_sticky_world_rect(
        inner,
        node_id,
        scroll_offset,
        world_rect,
    );
    let eff_transform = parent_affine
        * eff_paint.effective_affine_for_rect(
            world_rect.x,
            world_rect.y,
            world_rect.width,
            world_rect.height,
        );
    let clip_scope = if n.style.layout.clips_overflow() {
        NodeClipScope::ClipsSelf
    } else if n.children.is_empty() {
        NodeClipScope::UnclippedLeaf
    } else {
        NodeClipScope::UnclippedWithChildren
    };
    resolve_node_visibility(
        clip_scope,
        world_rect,
        clip_bounds,
        eff_transform,
        &eff_paint,
    )?;
    Some((
        eff_opacity,
        eff_transform,
        world_rect,
        eff_paint,
        is_shielding,
    ))
}

pub(crate) fn resolve_self_or_occluded_hit(
    inner: &ViewTreeInner,
    n: &ElementNode,
    node_id: NodeId,
    ctx: HitResolveContext,
    geom: NodePaintGeom<'_>,
) -> Option<PointerHit> {
    let HitResolveContext {
        point: (x, y),
        filter,
        is_scroll,
        is_shielding,
        child_occluded,
    } = ctx;
    let NodePaintGeom {
        clip_state,
        eff_transform,
        world_rect,
        eff_paint,
    } = geom;
    if !point_inside_clip(x, y, clip_state) {
        return child_occluded.map(PointerHit::Occluded);
    }
    if let Some(cp) = eff_paint.clip_path {
        let resolved = resolve_clip_path(cp, world_rect, eff_transform);
        if !point_in_resolved_clip_path(x, y, &resolved) {
            return child_occluded.map(PointerHit::Occluded);
        }
    }
    let Some(inv) = eff_transform.inverse() else {
        return child_occluded.map(PointerHit::Occluded);
    };
    let (lx, ly) = inv.transform_point(x, y);
    let corners = eff_paint.effective_corner_radii().to_array();
    if !point_inside_rounded_rect(lx, ly, world_rect, corners) {
        return child_occluded.map(PointerHit::Occluded);
    }
    if node_matches_role(inner, n, node_id, filter, is_scroll) {
        Some(PointerHit::Matched(node_id))
    } else if let Some(occ) = child_occluded {
        Some(PointerHit::Occluded(occ))
    } else if is_shielding {
        Some(PointerHit::Occluded(node_id))
    } else {
        None
    }
}

fn is_interactive_node(inner: &ViewTreeInner, n: &ElementNode, node_id: NodeId) -> bool {
    let has_listener = inner
        .listeners(node_id)
        .is_some_and(|l| l.has_interactive_pointer_or_focus());
    let has_label_for = inner
        .control(node_id)
        .is_some_and(|c| c.label_for.is_some());
    has_listener
        || n.role == SemanticRole::Button
        || n.role.is_focusable()
        || n._tag == "label"
        || has_label_for
        || n._tag == "summary"
        || crate::view_tree::semantics::node_has_attr(inner, node_id, "popovertarget")
        || is_node_text_selectable(n)
}

pub(crate) fn node_matches_role(
    inner: &ViewTreeInner,
    n: &ElementNode,
    node_id: NodeId,
    filter: HitFilter,
    is_scroll: bool,
) -> bool {
    let pointer_blocked = n.is_pointer_events_none() || n.is_visibility_hidden();
    match filter {
        HitFilter::AnyVisible => !pointer_blocked,
        HitFilter::Scrollable => !pointer_blocked && is_scroll,
        HitFilter::Interactive => !pointer_blocked && is_interactive_node(inner, n, node_id),
        HitFilter::Hover => !pointer_blocked,
    }
}
