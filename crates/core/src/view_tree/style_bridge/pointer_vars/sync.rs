//! Inline custom-property synchronization, pointer latching/hover tracking, and gradient coords.

use super::{
    has_css_decl_injection, is_pseudo_node, is_valid_custom_prop_name,
    node_or_pseudo_uses_hover_pointer, node_or_pseudo_uses_latched_pointer, pseudo_host_of,
};
use crate::scene::{ResolvedConicGradient, ResolvedRadialGradient};
use crate::view_tree::style_bridge::world_geom::effective_node_world_matrix_and_rect;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::{resolve_radial_geometry, PaintStyle};

pub(crate) fn sync_effective_inline_style(inner: &mut ViewTreeInner, node_id: NodeId) {
    let Some(stylo_id) = inner.node(node_id).and_then(|n| n.stylo_node) else {
        return;
    };
    let inject_latched = node_or_pseudo_uses_latched_pointer(inner, node_id);
    let inject_hover = node_or_pseudo_uses_hover_pointer(inner, node_id);
    let mut css = String::new();
    if let Some(entry) = inner.dom.sparse().pseudo_pointer.get(&node_id) {
        if inject_latched {
            if let Some((lx, ly)) = entry.latched_pointer_xy {
                css.push_str(&format!(
                    "--krui-pointer-x: {lx:.3}px; --krui-pointer-y: {ly:.3}px; "
                ));
            }
        }
        if inject_hover {
            if let Some((hx, hy)) = entry.hover_pointer_xy {
                css.push_str(&format!(
                    "--krui-hover-x: {hx:.3}px; --krui-hover-y: {hy:.3}px; "
                ));
            }
        }
        if let Some(author) = entry.author_inline_style.as_deref() {
            css.push_str(author);
            if !author.is_empty() && !author.trim_end().ends_with(';') {
                css.push(';');
            }
        }
        for (name, val) in &entry.css_vars {
            if !is_valid_custom_prop_name(name) || has_css_decl_injection(val) {
                continue;
            }
            css.push_str(name);
            css.push(':');
            css.push_str(val);
            css.push(';');
        }
    }
    if inner
        .style
        .stylo_mut()
        .set_inline_style_if_changed(stylo_id, css)
    {
        inner.mark_restyle_pending();
    }
}

/// Latches pointerdown-local `(lx, ly)` coordinates onto `hit` and its ancestors without affecting
/// layout, and snapshots any zero-transition `:active` state so fast release animates cleanly.
pub(crate) fn latch_pointer_down_ancestors(inner: &mut ViewTreeInner, hit: NodeId, x: f32, y: f32) {
    if !x.is_finite() || !y.is_finite() {
        return;
    }
    let mut cur = Some(hit);
    let mut chain = Vec::with_capacity(8);
    for _ in 0..inner.dom.nodes().len().max(1) {
        let Some(cid) = cur else { break };
        chain.push(cid);
        cur = inner.node(cid).and_then(|n| n.parent);
    }
    for cid in chain {
        let (aff, rect) = effective_node_world_matrix_and_rect(inner, cid);
        if let Some(inv) = aff.inverse() {
            let (lx, ly) = inv.transform_point(x, y);
            let next_xy = (lx - rect.x, ly - rect.y);
            if !next_xy.0.is_finite() || !next_xy.1.is_finite() {
                continue;
            }
            inner.ensure_pseudo_pointer(cid).latched_pointer_xy = Some(next_xy);
            if node_or_pseudo_uses_latched_pointer(inner, cid) {
                sync_effective_inline_style(inner, cid);
            }
        }
    }
    crate::view_tree::sync::flush_pending_restyle(inner);
    snapshot_zero_transition_active_subtree(inner, hit);
}

fn snapshot_zero_transition_active_subtree(inner: &mut ViewTreeInner, host_id: NodeId) {
    let mut targets = vec![host_id];
    if let Some(host) = inner.node(host_id) {
        for &cid in &host.children {
            if is_pseudo_node(inner, cid) {
                targets.push(cid);
            }
        }
    }
    for tid in targets {
        let Some(node) = inner.node(tid) else {
            continue;
        };
        if !node.is_style_initialized() {
            continue;
        }
        if !node.style.paint.transition.is_active() {
            inner.dom.sparse_mut().active_transitions.remove(&tid);
            inner.dom.sync_last_target_style(tid);
        }
    }
}

/// Updates live hover local `(lx, ly)` along the hovered ancestor chain and marks dirty only if used.
pub(crate) fn update_hover_pointer_coords(
    inner: &mut ViewTreeInner,
    hovered: Option<NodeId>,
    x: f32,
    y: f32,
) {
    if !x.is_finite() || !y.is_finite() {
        return;
    }
    let mut active_hover_users = Vec::new();
    let mut cur = hovered;
    for _ in 0..inner.dom.nodes().len().max(1) {
        let Some(cid) = cur else { break };
        if node_or_pseudo_uses_hover_pointer(inner, cid) {
            active_hover_users.push(cid);
        }
        cur = inner.node(cid).and_then(|n| n.parent);
    }
    let has_any_hover_entry = !inner.dom.sparse().active_hover_pointer_nodes.is_empty();
    if !has_any_hover_entry && active_hover_users.is_empty() {
        return;
    }
    if has_any_hover_entry {
        clear_stale_hover_pointer_coords(inner, &active_hover_users);
    }
    for cid in active_hover_users {
        update_single_hover_pointer_coord(inner, cid, x, y);
    }
}

