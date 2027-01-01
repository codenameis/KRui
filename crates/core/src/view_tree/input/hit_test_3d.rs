//! Wave 4C CSS 3D hit-testing and inverse-homography helpers paired with `paint_3d.rs`.

use crate::view_tree::clip_path_resolve::{point_in_resolved_clip_path, resolve_clip_path};
use crate::view_tree::clip_shape::{ClipState, compute_padding_box_clip, intersect_clip_states};
use crate::view_tree::hit_test::{HitFilter, node_matches_role};
use crate::view_tree::hit_test_geom::{
    point_inside_clip, point_inside_node_clip_pad, point_inside_rounded_rect,
};
use crate::view_tree::style_bridge::clip_shape::transform_rect_aabb;
use crate::view_tree::style_bridge::perspective_geom::{
    Child3dMode, PerspectiveEval, affine2_to_mat4, compute_child_3d_context, compute_node_3d_mat,
    evaluate_perspective_layer, planar_has_perspective,
};
use crate::view_tree::style_bridge::stacking_env::{
    StackEnv, compute_top_layer_env, is_top_layer_node,
};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_style::LayoutRect;
use krui_style::{
    Affine2, DisplayMode, Mat4, PaintStyle, PositionMode, compute_projective_quad,
    inverse_project_point,
};

/// Walks ancestors of occluded node `occ` to find the nearest visible matching node for `filter`.
pub(super) fn resolve_occluded_ancestor(
    inner: &ViewTreeInner,
    occ: NodeId,
    filter: HitFilter,
) -> Option<NodeId> {
    let mut cur = inner.node(occ).and_then(|n| n.parent);
    while let Some(cid) = cur {
        let anc = inner.node(cid)?;
        if anc.alive()
            && !anc.is_anchor()
            && !anc.is_visibility_hidden()
            && node_matches_role(
                inner,
                anc,
                cid,
                filter,
                anc.style.layout.is_scroll_container(),
            )
        {
            return Some(cid);
        }
        cur = anc.parent;
    }
    None
}

/// Projection outcome for a CSS 3D stacking context hit target.
#[derive(Clone, Copy)]
pub(crate) enum ScHit3dProjection {
    Flat2D { flat_affine: Option<Affine2> },
    Projected { inv_h: [f32; 9] },
    CulledBackface { flat_affine: Option<Affine2> },
}

/// Precomputed 3D hit-test state attached to [`super::stacking::hit::ScHitPrepared`].
#[derive(Clone, Copy)]
pub(crate) struct ScHit3d {
    pub(crate) child_3d: Option<Mat4>,
    pub(crate) projection: ScHit3dProjection,
    pub(crate) preserve_3d: bool,
}

impl ScHit3d {
    pub(crate) const fn is_projected(self) -> bool {
        matches!(self.projection, ScHit3dProjection::Projected { .. })
    }
    pub(crate) const fn is_self_culled(self) -> bool {
        matches!(self.projection, ScHit3dProjection::CulledBackface { .. })
    }
    pub(crate) const fn is_culled_all(self) -> bool {
        self.is_self_culled() && !self.preserve_3d
    }
    pub(crate) const fn inv_homography(self) -> Option<[f32; 9]> {
        match self.projection {
            ScHit3dProjection::Projected { inv_h } => Some(inv_h),
            ScHit3dProjection::Flat2D { .. } | ScHit3dProjection::CulledBackface { .. } => None,
        }
    }
    pub(crate) const fn flat_affine(self) -> Option<Affine2> {
        match self.projection {
            ScHit3dProjection::Flat2D { flat_affine }
            | ScHit3dProjection::CulledBackface { flat_affine } => flat_affine,
            ScHit3dProjection::Projected { .. } => None,
        }
    }
}

#[inline]
fn compositor_world_step(base_aff: Affine2, anim_tx: Option<Affine2>) -> Option<Affine2> {
    let a = anim_tx?;
    Some(if base_aff == Affine2::IDENTITY {
        a
    } else if let Some(inv) = base_aff.inverse() {
        base_aff * a * inv
    } else {
        a
    })
}

