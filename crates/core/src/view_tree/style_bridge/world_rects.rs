//! Layer-1 recursive Taffy-to-world-rect propagation and upward visual-bounds maintenance.

use super::content_box::content_box_rect;
use super::insets::focused_input_nearest_scroll_ancestor;
use super::world_geom::{compute_max_scroll_x, compute_max_scroll_y};
use crate::view_tree::dom::node::NodeFlags;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_style::LayoutRect;
use krui_style::{BoxShadow, DisplayMode, PaintStyle, PositionMode, TextAlign, TextDirection};

/// Recursively propagates local Taffy rects into `world_rect` coordinates, invalidates cached
/// wrapped text layouts when computed width changes, and caches `max_scroll_x/y` for scroll containers.
pub(crate) fn update_world_rects_recursive(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    parent_x: f32,
    parent_y: f32,
) {
    update_world_rects_inner(inner, node_id, parent_x, parent_y, false);
}

fn update_world_rects_inner(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    parent_x: f32,
    parent_y: f32,
    parent_origin_changed: bool,
) {
    let Some((taffy_node, child_len, is_scroll, disp, pos, can_skip_clean)) =
        inner.node(node_id).and_then(|n| {
            if n.is_anchor() {
                return None;
            }
            Some((
                n.taffy_node?,
                n.children.len(),
                n.style.layout.is_scroll_container(),
                n.style.layout.display,
                n.style.layout.position,
                !n.has_fixed_or_top_layer_descendant()
                    && !n.is_subtree_paint_dirty()
                    && n.style.layout.display != DisplayMode::Contents,
            ))
        })
    else {
        return;
    };
    let local = inner.layout_engine.local_rect(taffy_node);
    let (world, child_origin) = resolve_world_and_origin(disp, pos, local, parent_x, parent_y);
    let (size_changed, geom_changed) = apply_node_world_rect(inner, node_id, world);
    if !parent_origin_changed
        && !geom_changed
        && can_skip_clean
        && !inner.layout_engine.was_recomputed_in_last_pass(taffy_node)
        && inner.layout_engine.has_ever_laid_out(taffy_node)
    {
        return;
    }
    if size_changed && let Some(cv) = inner.dom.sparse_mut().canvases.get_mut(&node_id) {
        cv.canvas_dirty = true;
    }
    let cv_skipped = inner
        .node(node_id)
        .and_then(|n| n.taffy_node)
        .is_some_and(|tn| inner.layout_engine.is_content_visibility_skipped(tn));
    let effective_child_len = if cv_skipped { 0 } else { child_len };
    let child_origin_changed = parent_origin_changed || geom_changed;
    for i in 0..effective_child_len {
        let Some(child_id) = inner.node(node_id).and_then(|n| n.children.get(i).copied()) else {
            break;
        };
        update_world_rects_inner(
            inner,
            child_id,
            child_origin.0,
            child_origin.1,
            child_origin_changed,
        );
    }
    finish_subtree_bounds_and_flags(inner, node_id, (disp, pos), world, geom_changed);
    if is_scroll {
        sync_scroll_container_bounds(inner, node_id);
    }
}

fn resolve_world_and_origin(
    disp: DisplayMode,
    pos: PositionMode,
    local: LayoutRect,
    parent_x: f32,
    parent_y: f32,
) -> (LayoutRect, (f32, f32)) {
    if disp == DisplayMode::Contents {
        (
            LayoutRect {
                x: parent_x,
                y: parent_y,
                width: 0.0,
                height: 0.0,
            },
            (parent_x, parent_y),
        )
    } else if pos == PositionMode::Fixed {
        (local, (local.x, local.y))
    } else {
        let w = LayoutRect {
            x: parent_x + local.x,
            y: parent_y + local.y,
            width: local.width,
            height: local.height,
        };
        (w, (w.x, w.y))
    }
}