fn clear_stale_hover_pointer_coords(inner: &mut ViewTreeInner, active_hover_users: &[NodeId]) {
    let stale: Vec<NodeId> = inner
        .dom
        .sparse()
        .active_hover_pointer_nodes
        .iter()
        .copied()
        .filter(|id| !active_hover_users.contains(id))
        .collect();
    if stale.is_empty() {
        return;
    }
    inner
        .dom
        .sparse_mut()
        .active_hover_pointer_nodes
        .retain(|id| active_hover_users.contains(id));
    for id in stale {
        if let Some(e) = inner.dom.sparse_mut().pseudo_pointer.get_mut(&id) {
            e.hover_pointer_xy = None;
        }
        if node_or_pseudo_uses_hover_pointer(inner, id) {
            sync_effective_inline_style(inner, id);
        }
    }
}

fn update_single_hover_pointer_coord(inner: &mut ViewTreeInner, cid: NodeId, x: f32, y: f32) {
    let (aff, rect) = effective_node_world_matrix_and_rect(inner, cid);
    let Some(inv) = aff.inverse() else {
        return;
    };
    let (lx, ly) = inv.transform_point(x, y);
    let next_xy = (lx - rect.x, ly - rect.y);
    if !next_xy.0.is_finite() || !next_xy.1.is_finite() {
        return;
    }
    let unchanged = inner
        .dom
        .sparse()
        .pseudo_pointer
        .get(&cid)
        .and_then(|e| e.hover_pointer_xy)
        .is_some_and(|(px, py)| (px - next_xy.0).abs() < 1e-3 && (py - next_xy.1).abs() < 1e-3);
    if !unchanged {
        inner.ensure_pseudo_pointer(cid).hover_pointer_xy = Some(next_xy);
        inner.dom.add_active_hover_pointer_node(cid);
        sync_effective_inline_style(inner, cid);
    }
}

/// Resolves radial gradient center and semi-axes in logical px relative to box center.
pub(crate) fn resolve_radial_gradient_for_node(
    inner: &ViewTreeInner,
    node_id: NodeId,
    world_rect: LayoutRect,
    paint: &PaintStyle,
) -> Option<ResolvedRadialGradient> {
    let grad = paint.radial_gradient?;
    let coord_source = pseudo_host_of(inner, node_id).unwrap_or(node_id);
    let entry = inner.dom.sparse().pseudo_pointer.get(&coord_source);
    let latched_xy = entry.and_then(|e| e.latched_pointer_xy);
    let hover_xy = entry.and_then(|e| e.hover_pointer_xy);
    let bg_size = paint.resolve_bg_size_scale(world_rect.width, world_rect.height);
    let (dx, dy, rx, ry) = resolve_radial_geometry(
        &grad,
        paint.bg_position,
        bg_size,
        (world_rect.width, world_rect.height),
        (latched_xy, hover_xy),
    );
    let (extra_stops, inner_stop, outer_stop) = if grad.extra_stops.is_empty() {
        (grad.extra_stops, grad.inner_stop, grad.outer_stop)
    } else {
        let (resolved, pos3) = grad.extra_stops.resolve_for_span(rx.max(ry).max(1.0));
        if let Some(p) = pos3 {
            (resolved, p[0], p[2])
        } else {
            (resolved, grad.inner_stop, grad.outer_stop)
        }
    };
    Some(ResolvedRadialGradient {
        center_dx: dx,
        center_dy: dy,
        radius_x: rx,
        radius_y: ry,
        inner_color: grad.inner_color,
        outer_color: grad.outer_color,
        inner_stop,
        outer_stop,
        extra_stops,
        repeating: grad.repeating,
    })
}

/// Resolves conic gradient center offset in logical px relative to box center.
pub(crate) fn resolve_conic_gradient_for_node(
    inner: &ViewTreeInner,
    node_id: NodeId,
    world_rect: LayoutRect,
    paint: &PaintStyle,
) -> Option<ResolvedConicGradient> {
    let grad = paint.conic_gradient?;
    let coord_source = pseudo_host_of(inner, node_id).unwrap_or(node_id);
    let entry = inner.dom.sparse().pseudo_pointer.get(&coord_source);
    let latched = entry.and_then(|e| e.latched_pointer_xy);
    let hover = entry.and_then(|e| e.hover_pointer_xy);
    let cx = grad
        .center_x
        .resolve_px(world_rect.width, latched.map(|p| p.0), hover.map(|p| p.0));
    let cy = grad
        .center_y
        .resolve_px(world_rect.height, latched.map(|p| p.1), hover.map(|p| p.1));
    Some(ResolvedConicGradient {
        center_dx: cx - 0.5 * world_rect.width,
        center_dy: cy - 0.5 * world_rect.height,
        from_angle_deg: grad.from_angle_deg,
        stops: grad.stops,
        repeating: grad.repeating,
    })
}