pub(super) fn pre_3d_for_mat4(
    parent_aff: Affine2,
    m: Mat4,
    ep: &PaintStyle,
    wr: LayoutRect,
) -> Affine2 {
    if !planar_has_perspective(m) {
        m.to_affine2_projected()
    } else {
        parent_aff * ep.effective_affine_for_rect(wr.x, wr.y, wr.width, wr.height)
    }
}

pub(super) fn apply_compositor_to_mat4(
    parent_aff: Affine2,
    combined_3d: Mat4,
    anim_tx: Option<Affine2>,
) -> Mat4 {
    compositor_world_step(parent_aff, anim_tx)
        .map_or(combined_3d, |w| affine2_to_mat4(w) * combined_3d)
}

fn project_with_compositor(
    parent_aff: Affine2,
    combined_3d: Mat4,
    base_inv_h: [f32; 9],
    wr: LayoutRect,
    ep: &PaintStyle,
    anim_tx: Option<Affine2>,
) -> (Mat4, Option<[f32; 9]>) {
    let pre_3d = parent_aff * ep.effective_affine_for_rect(wr.x, wr.y, wr.width, wr.height);
    let anim_m = apply_compositor_to_mat4(pre_3d, combined_3d, anim_tx);
    if anim_tx.is_none() {
        return (anim_m, Some(base_inv_h));
    }
    let inv_h = compute_projective_quad(anim_m, wr.x, wr.y, wr.width, wr.height)
        .filter(|q| ep.standalone_transform.backface_visible || !q.is_backface)
        .map(|q| q.inv_homography);
    (anim_m, inv_h)
}

/// Evaluates 3D hit state for `prepare_sc_hit_node`.
pub(super) fn eval_sc_hit_3d(
    env: StackEnv,
    eff_paint: &PaintStyle,
    world_rect: LayoutRect,
    eff_transform: Affine2,
    flattens_3d: bool,
    anim_tx: Option<Affine2>,
) -> ScHit3d {
    let preserve_3d = eff_paint.standalone_transform.preserve_3d && !flattens_3d;
    match evaluate_perspective_layer(env.parent_3d, env.affine, eff_paint, world_rect) {
        PerspectiveEval::CulledBackface if !preserve_3d => ScHit3d {
            child_3d: None,
            projection: ScHit3dProjection::CulledBackface { flat_affine: None },
            preserve_3d: false,
        },
        PerspectiveEval::CulledBackface => {
            let m = compute_node_3d_mat(env.parent_3d, env.affine, eff_paint, world_rect);
            let pre_3d = pre_3d_for_mat4(env.affine, m, eff_paint, world_rect);
            let ws = compositor_world_step(pre_3d, anim_tx);
            let flat = (env.parent_3d.is_some() && !planar_has_perspective(m))
                .then(|| ws.map_or(pre_3d, |w| w * pre_3d));
            let child_m = ws.map_or(m, |w| affine2_to_mat4(w) * m);
            ScHit3d {
                child_3d: compute_child_3d_context(
                    child_m,
                    Child3dMode::Preserve3d,
                    eff_paint,
                    world_rect,
                    flat.unwrap_or(eff_transform),
                ),
                projection: ScHit3dProjection::CulledBackface { flat_affine: flat },
                preserve_3d: true,
            }
        }
        PerspectiveEval::Project {
            combined_3d, quad, ..
        } => {
            let (anim_m, inv_h) = project_with_compositor(
                env.affine,
                combined_3d,
                quad.inv_homography,
                world_rect,
                eff_paint,
                anim_tx,
            );
            let projection = inv_h.map_or(
                ScHit3dProjection::CulledBackface { flat_affine: None },
                |h| ScHit3dProjection::Projected { inv_h: h },
            );
            ScHit3d {
                child_3d: compute_child_3d_context(
                    anim_m,
                    if preserve_3d {
                        Child3dMode::Preserve3d
                    } else {
                        Child3dMode::FlatOffscreen
                    },
                    eff_paint,
                    world_rect,
                    eff_transform,
                ),
                projection,
                preserve_3d,
            }
        }
        PerspectiveEval::Flat2D { combined_3d } => {
            let base_aff = combined_3d.to_affine2_projected();
            let world_step = compositor_world_step(base_aff, anim_tx);
            let flat = env
                .parent_3d
                .is_some()
                .then(|| world_step.map_or(base_aff, |w| w * base_aff));
            let child_m = world_step.map_or(combined_3d, |w| affine2_to_mat4(w) * combined_3d);
            let eff = flat.unwrap_or(eff_transform);
            ScHit3d {
                child_3d: compute_child_3d_context(
                    child_m,
                    if preserve_3d {
                        Child3dMode::Preserve3d
                    } else {
                        Child3dMode::FlatInPlane
                    },
                    eff_paint,
                    world_rect,
                    eff,
                ),
                projection: ScHit3dProjection::Flat2D { flat_affine: flat },
                preserve_3d,
            }
        }
    }
}