fn apply_node_world_rect(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    world: LayoutRect,
) -> (bool, bool) {
    let Some(node) = inner.node_mut(node_id) else {
        return (false, false);
    };
    let width_changed = (node.world_rect.width - world.width).abs() > 0.05;
    let height_changed = (node.world_rect.height - world.height).abs() > 0.01;
    let moved =
        (node.world_rect.x - world.x).abs() > 0.05 || (node.world_rect.y - world.y).abs() > 0.05;
    let size_changed = width_changed || height_changed;
    let geom_changed = size_changed || moved;
    let is_single_line = matches!(
        node.role,
        SemanticRole::Button | SemanticRole::TextInput | SemanticRole::PasswordInput
    );
    let inner_w = content_box_rect(world, &node.style.layout).width;
    let keep_fitting = !node.text_dirty()
        && node.style.text.text_align == TextAlign::Left
        && node.style.text.direction != TextDirection::Rtl
        && !node.style.text.text_overflow_ellipsis
        && node.style.text.line_clamp.is_none()
        && node.cached_text_layout.as_deref().is_some_and(|c| {
            c.shaped.lines.len() <= 1
                && !c.shaped.has_rtl
                && inner_w >= c.shaped.measured_width + 0.5
        });
    let clear_text =
        width_changed && !is_single_line && !keep_fitting && node.cached_text_layout.is_some();
    node.world_rect = world;
    if clear_text {
        inner.dom.clear_cached_text_layout(node_id, None, true);
    }
    (size_changed, geom_changed)
}

fn sync_scroll_container_bounds(inner: &mut ViewTreeInner, node_id: NodeId) {
    let max_scroll_x = compute_max_scroll_x(inner, node_id);
    let ime_pad = if focused_input_nearest_scroll_ancestor(inner) == Some(node_id) {
        inner.style.viewport_insets().ime_bottom
    } else {
        0.0
    };
    let max_scroll_y = compute_max_scroll_y(inner, node_id) + ime_pad;
    let sc = inner.ensure_scroll(node_id);
    sc.cached_max_scroll_x = max_scroll_x;
    sc.cached_max_scroll_y = max_scroll_y;
    sc.scroll_x = sc.scroll_x.clamp(0.0, max_scroll_x);
    sc.scroll_y = sc.scroll_y.clamp(0.0, max_scroll_y);
}

fn pad_rect_for_shadow(mut acc: LayoutRect, s: BoxShadow) -> LayoutRect {
    let blur_spread = s.blur_radius.max(0.0) * 2.5 + s.spread_radius.max(0.0);
    let left = (blur_spread - s.offset_x).max(0.0);
    let right = (blur_spread + s.offset_x).max(0.0);
    let top = (blur_spread - s.offset_y).max(0.0);
    let bottom = (blur_spread + s.offset_y).max(0.0);
    acc.x -= left;
    acc.y -= top;
    acc.width += left + right;
    acc.height += top + bottom;
    acc
}

fn union_rect_opt(dst: &mut Option<LayoutRect>, r: LayoutRect) {
    *dst = Some(match *dst {
        None => r,
        Some(a) => {
            let x0 = a.x.min(r.x);
            let y0 = a.y.min(r.y);
            let x1 = (a.x + a.width).max(r.x + r.width);
            let y1 = (a.y + a.height).max(r.y + r.height);
            LayoutRect {
                x: x0,
                y: y0,
                width: (x1 - x0).max(0.0),
                height: (y1 - y0).max(0.0),
            }
        }
    });
}

