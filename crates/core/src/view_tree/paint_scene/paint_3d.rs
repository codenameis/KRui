//! Wave 4C CSS 3D transforms (`perspective`, `perspective-origin`, `transform-style: preserve-3d`,
//! `backface-visibility`) painting and depth-sort helpers.

use crate::scene::{DrawPrimitive, PaintScene, ResolvedClipPath};
use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::paint::{
    emit_backdrop_blur_prelayer, emit_node_self_box_primitives, emit_node_self_content_primitives,
    node_needs_group_opacity, NodePaintFrame,
};
use crate::view_tree::style_bridge::perspective_geom::{
    compute_child_3d_context, compute_node_3d_mat, evaluate_perspective_layer,
    sorted_preserve_3d_children, PerspectiveEval,
};
use crate::view_tree::style_bridge::stacking_env::StackEnv;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::{Affine2, Mat4};

/// Control-flow decision returned to `emit_stacking_context` after evaluating 3D & layer state.
pub(crate) enum Sc3dEnter {
    Handled,
    Continue {
        child_3d: Option<Mat4>,
        pushed_layer: bool,
    },
}

pub(super) type EmitStackingChildFn =
    fn(&mut ViewTreeInner, NodeId, StackEnv, bool, &mut PaintScene);

/// Enters stacking context painting with CSS 3D / `preserve-3d` / `clip-path` / group opacity handling.
pub(super) fn enter_stacking_context_3d(
    inner: &mut ViewTreeInner,
    frame: &mut NodePaintFrame,
    env: StackEnv,
    resolved_clip_path: Option<ResolvedClipPath>,
    emit_child: EmitStackingChildFn,
    scene: &mut PaintScene,
) -> Sc3dEnter {
    let eval_3d = evaluate_perspective_layer(
        env.parent_3d,
        env.affine,
        &frame.effective_paint,
        frame.world_rect,
    );
    let flattens_3d = frame.layout.clips_overflow()
        || frame.effective_opacity < 1.0 - 1e-4
        || !frame.effective_paint.filter.is_identity()
        || resolved_clip_path.is_some();
    let is_preserve_3d = frame.effective_paint.standalone_transform.preserve_3d && !flattens_3d;
    if matches!(eval_3d, PerspectiveEval::CulledBackface) && !is_preserve_3d {
        return Sc3dEnter::Handled;
    }
    if is_preserve_3d {
        emit_preserve_3d_node(
            inner,
            frame,
            env,
            eval_3d,
            Preserve3dEmitCtx {
                resolved_clip_path,
                emit_child,
            },
            scene,
        );
        return Sc3dEnter::Handled;
    }
    let (combined_3d, persp_bounds) = match eval_3d {
        PerspectiveEval::Flat2D { combined_3d } => {
            if env.parent_3d.is_some() {
                frame.effective_transform = combined_3d.to_affine2_projected();
            }
            (combined_3d, None)
        }
        PerspectiveEval::Project {
            combined_3d,
            bounds,
            ..
        } => (combined_3d, Some(bounds)),
        PerspectiveEval::CulledBackface => return Sc3dEnter::Handled,
    };
    let child_3d = compute_child_3d_context(
        combined_3d,
        persp_bounds.is_some(),
        &frame.effective_paint,
        frame.world_rect,
        frame.effective_transform,
    );
    let pushed_layer = node_needs_group_opacity(inner, frame)
        || !frame.effective_paint.filter.is_identity()
        || resolved_clip_path.is_some()
        || persp_bounds.is_some();
    if pushed_layer {
        push_sc_layer(frame, persp_bounds, combined_3d, resolved_clip_path, scene);
    }
    Sc3dEnter::Continue {
        child_3d,
        pushed_layer,
    }
}