/// Inverse-projects screen `(sx, sy)` through an element's 3D homography (if any) and tests box/clip-path.
pub(crate) fn point_inside_box_with_3d(
    pt: (f32, f32),
    clip: ClipState,
    eff_transform: Affine2,
    inv_homography: Option<[f32; 9]>,
    world_rect: LayoutRect,
    eff_paint: &PaintStyle,
) -> bool {
    if !point_inside_clip(pt.0, pt.1, clip) {
        return false;
    }
    let local = if let Some(inv_h) = inv_homography {
        inverse_project_point(&inv_h, pt.0, pt.1)
    } else {
        eff_transform
            .inverse()
            .map(|inv| inv.transform_point(pt.0, pt.1))
    };
    let Some((lx, ly)) = local else {
        return false;
    };
    if let Some(cp) = eff_paint.clip_path
        && !point_in_resolved_clip_path(
            lx,
            ly,
            &resolve_clip_path(cp, world_rect, Affine2::IDENTITY),
        )
    {
        return false;
    }
    point_inside_rounded_rect(
        lx,
        ly,
        world_rect,
        eff_paint.resolve_corner_radii(world_rect.width, world_rect.height),
    )
}

#[derive(Clone, Copy)]
struct AncestorCursor {
    scroll: (f32, f32),
    aff: Affine2,
    non_scroll_aff: Affine2,
    p3d: Option<Mat4>,
    non_scroll_p3d: Option<Mat4>,
    clip: ClipState,
    opacity: f32,
    pt: (f32, f32),
}

enum AncestorStep {
    Continue,
    Hit(bool),
}

/// Tests whether `pt` passes `ep.clip_path` in the node's local coordinate frame.
pub(super) fn ancestor_clip_path_allows(
    pt: (f32, f32),
    next_aff: Affine2,
    inv_h: Option<[f32; 9]>,
    wr: LayoutRect,
    ep: &PaintStyle,
) -> bool {
    let Some(cp) = ep.clip_path else {
        return true;
    };
    let local = if let Some(h) = inv_h {
        inverse_project_point(&h, pt.0, pt.1)
    } else {
        next_aff
            .inverse()
            .map(|inv| inv.transform_point(pt.0, pt.1))
    };
    local.is_some_and(|(lx, ly)| {
        point_in_resolved_clip_path(lx, ly, &resolve_clip_path(cp, wr, Affine2::IDENTITY))
    })
}

fn apply_ancestor_positioning(
    inner: &ViewTreeInner,
    cid: NodeId,
    pos: PositionMode,
    cur: &mut AncestorCursor,
) {
    if is_top_layer_node(inner, cid) {
        let (sc, aff) = compute_top_layer_env(inner, cid);
        *cur = AncestorCursor {
            scroll: sc,
            aff,
            non_scroll_aff: aff,
            p3d: None,
            non_scroll_p3d: None,
            clip: ClipState::NONE,
            opacity: cur.opacity,
            pt: cur.pt,
        };
    } else if pos == PositionMode::Fixed {
        *cur = AncestorCursor {
            scroll: (0.0, 0.0),
            aff: cur.non_scroll_aff,
            non_scroll_aff: cur.non_scroll_aff,
            p3d: None,
            non_scroll_p3d: None,
            clip: ClipState::NONE,
            opacity: cur.opacity,
            pt: cur.pt,
        };
    }
}