fn compute_own_visual_bounds(
    disp: DisplayMode,
    world: LayoutRect,
    paint: &PaintStyle,
) -> Option<LayoutRect> {
    if disp == DisplayMode::None || disp == DisplayMode::Contents {
        return None;
    }
    let mut own_r = world;
    let extra = paint.outline_width.max(0.0)
        + paint.outline_offset.max(0.0)
        + paint.filter.blur_px.max(0.0) * 2.5;
    if extra > 0.0 {
        own_r.x -= extra;
        own_r.y -= extra;
        own_r.width += extra * 2.0;
        own_r.height += extra * 2.0;
    }
    let mut bounds_opt = None;
    if let Some(s) = paint.box_shadow {
        union_rect_opt(&mut bounds_opt, pad_rect_for_shadow(own_r, s));
    }
    if let Some(s) = paint.secondary_shadow {
        union_rect_opt(&mut bounds_opt, pad_rect_for_shadow(own_r, s));
    }
    for s in paint.shadow_stack.as_slice() {
        union_rect_opt(&mut bounds_opt, pad_rect_for_shadow(own_r, *s));
    }
    if own_r.width > 0.0 || own_r.height > 0.0 || extra > 0.0 {
        union_rect_opt(&mut bounds_opt, own_r);
    }
    bounds_opt
}

fn finish_subtree_bounds_and_flags(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    (disp, pos): (DisplayMode, PositionMode),
    world: LayoutRect,
    geom_changed: bool,
) {
    let open_popover = inner.dom.open_popovers().contains(&node_id);
    let (fixed_or_tl, unbounded, any_dirty, final_bounds) = {
        let Some(parent) = inner.node(node_id) else {
            return;
        };
        let mut fixed_or_tl = matches!(pos, PositionMode::Fixed | PositionMode::Sticky)
            || (!parent.is_anchor() && parent.is_dialog())
            || open_popover;
        let is_dynamic_or_3d = parent
            .style
            .paint
            .standalone_transform
            .perspective_px
            .is_some()
            || parent.style.paint.standalone_transform.preserve_3d
            || inner.dom.sparse().active_transitions.contains_key(&node_id)
            || inner.style.has_keyframe_node(node_id)
            || inner.dirty.has_compositor_transform_for(node_id);
        let mut unbounded = is_dynamic_or_3d;
        let mut bounds_opt = compute_own_visual_bounds(disp, world, &parent.style.paint);
        let mut any_dirty = geom_changed;
        for &cid in &parent.children {
            let cb = inner.subtree_visual_bounds(cid);
            if cb.width > 0.0 || cb.height > 0.0 || cb.x != 0.0 || cb.y != 0.0 {
                union_rect_opt(&mut bounds_opt, cb);
            }
            if let Some(c) = inner.node(cid) {
                fixed_or_tl |= c.has_fixed_or_top_layer_descendant();
                unbounded |= c.has_unbounded_visual();
                any_dirty |= c.is_subtree_paint_dirty();
            }
        }
        // [Perf Why]: Fold static 2D transforms into AABB instead of poisoning ancestors as unbounded (C4).
        if !unbounded && parent.style.paint.has_non_identity_transform() {
            let aff = parent.style.paint.effective_affine_for_rect(
                world.x,
                world.y,
                world.width,
                world.height,
            );
            if aff.a.is_finite()
                && aff.b.is_finite()
                && aff.c.is_finite()
                && aff.d.is_finite()
                && aff.tx.is_finite()
                && aff.ty.is_finite()
            {
                bounds_opt =
                    bounds_opt.map(|b| crate::view_tree::clip_shape::transform_rect_aabb(aff, b));
            } else {
                unbounded = true;
            }
        }
        let final_bounds = bounds_opt.unwrap_or(LayoutRect {
            x: world.x,
            y: world.y,
            width: 0.0,
            height: 0.0,
        });
        (fixed_or_tl, unbounded, any_dirty, final_bounds)
    };
    inner.set_subtree_visual_bounds(node_id, final_bounds);
    if let Some(n) = inner.node_mut(node_id) {
        n.flags
            .set(NodeFlags::HAS_FIXED_OR_TOP_LAYER_DESCENDANT, fixed_or_tl);
        n.flags.set(NodeFlags::HAS_UNBOUNDED_VISUAL, unbounded);
        if any_dirty {
            n.set_subtree_paint_dirty(true);
        }
    }
}

