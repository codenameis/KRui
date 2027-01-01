//! Non-stacking inflow and stacking child hit-test collection and traversal.

use super::geom::compute_sc_in_child_clip;
use super::{HitScEntry, HitScParts, HitStep5, subtree_culled_by_point};
use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::hit_test::{
    HitFilter, HitResolveContext, HitTransformState, NodePaintGeom, PointerHit,
    compute_node_hit_geometry, resolve_self_or_occluded_hit, subtree_scroll_and_clip,
};
use crate::view_tree::pointer_vars::is_pseudo_node;
use crate::view_tree::style_bridge::semantic_visibility::is_node_semantically_hidden;
use crate::view_tree::style_bridge::stacking_env::{
    StackEnv, StackingNodeRole, creates_stacking_context, is_flex_or_grid, is_top_layer_node,
};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_style::{DisplayMode, PositionMode};

pub(super) fn collect_hit_sc_parts(
    inner: &ViewTreeInner,
    children: &[NodeId],
    env: StackEnv,
    pt: (f32, f32),
    parts: &mut HitScParts,
) {
    for &cid in children {
        collect_hit_sc_child(inner, cid, env, pt, parts);
    }
}

fn push_hit_sc_entry(
    n: &crate::view_tree::node::ElementNode,
    cid: NodeId,
    env: StackEnv,
    parts: &mut HitScParts,
) {
    let entry = HitScEntry {
        node_id: cid,
        z_index: n.style.layout.z_index,
        env,
    };
    let z_applies =
        n.style.layout.position != krui_style::PositionMode::Static || env.parent_is_flex_or_grid;
    if z_applies && n.style.layout.has_z_index && entry.z_index < 0 {
        parts.neg.push(entry);
    } else if z_applies && n.style.layout.has_z_index && entry.z_index > 0 {
        parts.pos.push(entry);
    } else {
        parts.zero_pos.push(HitStep5::Sc(entry));
    }
}

fn collect_hit_sc_child(
    inner: &ViewTreeInner,
    cid: NodeId,
    env: StackEnv,
    pt: (f32, f32),
    parts: &mut HitScParts,
) {
    if is_top_layer_node(inner, cid) || is_node_semantically_hidden(inner, cid) {
        return;
    }
    if subtree_culled_by_point(inner, cid, &env, pt) {
        return;
    }
    let Some(n) = inner.node(cid) else { return };
    if !n.alive() || is_pseudo_node(inner, cid) {
        return;
    }
    if n.is_anchor() || n.style.layout.display == DisplayMode::Contents {
        if !crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(inner, cid) {
            collect_hit_sc_parts(inner, &n.children, env, pt, parts);
        }
        return;
    }
    if n.style.layout.display == DisplayMode::None {
        return;
    }
    let (eff_scroll, eff_clip) = if n.style.layout.position == PositionMode::Fixed {
        ((0.0, 0.0), ClipState::NONE)
    } else {
        (env.scroll, env.clip)
    };
    let parent_affine = if n.style.layout.position == PositionMode::Fixed {
        env.hit_non_scroll_affine
    } else {
        env.affine
    };
    let Some((eff_op, eff_tf, w_rect, eff_paint, _)) = compute_node_hit_geometry(
        inner,
        n,
        cid,
        HitTransformState {
            scroll_offset: eff_scroll,
            clip_bounds: eff_clip.rect,
            parent_affine,
            parent_opacity: env.opacity,
        },
    ) else {
        return;
    };
    if inner.dirty.has_compositor_opacity_for(cid)
        || creates_stacking_context(
            n,
            &eff_paint,
            StackingNodeRole::for_child(env.parent_is_flex_or_grid),
        )
    {
        push_hit_sc_entry(n, cid, env, parts);
        return;
    }
    if n.style.layout.position != PositionMode::Static {
        parts.zero_pos.push(HitStep5::PositionedNonSc(cid, env));
    }
    let (is_scroll, self_scroll, next_clip) = subtree_scroll_and_clip(
        inner,
        n,
        cid,
        NodePaintGeom {
            world_rect: w_rect,
            eff_paint: &eff_paint,
            eff_transform: eff_tf,
            clip_state: eff_clip,
        },
    );
    let non_scroll_eff_tf =
        inner.compose_node_affine(env.hit_non_scroll_affine, cid, &eff_paint, w_rect);
    let next_aff = if is_scroll {
        inner.apply_interactive_compositor_scroll_affine(cid, eff_tf)
    } else {
        eff_tf
    };
    let next_env = StackEnv {
        scroll: if is_scroll {
            (eff_scroll.0 + self_scroll.0, eff_scroll.1 + self_scroll.1)
        } else {
            eff_scroll
        },
        clip: next_clip,
        affine: next_aff,
        hit_non_scroll_affine: non_scroll_eff_tf,
        opacity: eff_op,
        inherited_color: None,
        parent_is_flex_or_grid: is_flex_or_grid(n.style.layout.display),
        ..env
    };
    if !crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(inner, cid) {
        collect_hit_sc_parts(inner, &n.children, next_env, pt, parts);
    }
}