fn push_sc_layer(
    frame: &mut NodePaintFrame,
    persp_bounds: Option<LayoutRect>,
    combined_3d: Mat4,
    resolved_clip_path: Option<ResolvedClipPath>,
    scene: &mut PaintScene,
) {
    emit_backdrop_blur_prelayer(frame, scene);
    let bounds = persp_bounds.unwrap_or_else(|| {
        if frame.draw_rect.width > 0.5 && frame.draw_rect.height > 0.5 {
            frame.draw_rect
        } else {
            frame.clip.rect.unwrap_or(frame.draw_rect)
        }
    });
    scene.primitives.push(DrawPrimitive::PushLayer {
        bounds,
        clip: frame.clip.rect,
        clip_radius: frame.clip.max_radius(),
        clip_radii: frame.clip.radii,
        local_clip: None,
        clip_path: resolved_clip_path,
        perspective: persp_bounds.map(|_| (frame.world_rect, combined_3d)),
        opacity: frame.effective_opacity,
        filter: frame.effective_paint.filter,
    });
    frame.effective_opacity = 1.0;
    if persp_bounds.is_some() {
        frame.effective_transform = Affine2::IDENTITY;
        frame.draw_rect = frame.world_rect;
        frame.clip = ClipState::NONE;
    }
}

struct Preserve3dEmitCtx {
    resolved_clip_path: Option<ResolvedClipPath>,
    emit_child: EmitStackingChildFn,
}

fn emit_preserve_3d_node(
    inner: &mut ViewTreeInner,
    frame: &mut NodePaintFrame,
    env: StackEnv,
    eval: PerspectiveEval,
    ctx: Preserve3dEmitCtx,
    scene: &mut PaintScene,
) {
    let Preserve3dEmitCtx {
        resolved_clip_path,
        emit_child,
    } = ctx;
    let (combined_3d, opt_bounds, culled) = match eval {
        PerspectiveEval::Flat2D { combined_3d } => {
            if env.parent_3d.is_some() {
                frame.effective_transform = combined_3d.to_affine2_projected();
            }
            (combined_3d, None, false)
        }
        PerspectiveEval::Project {
            combined_3d,
            bounds,
            ..
        } => (combined_3d, Some(bounds), false),
        PerspectiveEval::CulledBackface => (
            compute_node_3d_mat(
                env.parent_3d,
                env.affine,
                &frame.effective_paint,
                frame.world_rect,
            ),
            None,
            true,
        ),
    };
    let (outer_clip, outer_affine) = (frame.clip, frame.effective_transform);
    let projected = opt_bounds.is_some();
    if !culled && frame.self_visible {
        if let Some(bounds) = opt_bounds {
            push_sc_layer(frame, Some(bounds), combined_3d, resolved_clip_path, scene);
        }
        emit_node_self_box_primitives(frame, scene);
        emit_node_self_content_primitives(inner, frame, scene);
        if projected {
            scene.primitives.push(DrawPrimitive::PopLayer);
        }
    }
    let child_3d = compute_child_3d_context(
        combined_3d,
        false,
        &frame.effective_paint,
        frame.world_rect,
        outer_affine,
    );
    let child_env = StackEnv {
        scroll: frame.scroll.inherited,
        clip: outer_clip,
        hoisted_clip: crate::view_tree::style_bridge::stacking_env::HoistedClipStack::EMPTY,
        affine: if projected {
            Affine2::IDENTITY
        } else {
            outer_affine
        },
        opacity: if projected {
            env.opacity * frame.effective_paint.opacity.clamp(0.0, 1.0)
        } else {
            frame.effective_opacity
        },
        inherited_color: frame.next_inherited_text_color,
        parent_3d: child_3d,
        in_layer_or_perspective: env.in_layer_or_perspective
            || projected
            || child_3d.is_some()
            || frame.effective_paint.filter.blur_px > 0.0
            || frame
                .effective_paint
                .standalone_transform
                .perspective_px
                .is_some(),
        ..env
    };
    if frame.child_len > 0 {
        for cid in sorted_preserve_3d_children(inner, frame.node_id, child_env) {
            emit_child(inner, cid, child_env, false, scene);
        }
    }
}
