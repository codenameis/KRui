//! Layer-1 pure CSS 3D transform projection and perspective geometry helpers.

use crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped;
use crate::view_tree::style_bridge::semantic_visibility::is_node_semantically_hidden;
use crate::view_tree::style_bridge::stacking_env::{StackEnv, is_top_layer_node};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_style::LayoutRect;
use krui_style::{
    Affine2, DisplayMode, Mat4, PaintStyle, PositionMode, ProjectiveQuad, compute_projective_quad,
    mat4_perspective_origin,
};

/// Result of evaluating a node's 4x4 projective transform state for paint or hit-testing.
pub(crate) enum PerspectiveEval {
    Flat2D {
        combined_3d: Mat4,
    },
    CulledBackface,
    Project {
        combined_3d: Mat4,
        bounds: LayoutRect,
        quad: ProjectiveQuad,
    },
}

#[inline]
pub(crate) fn affine2_to_mat4(a: Affine2) -> Mat4 {
    Mat4::from_matrix2d([a.a, a.b, a.c, a.d, a.tx, a.ty])
}

#[inline]
pub(crate) fn planar_has_perspective(m: Mat4) -> bool {
    let v = m.0;
    v[3].abs() > 1e-6 || v[7].abs() > 1e-6 || (v[15] - 1.0).abs() > 1e-5
}

#[inline]
pub(crate) fn compute_node_3d_mat(
    parent_3d: Option<Mat4>,
    parent_affine: Affine2,
    paint: &PaintStyle,
    wr: LayoutRect,
) -> Mat4 {
    let base = parent_3d.unwrap_or_else(|| affine2_to_mat4(parent_affine));
    base * paint.effective_mat4_for_rect(wr.x, wr.y, wr.width, wr.height)
}

/// Evaluates whether a node requires offscreen 3D projective warping, backface culling, or stays 2D flat.
pub(crate) fn evaluate_perspective_layer(
    parent_3d: Option<Mat4>,
    parent_affine: Affine2,
    paint: &PaintStyle,
    wr: LayoutRect,
) -> PerspectiveEval {
    let combined = compute_node_3d_mat(parent_3d, parent_affine, paint, wr);
    if !planar_has_perspective(combined) {
        if !paint.standalone_transform.backface_visible {
            let det = combined.0[0] * combined.0[5] - combined.0[1] * combined.0[4];
            if det <= 0.0 {
                return PerspectiveEval::CulledBackface;
            }
        }
        return PerspectiveEval::Flat2D {
            combined_3d: combined,
        };
    }
    let Some(quad) = compute_projective_quad(combined, wr.x, wr.y, wr.width, wr.height) else {
        return PerspectiveEval::CulledBackface;
    };
    if !paint.standalone_transform.backface_visible && quad.is_backface {
        return PerspectiveEval::CulledBackface;
    }
    let bounds = LayoutRect {
        x: quad.screen_aabb[0],
        y: quad.screen_aabb[1],
        width: (quad.screen_aabb[2] - quad.screen_aabb[0]).max(0.0),
        height: (quad.screen_aabb[3] - quad.screen_aabb[1]).max(0.0),
    };
    PerspectiveEval::Project {
        combined_3d: combined,
        bounds,
        quad,
    }
}

/// Controls how a stacking context propagates 3D perspective to its children after flattening checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Child3dMode {
    Preserve3d,
    FlatOffscreen,
    FlatInPlane,
}

/// Computes `parent_3d` context handed to direct children of a container (`perspective` / `preserve-3d`).
pub(crate) fn compute_child_3d_context(
    combined_3d: Mat4,
    mode: Child3dMode,
    paint: &PaintStyle,
    wr: LayoutRect,
    eff_affine: Affine2,
) -> Option<Mat4> {
    let st = paint.standalone_transform;
    let p_mat = st.perspective_px.filter(|&d| d > 1e-3).map(|d| {
        let ox = st.perspective_origin_x.resolve(wr.x, wr.width);
        let oy = st.perspective_origin_y.resolve(wr.y, wr.height);
        mat4_perspective_origin(d, ox, oy)
    });
    match mode {
        Child3dMode::Preserve3d => Some(match p_mat {
            Some(pm) => combined_3d * pm,
            None => combined_3d,
        }),
        Child3dMode::FlatOffscreen => p_mat,
        Child3dMode::FlatInPlane => p_mat.map(|pm| affine2_to_mat4(eff_affine) * pm),
    }
}

fn node_center_z(inner: &ViewTreeInner, nid: NodeId, env: StackEnv) -> f32 {
    let Some(n) = inner.node(nid) else {
        return 0.0;
    };
    let eff_scroll = if n.style.layout.position == PositionMode::Fixed {
        (0.0, 0.0)
    } else {
        env.scroll
    };
    let mut wr = n.world_rect;
    wr.x -= eff_scroll.0;
    wr.y -= eff_scroll.1;
    let paint = inner.active_transition_paint(nid, n.style.paint);
    let m = compute_node_3d_mat(env.parent_3d, env.affine, &paint, wr);
    if let Some(q) = compute_projective_quad(m, wr.x, wr.y, wr.width, wr.height) {
        return q.center_z;
    }
    let (cx, cy) = (wr.x + 0.5 * wr.width, wr.y + 0.5 * wr.height);
    let sz = m.0[2] * cx + m.0[6] * cy + m.0[14];
    let sw = m.0[3] * cx + m.0[7] * cy + m.0[15];
    if sw.abs() > 1e-4 { sz / sw } else { sz }
}

fn collect_preserve_3d_nodes(
    inner: &ViewTreeInner,
    parent_id: NodeId,
    env: StackEnv,
    out: &mut Vec<(NodeId, f32)>,
) {
    let Some(parent) = inner.node(parent_id) else {
        return;
    };
    for &cid in &parent.children {
        if (env.scene_flags.any_top_layer && is_top_layer_node(inner, cid))
            || is_node_semantically_hidden(inner, cid)
        {
            continue;
        }
        let Some((is_contents, display_none)) = inner.node(cid).map(|n| {
            (
                n.is_anchor() || n.style.layout.display == DisplayMode::Contents,
                n.style.layout.display == DisplayMode::None,
            )
        }) else {
            continue;
        };
        if is_contents {
            if !is_node_cv_skipped(inner, cid) {
                collect_preserve_3d_nodes(inner, cid, env, out);
            }
        } else if !display_none {
            out.push((cid, node_center_z(inner, cid, env)));
        }
    }
}

/// Returns direct children of a `preserve-3d` container sorted back-to-front by `center_z`.
pub(crate) fn sorted_preserve_3d_children(
    inner: &ViewTreeInner,
    parent_id: NodeId,
    child_env: StackEnv,
) -> Vec<NodeId> {
    let mut list = Vec::new();
    collect_preserve_3d_nodes(inner, parent_id, child_env, &mut list);
    list.sort_by(|a, b| a.1.total_cmp(&b.1));
    list.into_iter().map(|(cid, _)| cid).collect()
}
