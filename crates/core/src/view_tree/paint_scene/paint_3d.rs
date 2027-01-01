//! Wave 4C CSS 3D transforms (`perspective`, `perspective-origin`, `transform-style: preserve-3d`,
//! `backface-visibility`) painting and depth-sort helpers.

use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::paint::{
    NodePaintFrame, emit_backdrop_blur_prelayer, emit_node_self_box_primitives,
    emit_node_self_content_primitives, node_needs_group_opacity,
};
use crate::view_tree::style_bridge::perspective_geom::{
    Child3dMode, PerspectiveEval, compute_child_3d_context, compute_node_3d_mat,
    evaluate_perspective_layer, planar_has_perspective, sorted_preserve_3d_children,
};
use crate::view_tree::style_bridge::stacking_env::StackEnv;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_scene::{DrawPrimitive, PaintScene, ResolvedClipPath};
use krui_style::LayoutRect;
use krui_style::{Affine2, Mat4};

/// Control-flow decision returned to `emit_stacking_context` after evaluating 3D & layer state.
pub(crate) enum Sc3dEnter {
    Handled,
    Continue {
        child_3d: Option<Mat4>,
        pushed_layer: bool,
        is_projected: bool,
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
        || inner.dirty.has_compositor_opacity_for(frame.node_id)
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
        if persp_bounds.is_some() {
            Child3dMode::FlatOffscreen
        } else {
            Child3dMode::FlatInPlane
        },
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
        is_projected: persp_bounds.is_some(),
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
    let clip_arc = scene.intern_clip(frame.clip.rect, frame.clip.radii);
    let perspective = persp_bounds.map(|_| (frame.world_rect, combined_3d));
    let extras = (resolved_clip_path.is_some()
        || perspective.is_some()
        || !frame.effective_paint.filter.is_identity())
    .then(|| {
        std::sync::Arc::new(krui_scene::LayerExtras {
            local_clip: None,
            clip_path: resolved_clip_path,
            perspective,
            filter: frame.effective_paint.filter,
        })
    });
    scene.primitives.push(DrawPrimitive::PushLayer {
        bounds,
        clip: clip_arc,
        opacity: frame.effective_opacity,
        extras,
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
        PerspectiveEval::CulledBackface => {
            let m = compute_node_3d_mat(
                env.parent_3d,
                env.affine,
                &frame.effective_paint,
                frame.world_rect,
            );
            if env.parent_3d.is_some() && !planar_has_perspective(m) {
                frame.effective_transform = m.to_affine2_projected();
            }
            (m, None, true)
        }
    };
    let (outer_clip, outer_affine) = (frame.clip, frame.effective_transform);
    let start_len = scene.primitives.len();
    inner
        .dirty
        .record_compositor_base_affine(frame.node_id, outer_affine, frame.scroll.inherited);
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
        Child3dMode::Preserve3d,
        &frame.effective_paint,
        frame.world_rect,
        outer_affine,
    );
    let next_non_scroll = if inner.dirty.has_compositor_non_scroll_for(frame.node_id) {
        Some(krui_scene::LayerId(frame.node_id.index))
    } else {
        env.non_scroll_compositor_layer
    };
    let next_non_scroll_aff = if projected {
        Affine2::IDENTITY
    } else {
        outer_affine
    };
    let compositor_layer = if inner.dirty.has_compositor_non_scroll_for(frame.node_id) {
        Some(krui_scene::LayerId(frame.node_id.index))
    } else {
        env.compositor_layer
    };
    let child_env = StackEnv {
        scroll: frame.scroll.inherited,
        clip: outer_clip,
        hoisted_clip: crate::view_tree::style_bridge::stacking_env::HoistedClipStack::EMPTY,
        affine: next_non_scroll_aff,
        hit_non_scroll_affine: Affine2::IDENTITY,
        opacity: if projected {
            let p_op = if env.opacity.is_finite() {
                env.opacity
            } else {
                1.0
            };
            let n_op = if frame.effective_paint.opacity.is_finite() {
                frame.effective_paint.opacity
            } else {
                1.0
            };
            (p_op * n_op).clamp(0.0, 1.0)
        } else {
            frame.effective_opacity
        },
        inherited_color: frame.next_inherited_text_color,
        parent_3d: child_3d,
        in_layer_or_perspective: env.in_layer_or_perspective
            || projected
            || child_3d.is_some()
            || (frame.effective_paint.filter.blur_px.is_finite()
                && frame.effective_paint.filter.blur_px > 0.0)
            || frame
                .effective_paint
                .standalone_transform
                .perspective_px
                .is_some(),
        compositor_layer,
        non_scroll_compositor_layer: next_non_scroll,
        ..env
    };
    if frame.child_len > 0 {
        for cid in sorted_preserve_3d_children(inner, frame.node_id, child_env) {
            emit_child(inner, cid, child_env, false, scene);
        }
    }
    inner
        .dirty
        .tag_compositor_self_range(frame.node_id, start_len, scene);
    inner
        .dirty
        .tag_compositor_layer_range(env.compositor_layer, start_len, scene);
}

#[cfg(test)]
mod tests {
    use crate::view_tree::hit_test::{hit_test_any_node, node_contains_screen_point};
    use crate::view_tree::{ElementRoleFlags, ViewTree};
    use krui_scene::{
        AnimCurve, AnimTarget, CompositorAnimBatch, CompositorAnimSpec, DrawPrimitive, LayerId,
        LayerPropsTable, PaintScene, apply_compositor_anims_to_scene,
    };
    use krui_style::Color;
    use krui_ui_types::Timestamp;