/// Recomputes `node_id`'s visual bounds after a shadow/outline/blur repaint change and expands
/// non-clipping ancestors' cached `subtree_visual_bounds` when needed.
pub(crate) fn refresh_node_visual_bounds_upward(inner: &mut ViewTreeInner, node_id: NodeId) {
    let Some((disp, world, paint, mut cur_parent, clips)) = inner.node(node_id).map(|n| {
        (
            n.style.layout.display,
            n.world_rect,
            n.style.paint,
            n.parent,
            n.style.layout.clips_overflow(),
        )
    }) else {
        return;
    };
    let child_ids: Vec<NodeId> = inner
        .node(node_id)
        .map(|n| n.children.clone())
        .unwrap_or_default();
    let mut bounds_opt = compute_own_visual_bounds(disp, world, &paint);
    for cid in child_ids {
        if clips
            && !inner
                .node(cid)
                .is_some_and(|c| c.has_fixed_or_top_layer_descendant())
        {
            continue;
        }
        let cb = inner.subtree_visual_bounds(cid);
        if cb.width > 0.0 || cb.height > 0.0 || cb.x != 0.0 || cb.y != 0.0 {
            union_rect_opt(&mut bounds_opt, cb);
        }
    }
    let (unbounded, node_aff) = inner.node(node_id).map_or((false, None), |n| {
        let aff =
            (!n.has_unbounded_visual() && n.style.paint.has_non_identity_transform()).then(|| {
                n.style
                    .paint
                    .effective_affine_for_rect(world.x, world.y, world.width, world.height)
            });
        (n.has_unbounded_visual(), aff)
    });
    if !unbounded
        && let Some(aff) = node_aff
        && aff.a.is_finite()
        && aff.b.is_finite()
        && aff.c.is_finite()
        && aff.d.is_finite()
        && aff.tx.is_finite()
        && aff.ty.is_finite()
    {
        bounds_opt = bounds_opt.map(|b| crate::view_tree::clip_shape::transform_rect_aabb(aff, b));
    }
    let next_bounds = bounds_opt.unwrap_or(LayoutRect {
        x: world.x,
        y: world.y,
        width: 0.0,
        height: 0.0,
    });
    inner.set_subtree_visual_bounds(node_id, next_bounds);
    let grow_escapes_clip = inner
        .node(node_id)
        .is_some_and(|n| n.has_fixed_or_top_layer_descendant());
    let mut grow = next_bounds;
    while let Some(pid) = cur_parent {
        let Some((parent_clips, next_parent, p_aff, p_unbounded)) = inner.node(pid).map(|p| {
            let aff = (!p.has_unbounded_visual() && p.style.paint.has_non_identity_transform())
                .then(|| {
                    p.style.paint.effective_affine_for_rect(
                        p.world_rect.x,
                        p.world_rect.y,
                        p.world_rect.width,
                        p.world_rect.height,
                    )
                });
            (
                p.style.layout.clips_overflow(),
                p.parent,
                aff,
                p.has_unbounded_visual(),
            )
        }) else {
            break;
        };
        if parent_clips && !grow_escapes_clip {
            break;
        }
        if !p_unbounded && let Some(aff) = p_aff {
            if aff.a.is_finite()
                && aff.b.is_finite()
                && aff.c.is_finite()
                && aff.d.is_finite()
                && aff.tx.is_finite()
                && aff.ty.is_finite()
            {
                grow = crate::view_tree::clip_shape::transform_rect_aabb(aff, grow);
            } else {
                break;
            }
        }
        let pb = inner.subtree_visual_bounds(pid);
        let mut merged = (pb.width > 0.0 || pb.height > 0.0).then_some(pb);
        union_rect_opt(&mut merged, grow);
        let updated = merged.unwrap_or(grow);
        if (updated.x - pb.x).abs() < 0.01
            && (updated.y - pb.y).abs() < 0.01
            && (updated.width - pb.width).abs() < 0.01
            && (updated.height - pb.height).abs() < 0.01
        {
            break;
        }
        inner.set_subtree_visual_bounds(pid, updated);
        grow = updated;
        cur_parent = next_parent;
    }
}