pub(super) fn hit_test_non_sc_inflow_child(
    inner: &ViewTreeInner,
    nid: NodeId,
    env: StackEnv,
    pt: (f32, f32),
    filter: HitFilter,
) -> Option<PointerHit> {
    if is_top_layer_node(inner, nid)
        || is_node_semantically_hidden(inner, nid)
        || subtree_culled_by_point(inner, nid, &env, pt)
    {
        return None;
    }
    let n = inner.node(nid)?;
    if !n.alive()
        || n.is_anchor()
        || n.style.layout.display == DisplayMode::None
        || is_pseudo_node(inner, nid)
    {
        return None;
    }
    if n.style.layout.display == DisplayMode::Contents {
        return hit_test_non_sc_list_rev(inner, &n.children, env, pt, filter);
    }
    if n.style.layout.position != PositionMode::Static {
        return None;
    }
    let eff_paint = inner.active_transition_paint(nid, n.style.paint);
    if inner.dirty.has_compositor_opacity_for(nid)
        || creates_stacking_context(
            n,
            &eff_paint,
            StackingNodeRole::for_child(env.parent_is_flex_or_grid),
        )
    {
        return None;
    }
    hit_test_non_sc_inflow_node(inner, nid, env, pt, filter)
}

fn hit_test_non_sc_list_rev(
    inner: &ViewTreeInner,
    kids: &[NodeId],
    env: StackEnv,
    pt: (f32, f32),
    filter: HitFilter,
) -> Option<PointerHit> {
    let mut occ = None;
    for &cid in kids.iter().rev() {
        match hit_test_non_sc_inflow_child(inner, cid, env, pt, filter) {
            Some(PointerHit::Matched(m)) => return Some(PointerHit::Matched(m)),
            Some(PointerHit::Occluded(o)) if occ.is_none() => occ = Some(o),
            _ => {}
        }
    }
    occ.map(PointerHit::Occluded)
}

pub(super) fn hit_test_non_sc_inflow_node(
    inner: &ViewTreeInner,
    nid: NodeId,
    env: StackEnv,
    pt: (f32, f32),
    filter: HitFilter,
) -> Option<PointerHit> {
    if subtree_culled_by_point(inner, nid, &env, pt) {
        return None;
    }
    let n = inner.node(nid)?;
    let (eff_scroll, eff_clip) = if n.style.layout.position == PositionMode::Fixed {
        ((0.0, 0.0), ClipState::NONE)
    } else {
        (env.scroll, env.clip)
    };
    let parent_affine = if n.style.layout.position == PositionMode::Fixed {
        env.hit_non_scroll_affine
    } else {
        env.affine
    };
    let (eff_op, eff_tf, w_rect, eff_paint, is_shielding) = compute_node_hit_geometry(
        inner,
        n,
        nid,
        HitTransformState {
            scroll_offset: eff_scroll,
            clip_bounds: eff_clip.rect,
            parent_affine,
            parent_opacity: env.opacity,
        },
    )?;
    let (is_scroll, self_scroll, next_clip) = subtree_scroll_and_clip(
        inner,
        n,
        nid,
        NodePaintGeom {
            world_rect: w_rect,
            eff_paint: &eff_paint,
            eff_transform: eff_tf,
            clip_state: eff_clip,
        },
    );
    let in_child_clip = compute_sc_in_child_clip(
        pt,
        n,
        NodePaintGeom {
            world_rect: w_rect,
            eff_paint: &eff_paint,
            eff_transform: eff_tf,
            clip_state: eff_clip,
        },
        is_scroll,
    );
    let cv_skipped =
        crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(inner, nid);
    let child_occ = if in_child_clip && !cv_skipped {
        let non_scroll_eff_tf =
            inner.compose_node_affine(env.hit_non_scroll_affine, nid, &eff_paint, w_rect);
        let next_aff = if is_scroll {
            inner.apply_interactive_compositor_scroll_affine(nid, eff_tf)
        } else {
            eff_tf
        };
        let next_env = StackEnv {
            scroll: (eff_scroll.0 + self_scroll.0, eff_scroll.1 + self_scroll.1),
            clip: next_clip,
            affine: next_aff,
            hit_non_scroll_affine: non_scroll_eff_tf,
            opacity: eff_op,
            inherited_color: None,
            parent_is_flex_or_grid: is_flex_or_grid(n.style.layout.display),
            ..env
        };
        match hit_test_non_sc_list_rev(inner, &n.children, next_env, pt, filter) {
            Some(PointerHit::Matched(m)) => return Some(PointerHit::Matched(m)),
            Some(PointerHit::Occluded(o)) => Some(o),
            None => None,
        }
    } else {
        None
    };
    resolve_self_or_occluded_hit(
        inner,
        n,
        nid,
        HitResolveContext {
            point: pt,
            filter,
            is_scroll,
            is_shielding,
            child_occluded: child_occ,
        },
        NodePaintGeom {
            world_rect: w_rect,
            eff_paint: &eff_paint,
            eff_transform: eff_tf,
            clip_state: eff_clip,
        },
    )
}