    fn painted_box_x_range(scene: &PaintScene, target_color: Color) -> (f32, f32) {
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        for prim in &scene.primitives {
            if let DrawPrimitive::StyledBox {
                rect,
                transform,
                background_color,
                ..
            } = prim
                && *background_color == target_color
            {
                for &(x, y) in &[
                    (rect.x, rect.y),
                    (rect.x + rect.width, rect.y),
                    (rect.x, rect.y + rect.height),
                    (rect.x + rect.width, rect.y + rect.height),
                ] {
                    let (sx, _) = transform.transform_point(x, y);
                    min_x = min_x.min(sx);
                    max_x = max_x.max(sx);
                }
            }
        }
        assert!(min_x.is_finite() && max_x.is_finite(), "missing target box");
        (min_x, max_x)
    }

    #[test]
    fn flat2d_child_under_preserve_3d_compositor_scale_matches_hit_test() {
        let mut tree = ViewTree::new();
        tree.set_unstyled(true);
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        tree.set_inline_style(root, "width: 400px; height: 300px;");
        let p = tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
        tree.set_inline_style(
            p,
            "position: absolute; left: 0px; top: 0px; width: 40px; height: 40px; transform: rotateY(45deg); transform-style: preserve-3d; transform-origin: 0 0;",
        );
        let c = tree.create_element_node(Some(p), "div", None, None, ElementRoleFlags::NONE);
        tree.set_inline_style(
            c,
            "width: 40px; height: 40px; background: rgb(255, 0, 0); transform: translateZ(100px); transform-origin: 0 0;",
        );
        tree.start_compositor_anim(CompositorAnimSpec {
            layer_id: LayerId(c.index),
            target: AnimTarget::ScaleX,
            start_at: Timestamp(0),
            duration_us: 1_000_000,
            from: 2.0,
            to: 2.0,
            curve: AnimCurve::Linear,
        });
        let (base_scene, _) = tree.build_paint_scene(400, 300);
        let (mut layers, mut anims) = (LayerPropsTable::default(), CompositorAnimBatch::default());
        tree.copy_compositor_commit(&mut layers, &mut anims);
        let mut composed = PaintScene::new(400, 300, Color::TRANSPARENT);
        let _ = apply_compositor_anims_to_scene(
            &base_scene,
            &mut composed,
            &layers,
            &anims,
            Timestamp::from_micros(500_000),
        );
        let (min_x, max_x) = painted_box_x_range(&composed, Color::rgb(255, 0, 0));
        assert!(
            (min_x - 70.7107).abs() < 0.5 && (max_x - 127.2792).abs() < 0.5,
            "expected Flat2D child painted in [70.71, 127.28], got [{min_x}, {max_x}]"
        );
        tree.set_presented_timestamp(Timestamp::from_micros(500_000));
        let inner = tree.inner.borrow();
        assert_eq!(hit_test_any_node(&inner, 100.0, 20.0), Some(c));
        assert!(node_contains_screen_point(&inner, c, 100.0, 20.0));
        assert_ne!(hit_test_any_node(&inner, 170.0, 20.0), Some(c));
        assert!(!node_contains_screen_point(&inner, c, 170.0, 20.0));
    }

    #[test]
    fn culled_backface_preserve_3d_planar_and_perspective_fixed_match_paint() {
        let mut tree = ViewTree::new();
        tree.set_unstyled(true);
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        tree.set_inline_style(root, "width: 400px; height: 300px;");
        let p = tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
        tree.set_inline_style(
            p,
            "position: absolute; left: 0px; top: 0px; width: 40px; height: 40px; transform: rotateY(45deg); transform-style: preserve-3d; transform-origin: 0 0;",
        );
        let b = tree.create_element_node(Some(p), "div", None, None, ElementRoleFlags::NONE);
        tree.set_inline_style(
            b,
            "width: 40px; height: 40px; transform: translateZ(100px) rotateY(180deg); transform-style: preserve-3d; transform-origin: 0 0; backface-visibility: hidden;",
        );
        let c = tree.create_element_node(Some(b), "div", None, None, ElementRoleFlags::NONE);
        tree.set_inline_style(c, "width: 40px; height: 40px; background: rgb(0, 255, 0);");
        let (scene, _) = tree.build_paint_scene(400, 300);
        let (min_x, max_x) = painted_box_x_range(&scene, Color::rgb(0, 255, 0));
        assert!(
            (min_x - 42.4264).abs() < 0.5 && (max_x - 70.7107).abs() < 0.5,
            "expected planar CulledBackface child painted in [42.43, 70.71], got [{min_x}, {max_x}]"
        );
        let inner = tree.inner.borrow();
        assert_eq!(hit_test_any_node(&inner, 56.0, 20.0), Some(c));
        assert!(node_contains_screen_point(&inner, c, 56.0, 20.0));
        assert_ne!(hit_test_any_node(&inner, 10.0, 20.0), Some(c));
        assert!(!node_contains_screen_point(&inner, c, 10.0, 20.0));
    }
}
