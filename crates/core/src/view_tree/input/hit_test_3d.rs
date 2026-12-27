//! Wave 4C CSS 3D hit-testing and inverse-homography helpers paired with `paint_3d.rs`.

use crate::view_tree::clip_path_resolve::{point_in_resolved_clip_path, resolve_clip_path};
use crate::view_tree::clip_shape::{compute_padding_box_clip, intersect_clip_states, ClipState};
use crate::view_tree::hit_test::{node_matches_role, HitFilter};
use crate::view_tree::hit_test_geom::{point_inside_clip, point_inside_rounded_rect};
use crate::view_tree::style_bridge::clip_shape::transform_rect_aabb;
use crate::view_tree::style_bridge::perspective_geom::{
    compute_child_3d_context, compute_node_3d_mat, evaluate_perspective_layer, PerspectiveEval,
};
use crate::view_tree::style_bridge::stacking_env::{is_top_layer_node, StackEnv};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::{inverse_project_point, Affine2, DisplayMode, Mat4, PaintStyle, PositionMode};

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
    CulledBackface,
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
        matches!(self.projection, ScHit3dProjection::CulledBackface)
    }

    pub(crate) const fn is_culled_all(self) -> bool {
        self.is_self_culled() && !self.preserve_3d
    }

    pub(crate) const fn inv_homography(self) -> Option<[f32; 9]> {
        match self.projection {
            ScHit3dProjection::Projected { inv_h } => Some(inv_h),
            ScHit3dProjection::Flat2D { .. } | ScHit3dProjection::CulledBackface => None,
        }
    }

    pub(crate) const fn flat_affine(self) -> Option<Affine2> {
        match self.projection {
            ScHit3dProjection::Flat2D { flat_affine } => flat_affine,
            ScHit3dProjection::Projected { .. } | ScHit3dProjection::CulledBackface => None,
        }
    }
}

/// Evaluates 3D hit state for `prepare_sc_hit_node`.
pub(super) fn eval_sc_hit_3d(
    env: StackEnv,
    eff_paint: &PaintStyle,
    world_rect: LayoutRect,
    eff_transform: Affine2,
    flattens_3d: bool,
) -> ScHit3d {
    let preserve_3d = eff_paint.standalone_transform.preserve_3d && !flattens_3d;
    match evaluate_perspective_layer(env.parent_3d, env.affine, eff_paint, world_rect) {
        PerspectiveEval::CulledBackface => ScHit3d {
            child_3d: if preserve_3d {
                let m = compute_node_3d_mat(env.parent_3d, env.affine, eff_paint, world_rect);
                compute_child_3d_context(m, false, eff_paint, world_rect, eff_transform)
            } else {
                None
            },
            projection: ScHit3dProjection::CulledBackface,
            preserve_3d,
        },
        PerspectiveEval::Project {
            combined_3d, quad, ..
        } => ScHit3d {
            child_3d: compute_child_3d_context(
                combined_3d,
                !preserve_3d,
                eff_paint,
                world_rect,
                eff_transform,
            ),
            projection: ScHit3dProjection::Projected {
                inv_h: quad.inv_homography,
            },
            preserve_3d,
        },
        PerspectiveEval::Flat2D { combined_3d } => {
            let flat = env
                .parent_3d
                .is_some()
                .then(|| combined_3d.to_affine2_projected());
            let eff = flat.unwrap_or(eff_transform);
            ScHit3d {
                child_3d: compute_child_3d_context(combined_3d, false, eff_paint, world_rect, eff),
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
    if let Some(cp) = eff_paint.clip_path {
        if !point_in_resolved_clip_path(
            lx,
            ly,
            &resolve_clip_path(cp, world_rect, Affine2::IDENTITY),
        ) {
            return false;
        }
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
    p3d: Option<Mat4>,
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
    if n.style.layout.position == PositionMode::Fixed {
        *cur = AncestorCursor {
            scroll: (0.0, 0.0),
            aff: cur.aff,
            p3d: None,
            clip: ClipState::NONE,
            opacity: cur.opacity,
            pt: cur.pt,
        };
    } else if is_top_layer_node(inner, cid) {
        cur.clip = ClipState::NONE;
    }
    let ep = inner.active_transition_paint(cid, n.style.paint);
    let mut wr = n.world_rect;
    (wr.x, wr.y) = (wr.x - cur.scroll.0, wr.y - cur.scroll.1);
    let (wr, sticky_d) = crate::view_tree::style_bridge::sticky_pos::resolve_sticky_world_rect(
        inner, cid, cur.scroll, wr,
    );
    cur.scroll = (cur.scroll.0 - sticky_d.0, cur.scroll.1 - sticky_d.1);
    let eff_opacity = cur.opacity * ep.opacity.clamp(0.0, 1.0);
    let flattens_3d = n.style.layout.clips_overflow()
        || eff_opacity < 1.0 - 1e-4
        || !ep.filter.is_identity()
        || ep.clip_path.is_some();
    let preserve_3d = ep.standalone_transform.preserve_3d && !flattens_3d;
    let eval = evaluate_perspective_layer(cur.p3d, cur.aff, &ep, wr);
    let mut next_aff = cur.aff * ep.effective_affine_for_rect(wr.x, wr.y, wr.width, wr.height);
    if let PerspectiveEval::Flat2D { combined_3d } = eval {
        if cur.p3d.is_some() {
            next_aff = combined_3d.to_affine2_projected();
        }
    }
    if is_target {
        let inv_h = match eval {
            PerspectiveEval::CulledBackface => return AncestorStep::Hit(false),
            PerspectiveEval::Project { quad, .. } => Some(quad.inv_homography),
            PerspectiveEval::Flat2D { .. } => None,
        };
        return AncestorStep::Hit(point_inside_box_with_3d(
            cur.pt, cur.clip, next_aff, inv_h, wr, &ep,
        ));
    }
    let (projected, inv_h, combined) = match eval {
        PerspectiveEval::CulledBackface if !preserve_3d => return AncestorStep::Hit(false),
        PerspectiveEval::CulledBackface => {
            (false, None, compute_node_3d_mat(cur.p3d, cur.aff, &ep, wr))
        }
        PerspectiveEval::Flat2D { combined_3d } => (false, None, combined_3d),
        PerspectiveEval::Project {
            combined_3d, quad, ..
        } => (true, Some(quad.inv_homography), combined_3d),
    };
    if !ancestor_clip_path_allows(cur.pt, next_aff, inv_h, wr, &ep) {
        return AncestorStep::Hit(false);
    }
    let p3d_flat = projected && !preserve_3d;
    if !advance_ancestor_3d_clip(cur, p3d_flat, inv_h, (wr, next_aff), &ep, &n.style.layout) {
        return AncestorStep::Hit(false);
    }
    cur.p3d = compute_child_3d_context(combined, p3d_flat, &ep, wr, next_aff);
    cur.aff = if projected {
        Affine2::IDENTITY
    } else {
        next_aff
    };
    cur.opacity = eff_opacity;
    if n.style.layout.is_scroll_container() {
        if let Some(sc) = inner.scroll(cid) {
            cur.scroll = (cur.scroll.0 + sc.scroll_x, cur.scroll.1 + sc.scroll_y);
        }
    }
    AncestorStep::Continue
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
        p3d: None,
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
}