fn step_ancestor_3d(
    inner: &ViewTreeInner,
    cid: NodeId,
    step_role: AncestorStepRole,
    cur: &mut AncestorCursor,
) -> AncestorStep {
    let is_target = matches!(step_role, AncestorStepRole::Target);
    let Some(n) = inner.node(cid) else {
        return AncestorStep::Hit(false);
    };
    if n.style.layout.display == DisplayMode::Contents {
        return AncestorStep::Continue;
    }
    apply_ancestor_positioning(inner, cid, n.style.layout.position, cur);
    let ep = inner.active_transition_paint(cid, n.style.paint);
    let mut wr = n.world_rect;
    (wr.x, wr.y) = (wr.x - cur.scroll.0, wr.y - cur.scroll.1);
    let (wr, sticky_d) = crate::view_tree::style_bridge::sticky_pos::resolve_sticky_world_rect(
        inner, cid, cur.scroll, wr,
    );
    cur.scroll = (cur.scroll.0 - sticky_d.0, cur.scroll.1 - sticky_d.1);
    let eff_opacity = cur.opacity * ep.opacity.clamp(0.0, 1.0);
    let flattens_3d = n.style.layout.clips_overflow()
        || ep.opacity < 1.0 - 1e-4
        || inner.dirty.has_compositor_opacity_for(cid)
        || !ep.filter.is_identity()
        || ep.clip_path.is_some();
    let preserve_3d = ep.standalone_transform.preserve_3d && !flattens_3d;
    let eval = evaluate_perspective_layer(cur.p3d, cur.aff, &ep, wr);
    let anim_tx = inner.scroll_invariant_compositor_affine(cid, wr);
    let mut next_aff = inner.compose_node_affine(cur.aff, cid, &ep, wr);
    let mut next_non_scroll_aff = inner.compose_node_affine(cur.non_scroll_aff, cid, &ep, wr);
    let planar_3d = match eval {
        PerspectiveEval::Flat2D { combined_3d } => Some(combined_3d),
        PerspectiveEval::CulledBackface if preserve_3d => {
            let m = compute_node_3d_mat(cur.p3d, cur.aff, &ep, wr);
            (!planar_has_perspective(m)).then_some(m)
        }
        PerspectiveEval::CulledBackface | PerspectiveEval::Project { .. } => None,
    };
    if let Some(m) = planar_3d
        && cur.p3d.is_some()
    {
        let was_equal = cur.aff == cur.non_scroll_aff && cur.p3d == cur.non_scroll_p3d;
        next_aff = inner.apply_interactive_compositor_affine(cid, m.to_affine2_projected(), wr);
        if was_equal {
            next_non_scroll_aff = next_aff;
        } else if cur.non_scroll_p3d.is_some() {
            let ns_m = compute_node_3d_mat(cur.non_scroll_p3d, cur.non_scroll_aff, &ep, wr);
            let ns_base = pre_3d_for_mat4(cur.non_scroll_aff, ns_m, &ep, wr);
            next_non_scroll_aff = inner.apply_interactive_compositor_affine(cid, ns_base, wr);
        }
    }
    let Some(outcome) =
        eval_ancestor_3d_step(cur, eval, step_role, preserve_3d, (&ep, wr, anim_tx))
    else {
        return AncestorStep::Hit(false);
    };
    if is_target {
        return AncestorStep::Hit(point_inside_box_with_3d(
            cur.pt,
            cur.clip,
            next_aff,
            outcome.inv_h,
            wr,
            &ep,
        ));
    }
    let child_3d_mode = if preserve_3d {
        Child3dMode::Preserve3d
    } else if outcome.projected {
        Child3dMode::FlatOffscreen
    } else {
        Child3dMode::FlatInPlane
    };
    if !apply_container_clip_and_check(
        cur,
        step_role,
        &outcome,
        child_3d_mode,
        (wr, next_aff),
        (&ep, &n.style.layout),
    ) {
        return AncestorStep::Hit(false);
    }
    let next_p3d = compute_child_3d_context(outcome.combined, child_3d_mode, &ep, wr, next_aff);
    cur.non_scroll_p3d = advance_non_scroll_p3d(
        cur,
        next_p3d,
        (child_3d_mode, next_non_scroll_aff),
        (&ep, wr, anim_tx),
    );
    cur.p3d = next_p3d;
    cur.aff = if outcome.projected {
        Affine2::IDENTITY
    } else {
        next_aff
    };
    cur.non_scroll_aff = if outcome.projected {
        Affine2::IDENTITY
    } else {
        next_non_scroll_aff
    };
    cur.opacity = eff_opacity;
    if n.style.layout.is_scroll_container() {
        let (sx, sy) = inner.effective_scroll_offset(cid);
        cur.scroll = (cur.scroll.0 + sx, cur.scroll.1 + sy);
        cur.aff = inner.apply_interactive_compositor_scroll_affine(cid, cur.aff);
    }
    AncestorStep::Continue
}

