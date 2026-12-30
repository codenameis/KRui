//! Wave 4C CSS 3D hit-testing and inverse-homography helpers paired with `paint_3d.rs`.

use crate::view_tree::clip_path_resolve::{point_in_resolved_clip_path, resolve_clip_path};
use crate::view_tree::clip_shape::{ClipState, compute_padding_box_clip, intersect_clip_states};
use crate::view_tree::hit_test::{HitFilter, node_matches_role};
use crate::view_tree::hit_test_geom::{point_inside_clip, point_inside_rounded_rect};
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
    is_target: bool,
    cur: &mut AncestorCursor,
) -> AncestorStep {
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
    let role = if is_target {
        AncestorRole::Target
    } else {
        AncestorRole::Container
    };
    let Some(outcome) = eval_ancestor_3d_step(cur, eval, role, preserve_3d, (&ep, wr, anim_tx))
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
    if !ancestor_clip_path_allows(cur.pt, next_aff, outcome.inv_h, wr, &ep) {
        return AncestorStep::Hit(false);
    }
    let p3d_flat = outcome.projected && !preserve_3d;
    if !advance_ancestor_3d_clip(
        cur,
        p3d_flat,
        outcome.inv_h,
        (wr, next_aff),
        &ep,
        &n.style.layout,
    ) {
        return AncestorStep::Hit(false);
    }
    let child_3d_mode = if preserve_3d {
        Child3dMode::Preserve3d
    } else if outcome.projected {
        Child3dMode::FlatOffscreen
    } else {
        Child3dMode::FlatInPlane
    };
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
enum AncestorRole {
    Target,
    Container,
}

struct Ancestor3dOutcome {
    projected: bool,
    inv_h: Option<[f32; 9]>,
    combined: Mat4,
}

fn eval_ancestor_3d_step(
    cur: &AncestorCursor,
    eval: PerspectiveEval,
    role: AncestorRole,
    preserve_3d: bool,
    (ep, wr, anim_tx): (&PaintStyle, LayoutRect, Option<Affine2>),
) -> Option<Ancestor3dOutcome> {
    let is_target = matches!(role, AncestorRole::Target);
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

fn advance_ancestor_3d_clip(
    cur: &mut AncestorCursor,
    p3d_flat: bool,
    inv_h: Option<[f32; 9]>,
    (wr, next_aff): (LayoutRect, Affine2),
    ep: &PaintStyle,
    layout: &krui_style::LayoutStyle,
) -> bool {
    if p3d_flat {
        if !point_inside_clip(cur.pt.0, cur.pt.1, cur.clip) {
            return false;
        }
        let Some(local_pt) = inv_h.and_then(|h| inverse_project_point(&h, cur.pt.0, cur.pt.1))
        else {
            return false;
        };
        cur.pt = local_pt;
        if layout.clips_overflow() {
            let (pad_rect, pad_radii) = compute_padding_box_clip(wr, ep, layout);
            if !point_inside_rounded_rect(cur.pt.0, cur.pt.1, pad_rect, pad_radii) {
                return false;
            }
        }
        cur.clip = ClipState::NONE;
    } else if layout.clips_overflow() {
        let (pad_rect, pad_radii) = compute_padding_box_clip(wr, ep, layout);
        cur.clip =
            intersect_clip_states(cur.clip, transform_rect_aabb(next_aff, pad_rect), pad_radii);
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
    for (idx, &cid) in chain.iter().enumerate() {
        let is_target = idx + 1 == chain.len();
        if let AncestorStep::Hit(hit) = step_ancestor_3d(inner, cid, is_target, &mut cur) {
            return hit;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_style::{ClipCoord, ClipShape};

    #[test]
    fn point_inside_box_with_3d_tests_clip_path_in_local_coordinates() {
        let rect = LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        };
        let paint = PaintStyle {
            clip_path: Some(ClipShape::Inset {
                top: ClipCoord::px(15.0),
                right: ClipCoord::px(15.0),
                bottom: ClipCoord::px(15.0),
                left: ClipCoord::px(15.0),
                radii: [0.0; 4],
            }),
            ..PaintStyle::default()
        };
        // Inverse homography scaling screen x by 2.0: (10,50)->local(20,50), (45,50)->local(90,50).
        let inv_h = Some([2.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
        assert!(point_inside_box_with_3d(
            (10.0, 50.0),
            ClipState::NONE,
            Affine2::IDENTITY,
            inv_h,
            rect,
            &paint
        ));
        assert!(!point_inside_box_with_3d(
            (45.0, 50.0),
            ClipState::NONE,
            Affine2::IDENTITY,
            inv_h,
            rect,
            &paint
        ));
    }

    #[test]
    fn node_contains_point_3d_respects_culled_non_preserve_3d_ancestor_and_clip_path() {
        let mut tree = crate::view_tree::ViewTree::new();
        tree.set_unstyled(true);
        let mut anc_s = krui_style::CompiledStyle::default();
        anc_s.layout.width = krui_style::Dimension::Px(100.0);
        anc_s.layout.height = krui_style::Dimension::Px(100.0);
        anc_s.paint.standalone_transform.backface_visible = false;
        anc_s.paint.standalone_transform.scale_x = -1.0;
        let anc = tree.create_compiled_node(
            None,
            "div",
            crate::view_tree::ElementAttrs::default(),
            anc_s,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let mut child_s = krui_style::CompiledStyle::default();
        child_s.layout.width = krui_style::Dimension::Px(80.0);
        child_s.layout.height = krui_style::Dimension::Px(80.0);
        let child = tree.create_compiled_node(
            Some(anc),
            "div",
            crate::view_tree::ElementAttrs::default(),
            child_s,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        drop(tree.build_paint_scene(200, 200));
        assert!(!node_contains_point_3d(
            &tree.inner.borrow(),
            child,
            20.0,
            20.0
        ));
    }

    #[test]
    fn node_contains_point_3d_backface_flipped_and_culled_preserve3d_use_single_left_conjugation() {
        let mut tree = crate::view_tree::ViewTree::new();
        tree.set_unstyled(true);
        let root = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_inline_style(root, "width: 400px; height: 300px;");
        let p = tree.create_element_node(
            Some(root),
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_inline_style(
            p,
            "position: absolute; left: 0px; top: 0px; width: 100px; height: 60px; transform: perspective(400px) rotateY(30deg); transform-style: preserve-3d; transform-origin: 0 0; backface-visibility: hidden;",
        );
        let c = tree.create_element_node(
            Some(p),
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_inline_style(
            c,
            "width: 100px; height: 60px; transform: rotateY(180deg); transform-origin: 0 0; backface-visibility: hidden;",
        );
        let p2 = tree.create_element_node(
            Some(root),
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_inline_style(
            p2,
            "position: absolute; left: 200px; top: 100px; width: 40px; height: 20px; transform: perspective(400px) rotateY(120deg); transform-style: preserve-3d; transform-origin: 0 0; backface-visibility: hidden;",
        );
        let c2 = tree.create_element_node(
            Some(p2),
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_inline_style(
            c2,
            "width: 40px; height: 20px; transform: rotateY(180deg); transform-origin: 0 0;",
        );
        drop(tree.build_paint_scene(400, 300));
        tree.start_compositor_anim(krui_scene::CompositorAnimSpec {
            layer_id: krui_scene::LayerId(p.index),
            target: krui_scene::AnimTarget::ScaleX,
            start_at: krui_ui_types::Timestamp(0),
            duration_us: 1_000_000,
            from: 1.0,
            to: -1.0,
            curve: krui_scene::AnimCurve::Linear,
        });
        tree.set_presented_timestamp(krui_ui_types::Timestamp::from_micros(1_000_000));
        assert!(node_contains_point_3d(
            &tree.inner.borrow(),
            c,
            46.188,
            32.0
        ));
        assert!(!node_contains_point_3d(
            &tree.inner.borrow(),
            c,
            -46.188,
            32.0
        ));
        tree.start_compositor_anim(krui_scene::CompositorAnimSpec {
            layer_id: krui_scene::LayerId(p2.index),
            target: krui_scene::AnimTarget::TranslateX,
            start_at: krui_ui_types::Timestamp(0),
            duration_us: 1_000_000,
            from: 0.0,
            to: 400.0,
            curve: krui_scene::AnimCurve::Linear,
        });
        tree.set_presented_timestamp(krui_ui_types::Timestamp::from_micros(500_000));
        assert!(node_contains_point_3d(
            &tree.inner.borrow(),
            c2,
            110.453,
            110.453
        ));
        assert!(!node_contains_point_3d(
            &tree.inner.borrow(),
            c2,
            135.24,
            107.2
        ));
    }
}