#[derive(Clone, Copy)]
enum AncestorStepRole {
    Target,
    Container { clip_escaped: bool },
}

enum AncestorClipMode {
    ProjectedFlat { inv_h: Option<[f32; 9]> },
    InPlane,
}

#[derive(Clone, Copy)]
enum AncestorClipPolicy {
    Enforced,
    Escaped,
}

struct Ancestor3dOutcome {
    projected: bool,
    inv_h: Option<[f32; 9]>,
    combined: Mat4,
}

fn eval_ancestor_3d_step(
    cur: &AncestorCursor,
    eval: PerspectiveEval,
    role: AncestorStepRole,
    preserve_3d: bool,
    (ep, wr, anim_tx): (&PaintStyle, LayoutRect, Option<Affine2>),
) -> Option<Ancestor3dOutcome> {
    let is_target = matches!(role, AncestorStepRole::Target);
    match eval {
        PerspectiveEval::CulledBackface if is_target || !preserve_3d => None,
        PerspectiveEval::CulledBackface => {
            let m = compute_node_3d_mat(cur.p3d, cur.aff, ep, wr);
            let pre_3d = pre_3d_for_mat4(cur.aff, m, ep, wr);
            Some(Ancestor3dOutcome {
                projected: false,
                inv_h: None,
                combined: apply_compositor_to_mat4(pre_3d, m, anim_tx),
            })
        }
        PerspectiveEval::Flat2D { combined_3d } => Some(Ancestor3dOutcome {
            projected: false,
            inv_h: None,
            combined: apply_compositor_to_mat4(
                combined_3d.to_affine2_projected(),
                combined_3d,
                anim_tx,
            ),
        }),
        PerspectiveEval::Project {
            combined_3d, quad, ..
        } => {
            let (anim_m, inv_h) =
                project_with_compositor(cur.aff, combined_3d, quad.inv_homography, wr, ep, anim_tx);
            if inv_h.is_some() {
                Some(Ancestor3dOutcome {
                    projected: true,
                    inv_h,
                    combined: anim_m,
                })
            } else if is_target || !preserve_3d {
                None
            } else {
                Some(Ancestor3dOutcome {
                    projected: false,
                    inv_h: None,
                    combined: anim_m,
                })
            }
        }
    }
}

fn advance_non_scroll_p3d(
    cur: &AncestorCursor,
    next_p3d: Option<Mat4>,
    (mode, next_non_scroll_aff): (Child3dMode, Affine2),
    (ep, wr, anim_tx): (&PaintStyle, LayoutRect, Option<Affine2>),
) -> Option<Mat4> {
    if cur.aff == cur.non_scroll_aff && cur.p3d == cur.non_scroll_p3d {
        return next_p3d;
    }
    next_p3d?;
    let ns_m = compute_node_3d_mat(cur.non_scroll_p3d, cur.non_scroll_aff, ep, wr);
    let pre_3d = pre_3d_for_mat4(cur.non_scroll_aff, ns_m, ep, wr);
    let ns_m = apply_compositor_to_mat4(pre_3d, ns_m, anim_tx);
    compute_child_3d_context(ns_m, mode, ep, wr, next_non_scroll_aff)
}

fn apply_container_clip_and_check(
    cur: &mut AncestorCursor,
    step_role: AncestorStepRole,
    outcome: &Ancestor3dOutcome,
    child_3d_mode: Child3dMode,
    (wr, next_aff): (LayoutRect, Affine2),
    (ep, layout): (&PaintStyle, &krui_style::LayoutStyle),
) -> bool {
    let policy = match step_role {
        AncestorStepRole::Container { clip_escaped: true } => AncestorClipPolicy::Escaped,
        AncestorStepRole::Target
        | AncestorStepRole::Container {
            clip_escaped: false,
        } => AncestorClipPolicy::Enforced,
    };
    if matches!(policy, AncestorClipPolicy::Enforced)
        && !ancestor_clip_path_allows(cur.pt, next_aff, outcome.inv_h, wr, ep)
    {
        return false;
    }
    let clip_mode = match child_3d_mode {
        Child3dMode::FlatOffscreen => AncestorClipMode::ProjectedFlat {
            inv_h: outcome.inv_h,
        },
        Child3dMode::Preserve3d | Child3dMode::FlatInPlane => AncestorClipMode::InPlane,
    };
    advance_ancestor_3d_clip(cur, clip_mode, policy, (wr, next_aff), ep, layout)
}

fn advance_ancestor_3d_clip(
    cur: &mut AncestorCursor,
    clip_mode: AncestorClipMode,
    policy: AncestorClipPolicy,
    (wr, next_aff): (LayoutRect, Affine2),
    ep: &PaintStyle,
    layout: &krui_style::LayoutStyle,
) -> bool {
    let enforced = matches!(policy, AncestorClipPolicy::Enforced);
    match clip_mode {
        AncestorClipMode::ProjectedFlat { inv_h } => {
            if enforced && !point_inside_clip(cur.pt.0, cur.pt.1, cur.clip) {
                return false;
            }
            let Some(local_pt) = inv_h.and_then(|h| inverse_project_point(&h, cur.pt.0, cur.pt.1))
            else {
                return false;
            };
            cur.pt = local_pt;
            if enforced && layout.clips_overflow() {
                let (pad_rect, pad_radii) = compute_padding_box_clip(wr, ep, layout);
                if !point_inside_rounded_rect(cur.pt.0, cur.pt.1, pad_rect, pad_radii) {
                    return false;
                }
            }
            cur.clip = ClipState::NONE;
        }
        AncestorClipMode::InPlane => {
            if enforced && layout.clips_overflow() {
                if !point_inside_node_clip_pad(cur.pt, true, wr, ep, layout, next_aff) {
                    return false;
                }
                let (pad_rect, pad_radii) = compute_padding_box_clip(wr, ep, layout);
                cur.clip = intersect_clip_states(
                    cur.clip,
                    transform_rect_aabb(next_aff, pad_rect),
                    pad_radii,
                );
            }
        }
    }
    true
}

/// Evaluates cumulative ancestor 3D/2D transform for `node_id` (used by `hit_test::node_contains_screen_point`).
pub(crate) fn node_contains_point_3d(
    inner: &ViewTreeInner,
    node_id: NodeId,
    x: f32,
    y: f32,
) -> bool {
    let mut chain = Vec::with_capacity(8);
    let mut ptr = Some(node_id);
    while let Some(cid) = ptr {
        let Some(n) = inner.node(cid) else { break };
        chain.push(cid);
        ptr = n.parent;
    }
    chain.reverse();
    let start_idx = chain
        .iter()
        .rposition(|&cid| is_top_layer_node(inner, cid))
        .unwrap_or(0);
    let active_chain = &chain[start_idx..];
    let last_clip_reset = active_chain.iter().rposition(|&cid| {
        is_top_layer_node(inner, cid)
            || inner
                .node(cid)
                .is_some_and(|n| n.style.layout.position == PositionMode::Fixed)
    });
    let mut cur = AncestorCursor {
        scroll: (0.0, 0.0),
        aff: Affine2::IDENTITY,
        non_scroll_aff: Affine2::IDENTITY,
        p3d: None,
        non_scroll_p3d: None,
        clip: ClipState::NONE,
        opacity: 1.0,
        pt: (x, y),
    };
    for (idx, &cid) in active_chain.iter().enumerate() {
        let step_role = if idx + 1 == active_chain.len() {
            AncestorStepRole::Target
        } else {
            AncestorStepRole::Container {
                clip_escaped: last_clip_reset.is_some_and(|k| idx < k),
            }
        };
        if let AncestorStep::Hit(hit) = step_ancestor_3d(inner, cid, step_role, &mut cur) {
            return hit;
        }
    }
    false
}

#[cfg(test)]
mod tests;
