#![cfg(test)]
//! Audit #6 regression suite verifying fixed-layer scroll isolation, compositor-lane culling,
//! rotated 3D conjugation, non-finite bezier/scroll clamping, and scroll-shift bailouts.

use krui::{ColdBudget, FrameCommit, HostInputEvent, HostedApp};
use krui_core::{ColdPriority, CoreApp, ElementRoleFlags, ViewTree};
use krui_scene::{
    AnimCurve, AnimTarget, CompositorAnimSpec, DrawPrimitive, LayerId, PaintScene,
    apply_compositor_anims_to_scene,
};
use krui_style::{Affine2, Color};
use krui_ui_types::{
    DamageTrackingMode, DecodedImage, ImageId, NodeId, PointerButton, Size, Timestamp,
};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn add_box(tree: &mut ViewTree, parent: Option<NodeId>, style: &str) -> NodeId {
    let id = tree.create_element_node(parent, "div", None, None, ElementRoleFlags::NONE);
    tree.set_inline_style(id, style);
    id
}

fn add_btn(tree: &mut ViewTree, parent: NodeId, style: &str, hits: &Arc<AtomicU32>) -> NodeId {
    let id = tree.create_element_node(Some(parent), "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_inline_style(id, style);
    let c = Arc::clone(hits);
    tree.set_on_click(id, move || {
        c.fetch_add(1, Ordering::Relaxed);
    });
    id
}

fn linear_anim(layer_id: LayerId, target: AnimTarget, from: f32, to: f32) -> CompositorAnimSpec {
    CompositorAnimSpec {
        layer_id,
        target,
        start_at: Timestamp(0),
        duration_us: 1_000_000,
        from,
        to,
        curve: AnimCurve::Linear,
    }
}

fn click_at(app: &mut CoreApp, x: f32, y: f32, at: Timestamp) {
    app.note_presented(at);
    for pressed in [true, false] {
        drop(app.input(HostInputEvent::PointerButton {
            x,
            y,
            button: PointerButton::Primary,
            pressed,
            mods: krui_ui_types::Mods::default(),
            now: at,
        }));
    }
}

fn find_box(scene: &PaintScene, target: Color) -> Option<(usize, Affine2, f32)> {
    scene.primitives.iter().enumerate().find_map(|(i, p)| {
        if let DrawPrimitive::StyledBox {
            background_color,
            transform,
            opacity,
            ..
        } = p
            && *background_color == target
        {
            Some((i, *transform, *opacity))
        } else {
            None
        }
    })
}

fn compose(commit: &FrameCommit, at: Timestamp) -> PaintScene {
    let mut out = PaintScene::new(commit.scene.width, commit.scene.height, Color::TRANSPARENT);
    let _ =
        apply_compositor_anims_to_scene(&commit.scene, &mut out, &commit.layers, &commit.anims, at);
    out
}

fn enclosing_perspective_mat(scene: &PaintScene, prim_idx: usize) -> Option<krui_style::Mat4> {
    let mut depth = 0_usize;
    for p in scene.primitives[..prim_idx].iter().rev() {
        match p {
            DrawPrimitive::PopLayer => depth += 1,
            DrawPrimitive::PushLayer { extras, .. } => {
                if depth == 0 {
                    if let Some((_, mat)) = extras.as_ref().and_then(|e| e.perspective) {
                        return Some(mat);
                    }
                } else {
                    depth -= 1;
                }
            }
            _ => {}
        }
    }
    None
}

fn project_2d_point(m: krui_style::Mat4, x: f32, y: f32) -> (f32, f32) {
    let v = m.0;
    let w = v[3] * x + v[7] * y + v[15];
    (
        (v[0] * x + v[4] * y + v[12]) / w,
        (v[1] * x + v[5] * y + v[13]) / w,
    )
}

#[test]
fn fixed_animated_child_and_fixed_scroller_skip_ancestor_scroll() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    krui::reset_reactive_runtime();
    let mut app = CoreApp::new();
    let (f1_hits, c_hits, k_hits) = (
        Arc::new(AtomicU32::new(0)),
        Arc::new(AtomicU32::new(0)),
        Arc::new(AtomicU32::new(0)),
    );
    let (sc, a2, f1, c, s_fixed) = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        let root = add_box(tree, None, "width: 400px; height: 240px;");
        let sc = add_box(
            tree,
            Some(root),
            "position: absolute; left: 0px; top: 0px; width: 200px; height: 120px; overflow: scroll;",
        );
        let a2 = add_box(tree, Some(sc), "width: 200px; height: 400px;");
        let f1 = add_btn(
            tree,
            a2,
            "position: fixed; left: 10px; top: 20px; width: 40px; height: 20px; background-color: rgb(240, 30, 30);",
            &f1_hits,
        );
        let f2 = add_box(
            tree,
            Some(a2),
            "position: fixed; left: 10px; top: 50px; width: 40px; height: 20px;",
        );
        let c = add_btn(
            tree,
            f2,
            "position: absolute; left: 0px; top: 0px; width: 40px; height: 20px; background-color: rgb(30, 220, 90);",
            &c_hits,
        );
        let s_fixed = add_box(
            tree,
            Some(a2),
            "position: fixed; left: 10px; top: 80px; width: 80px; height: 40px; overflow: scroll;",
        );
        add_btn(
            tree,
            s_fixed,
            "position: absolute; left: 0px; top: 50px; width: 40px; height: 20px; background-color: rgb(30, 90, 240);",
            &k_hits,
        );
        (sc, a2, f1, c, s_fixed)
    });
    app.resize(Size::new(400.0, 240.0), 1.0);
    let t_half = Timestamp::from_micros(500_000);
    for spec in [
        linear_anim(
            LayerId::scroll_content(sc.index),
            AnimTarget::ScrollY,
            0.0,
            200.0,
        ),
        linear_anim(LayerId(a2.index), AnimTarget::TranslateX, 0.0, 200.0),
        linear_anim(LayerId(f1.index), AnimTarget::Opacity, 1.0, 0.0),
        linear_anim(LayerId(c.index), AnimTarget::TranslateX, 0.0, 60.0),
        linear_anim(
            LayerId::scroll_content(s_fixed.index),
            AnimTarget::ScrollY,
            0.0,
            80.0,
        ),
    ] {
        app.tree_mut().start_compositor_anim(spec);
    }
    let mut commit = FrameCommit::with_capacity(400, 240, Color::TRANSPARENT, 64);
    app.commit(t_half, &mut commit);
    let composed = compose(&commit, t_half);

    let (_, f1_tx, f1_op) = find_box(&composed, Color::rgb(240, 30, 30)).expect("f1");
    assert!((f1_tx.tx - 100.0).abs() < 1e-2 && f1_tx.ty.abs() < 1e-2 && (f1_op - 0.5).abs() < 1e-2);
    let (_, c_tx, _) = find_box(&composed, Color::rgb(30, 220, 90)).expect("c");
    assert!((c_tx.tx - 130.0).abs() < 1e-2 && c_tx.ty.abs() < 1e-2);
    let (_, k_tx, _) = find_box(&composed, Color::rgb(30, 90, 240)).expect("k");
    assert!((k_tx.tx - 100.0).abs() < 1e-2 && (k_tx.ty + 40.0).abs() < 1e-2);

    click_at(&mut app, 130.0, 30.0, t_half);
    assert_eq!(f1_hits.load(Ordering::Relaxed), 1, "hit animated fixed F1");
    click_at(&mut app, 160.0, 60.0, t_half);
    assert_eq!(
        c_hits.load(Ordering::Relaxed),
        1,
        "hit animated child C under fixed F2"
    );
    click_at(&mut app, 130.0, 100.0, t_half);
    assert_eq!(
        k_hits.load(Ordering::Relaxed),
        1,
        "hit K inside fixed scroller S_fixed"
    );
}

#[test]
fn viewport_culling_preserves_offscreen_compositor_scroll_and_transform_descendants() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    krui::reset_reactive_runtime();
    let mut app = CoreApp::new();
    let (y_hits, x_hits) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
    let (sc, slide_p) = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        let root = add_box(tree, None, "width: 400px; height: 300px;");
        let sc = add_box(
            tree,
            Some(root),
            "position: absolute; left: 0px; top: 0px; width: 400px; height: 300px; overflow: scroll;",
        );
        add_box(tree, Some(sc), "width: 1px; height: 900px;");
        add_btn(
            tree,
            sc,
            "position: absolute; left: 20px; top: 600px; width: 80px; height: 30px; background-color: rgb(250, 140, 20);",
            &y_hits,
        );
        let slide_p = add_box(
            tree,
            Some(root),
            "position: absolute; left: 0px; top: 0px; width: 100px; height: 100px;",
        );
        add_btn(
            tree,
            slide_p,
            "position: absolute; left: 500px; top: 80px; width: 80px; height: 30px; background-color: rgb(20, 200, 220);",
            &x_hits,
        );
        (sc, slide_p)
    });
    app.resize(Size::new(400.0, 300.0), 1.0);
    let t_half = Timestamp::from_micros(500_000);
    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId::scroll_content(sc.index),
        AnimTarget::ScrollY,
        0.0,
        1200.0,
    ));
    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId(slide_p.index),
        AnimTarget::TranslateX,
        0.0,
        -800.0,
    ));
    let mut commit = FrameCommit::with_capacity(400, 300, Color::TRANSPARENT, 64);
    app.commit(t_half, &mut commit);
    let composed = compose(&commit, t_half);

    let (_, y_tx, _) = find_box(&composed, Color::rgb(250, 140, 20)).expect("far_y must not cull");
    assert!((y_tx.ty + 600.0).abs() < 1e-2);
    let (_, x_tx, _) = find_box(&composed, Color::rgb(20, 200, 220)).expect("far_x must not cull");
    assert!((x_tx.tx + 400.0).abs() < 1e-2);
    click_at(&mut app, 50.0, 15.0, t_half);
    assert_eq!(
        y_hits.load(Ordering::Relaxed),
        1,
        "far_y clickable after scroll"
    );
    click_at(&mut app, 140.0, 95.0, t_half);
    assert_eq!(
        x_hits.load(Ordering::Relaxed),
        1,
        "far_x clickable after slide"
    );
}

#[test]
fn rotated_3d_compositor_conjugation_and_fixed_parent3d_alignment() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    krui::reset_reactive_runtime();
    let mut app = CoreApp::new();
    let (r3d_hits, fx3d_hits) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
    let btn = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        let root = add_box(tree, None, "width: 400px; height: 320px;");
        let btn = add_btn(
            tree,
            root,
            "position: absolute; left: 150px; top: 120px; width: 80px; height: 40px; transform: rotate(90deg) perspective(400px) rotateY(30deg); background-color: rgb(180, 90, 240);",
            &r3d_hits,
        );
        let p3d = add_box(
            tree,
            Some(root),
            "position: absolute; left: 0px; top: 0px; width: 200px; height: 100px; transform-style: preserve-3d; perspective: 400px; transform: rotateY(30deg);",
        );
        add_btn(
            tree,
            p3d,
            "position: fixed; left: 20px; top: 20px; width: 60px; height: 30px; background-color: rgb(250, 210, 40);",
            &fx3d_hits,
        );
        btn
    });
    app.resize(Size::new(400.0, 320.0), 1.0);
    let t_half = Timestamp::from_micros(500_000);
    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId(btn.index),
        AnimTarget::TranslateX,
        0.0,
        200.0,
    ));
    let mut commit = FrameCommit::with_capacity(400, 320, Color::TRANSPARENT, 64);
    app.commit(t_half, &mut commit);
    let composed = compose(&commit, t_half);
    let [(base_bx, base_by), (comp_bx, comp_by)] = [&commit.scene, &composed].map(|s| {
        s.primitives
            .iter()
            .find_map(|p| match p {
                DrawPrimitive::PushLayer {
                    bounds,
                    extras: Some(ex),
                    ..
                } if ex.perspective.is_some() => Some((bounds.x, bounds.y)),
                _ => None,
            })
            .expect("perspective PushLayer")
    });
    let expected_dy = 100.0 * 30.0_f32.to_radians().cos();
    assert!(
        (comp_bx - base_bx).abs() < 0.2 && ((comp_by - base_by) - expected_dy).abs() < 0.2,
        "R90*Ry30*T(100,0)*inv shifts (0, {expected_dy}), got ({}, {})",
        comp_bx - base_bx,
        comp_by - base_by
    );

    click_at(&mut app, 190.0, 140.0 + expected_dy, t_half);
    assert_eq!(
        r3d_hits.load(Ordering::Relaxed),
        1,
        "hit rotated 3D button at y+{expected_dy}"
    );
    click_at(&mut app, 290.0, 140.0, t_half);
    assert_eq!(
        r3d_hits.load(Ordering::Relaxed),
        1,
        "miss unconjugated x+100"
    );
    click_at(&mut app, 190.0, 140.0, t_half);
    assert_eq!(r3d_hits.load(Ordering::Relaxed), 1, "miss base center");
    click_at(&mut app, 50.0, 35.0, t_half);
    assert_eq!(
        fx3d_hits.load(Ordering::Relaxed),
        1,
        "fixed inside preserve-3d resets p3d"
    );
}

fn setup_audit4_tree(app: &mut CoreApp, fx_hits: &Arc<AtomicU32>) -> [NodeId; 5] {
    app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 16,
        });
        let root = add_box(tree, None, "width: 400px; height: 300px;");
        let nan_sc = add_box(tree, Some(root), "width: 100px; height: 80px; overflow: scroll;");
        add_box(tree, Some(nan_sc), "width: 100px; height: 300px;");
        let st_sc = add_box(tree, Some(root), "width: 100px; height: 100px; overflow: scroll;");
        let st_tall = add_box(tree, Some(st_sc), "width: 100px; height: 300px;");
        add_box(tree, Some(st_tall), "position: sticky; top: 0px; width: 40px; height: 20px;");
        let blur_sc = add_box(
            tree,
            Some(root),
            "position: absolute; left: 0px; top: 0px; width: 120px; height: 100px; overflow: scroll;",
        );
        let blur_w = add_box(tree, Some(blur_sc), "width: 120px; height: 300px; filter: blur(4px);");
        add_btn(
            tree,
            blur_w,
            "position: fixed; left: 10px; top: 10px; width: 50px; height: 20px; background-color: rgb(250, 60, 120);",
            fx_hits,
        );
        let anim_anc = add_box(tree, Some(root), "width: 120px; height: 100px;");
        let shift_sc = add_box(tree, Some(anim_anc), "width: 100px; height: 60px; overflow: scroll;");
        add_box(tree, Some(shift_sc), "width: 100px; height: 300px;");
        [nan_sc, st_sc, blur_sc, anim_anc, shift_sc]
    })
}

#[test]
fn nonfinite_bezier_clamped_scroll_fixed_layer_and_scroll_shift_bailout() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    krui::reset_reactive_runtime();
    let mut app = CoreApp::new();
    let fx_hits = Arc::new(AtomicU32::new(0));
    let [nan_sc, st_sc, blur_sc, anim_anc, shift_sc] = setup_audit4_tree(&mut app, &fx_hits);
    app.resize(Size::new(400.0, 300.0), 1.0);
    let t_half = Timestamp::from_micros(500_000);
    let mut commit = FrameCommit::with_capacity(400, 300, Color::TRANSPARENT, 64);
    app.commit(Timestamp(0), &mut commit);
    app.tree_mut().start_compositor_anim(CompositorAnimSpec {
        layer_id: LayerId::scroll_content(nan_sc.index),
        target: AnimTarget::ScrollY,
        start_at: Timestamp(0),
        duration_us: 1_000_000,
        from: 0.0,
        to: 100.0,
        curve: AnimCurve::CubicBezier {
            x1: 0.4,
            y1: f32::NAN,
            x2: 0.2,
            y2: 1.0,
        },
    });
    app.note_presented(t_half);
    let (_, ny) = app
        .tree_mut()
        .stop_compositor_scroll_inertia(nan_sc)
        .expect("nan_sc");
    assert!(
        ny.is_finite() && ny >= 0.0,
        "NaN bezier must not poison scroll_y"
    );

    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId::scroll_content(st_sc.index),
        AnimTarget::ScrollY,
        0.0,
        99999.0,
    ));
    app.commit(t_half, &mut commit);
    assert!(
        app.tree_mut().set_scroll_offsets(st_sc, 0.0, 199.0),
        "sticky clamp must hit max=200"
    );
    assert!(app.tree_mut().set_scroll_offsets(st_sc, 0.0, 0.0));
    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId::scroll_content(st_sc.index),
        AnimTarget::ScrollY,
        0.0,
        -500.0,
    ));
    app.commit(t_half, &mut commit);
    assert!(
        app.tree_mut().set_scroll_offsets(st_sc, 0.0, 10.0),
        "negative sticky must clamp to 0"
    );
    assert!(app.tree_mut().set_scroll_offsets(st_sc, 0.0, 0.0));

    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId::scroll_content(st_sc.index),
        AnimTarget::ScrollY,
        0.0,
        100.0,
    ));
    app.commit(t_half, &mut commit);
    assert!(
        app.tree_mut()
            .set_scroll_offsets(st_sc, 0.0, 50.0)
            .eq(&false),
        "sticky bakes at t_half=50"
    );
    assert!(app.tree_mut().set_scroll_offsets(st_sc, 0.0, 0.0));
    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId::scroll_content(blur_sc.index),
        AnimTarget::ScrollY,
        0.0,
        200.0,
    ));
    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId(anim_anc.index),
        AnimTarget::TranslateX,
        0.0,
        200.0,
    ));
    app.commit(t_half, &mut commit);
    assert!(
        !commit.anims.has_scroll_for(LayerId(blur_sc.index)),
        "fixed-trapping filter layer bakes scroll"
    );
    click_at(&mut app, 30.0, 20.0, t_half);
    assert_eq!(
        fx_hits.load(Ordering::Relaxed),
        1,
        "fixed inside blur layer stays at y=10..30"
    );
    assert!(app.tree_mut().set_scroll_offsets(shift_sc, 0.0, 20.0));
    app.commit(t_half, &mut commit);
    assert!(
        commit.damage.scroll_shift.is_none(),
        "scroll shift must bail out under compositor anims"
    );
}

#[test]
fn projected_preserve3d_non_scroll_inner_scroller_fixed_trap_and_group_opacity() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    krui::reset_reactive_runtime();
    let mut app = CoreApp::new();
    let (f_hits, inner_fx_hits) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
    let (sc, p3d, outer_sc, op_parent) = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        let root = add_box(tree, None, "width: 400px; height: 300px;");
        let sc = add_box(
            tree,
            Some(root),
            "position: absolute; left: 0px; top: 0px; width: 200px; height: 100px; overflow: scroll;",
        );
        add_box(tree, Some(sc), "width: 1px; height: 400px;");
        let p3d = add_box(
            tree,
            Some(sc),
            "position: absolute; left: 0px; top: 100px; width: 100px; height: 60px; transform: perspective(400px) rotateY(60deg); transform-style: preserve-3d; transform-origin: 0 0;",
        );
        let b = add_box(tree, Some(p3d), "position: relative; z-index: 0; width: 60px; height: 40px;");
        add_btn(tree, b, "position: fixed; left: 0px; top: 0px; width: 40px; height: 20px; background-color: rgb(90, 250, 180);", &f_hits);
        let outer_sc = add_box(
            tree,
            Some(root),
            "position: absolute; left: 0px; top: 140px; width: 180px; height: 100px; overflow: scroll;",
        );
        let inner_sc = add_box(tree, Some(outer_sc), "width: 160px; height: 260px; overflow: scroll;");
        let trap = add_box(tree, Some(inner_sc), "width: 120px; height: 120px; filter: blur(4px); clip-path: inset(0);");
        add_btn(
            tree,
            trap,
            "position: fixed; left: 10px; top: 150px; width: 50px; height: 20px; background-color: rgb(250, 120, 40);",
            &inner_fx_hits,
        );
        let op_parent = add_box(
            tree,
            Some(root),
            "position: absolute; left: 220px; top: 0px; width: 100px; height: 100px; background-color: rgb(255, 0, 0);",
        );
        add_box(tree, Some(op_parent), "width: 100px; height: 100px; background-color: rgb(0, 0, 255);");
        (sc, p3d, outer_sc, op_parent)
    });
    app.resize(Size::new(400.0, 300.0), 1.0);
    let t_half = Timestamp::from_micros(500_000);
    for spec in [
        linear_anim(
            LayerId::scroll_content(sc.index),
            AnimTarget::ScrollY,
            0.0,
            200.0,
        ),
        linear_anim(LayerId(p3d.index), AnimTarget::TranslateX, 0.0, 200.0),
        linear_anim(
            LayerId::scroll_content(outer_sc.index),
            AnimTarget::ScrollY,
            0.0,
            200.0,
        ),
        linear_anim(LayerId(op_parent.index), AnimTarget::Opacity, 1.0, 0.0),
    ] {
        app.tree_mut().start_compositor_anim(spec);
    }
    let mut commit = FrameCommit::with_capacity(400, 300, Color::TRANSPARENT, 64);
    app.commit(t_half, &mut commit);
    assert!(
        !commit.anims.has_scroll_for(LayerId(sc.index)),
        "preserve-3d fixed trap bakes sc scroll"
    );
    assert!(
        !commit.anims.has_scroll_for(LayerId(outer_sc.index)),
        "inner scroller fixed trap bakes outer scroll"
    );
    let composed = compose(&commit, t_half);
    let (f_idx, f_tx, _) = find_box(&composed, Color::rgb(90, 250, 180)).expect("F box");
    let (lx, ly) = f_tx.transform_point(20.0, 10.0);
    let persp_mat =
        enclosing_perspective_mat(&composed, f_idx).expect("enclosing perspective PushLayer");
    let (fcx, fcy) = project_2d_point(persp_mat, lx, ly);
    assert!(
        (fcx - 59.585).abs() < 0.25 && (fcy - 9.585).abs() < 0.25,
        "F projected center ({fcx}, {fcy}) expected (~59.585, ~9.585)"
    );
    click_at(&mut app, fcx, fcy, t_half);
    assert_eq!(
        f_hits.load(Ordering::Relaxed),
        1,
        "hit projected preserve-3d fixed F at rendered center ({fcx}, {fcy})"
    );
    click_at(&mut app, 47.6, fcy, t_half);
    click_at(&mut app, 80.0, 10.0, t_half);
    assert_eq!(
        f_hits.load(Ordering::Relaxed),
        1,
        "miss wrong right-multiplied positions (47.6, {fcy}) and (80, 10)"
    );
    click_at(&mut app, 30.0, 155.0, t_half);
    assert_eq!(
        inner_fx_hits.load(Ordering::Relaxed),
        1,
        "hit fixed inside inner scroller trap"
    );
    assert_group_opacity_and_bezier_clamp(&commit, op_parent, t_half);
}

fn assert_group_opacity_and_bezier_clamp(
    commit: &FrameCommit,
    op_parent: NodeId,
    t_half: Timestamp,
) {
    let composed = compose(commit, t_half);
    let (red_i, _, red_op) = find_box(&composed, Color::rgb(255, 0, 0)).expect("red parent");
    let (blue_i, _, blue_op) = find_box(&composed, Color::rgb(0, 0, 255)).expect("blue child");
    let push_op = composed
        .primitives
        .iter()
        .enumerate()
        .take(red_i)
        .rev()
        .find_map(|(i, p)| match p {
            DrawPrimitive::PushLayer { opacity, .. }
                if commit.scene.prim_layer_ids.get(i).copied().flatten()
                    == Some(LayerId(op_parent.index)) =>
            {
                Some(*opacity)
            }
            _ => None,
        });
    assert!(
        red_i < blue_i && push_op.is_some_and(|op| (op - 0.5).abs() < 1e-2),
        "compositor opacity must emit tagged PushLayer at 0.5, got {push_op:?}"
    );
    assert!((red_op - 1.0).abs() < 1e-2 && (blue_op - 1.0).abs() < 1e-2);
    let mut prev = 0.0_f32;
    for k in 0..=20 {
        let spec = CompositorAnimSpec {
            layer_id: LayerId(1),
            target: AnimTarget::TranslateX,
            start_at: Timestamp(0),
            duration_us: 1_000_000,
            from: 0.0,
            to: 100.0,
            curve: AnimCurve::CubicBezier {
                x1: 1.5,
                y1: 0.0,
                x2: -0.5,
                y2: 1.0,
            },
        };
        let (v, _) = krui_scene::evaluate_anim(&spec, Timestamp::from_micros(k * 50_000));
        assert!(v.is_finite() && (0.0..=100.0).contains(&v) && v + 1e-4 >= prev);
        prev = v;
    }
}

#[test]
fn compositor_opacity_flattens_preserve3d_and_cold_queue_recovers_after_fail_or_eviction() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    krui::reset_reactive_runtime();
    let mut app = CoreApp::new();
    let (p3d_op, img_node, svg_node) = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        let root = add_box(tree, None, "width: 300px; height: 200px;");
        let p3d_op = add_box(
            tree,
            Some(root),
            "position: absolute; left: 0px; top: 0px; width: 100px; height: 100px; transform: perspective(400px) rotateY(45deg); transform-style: preserve-3d; background-color: rgb(255, 0, 0);",
        );
        add_box(
            tree,
            Some(p3d_op),
            "width: 100px; height: 100px; background-color: rgb(0, 0, 255);",
        );
        let img = tree.create_element_node(Some(root), "img", None, None, ElementRoleFlags::NONE);
        tree.set_inline_style(img, "position: absolute; left: 120px; top: 0px; width: 40px; height: 40px;");
        tree.set_node_decoded_image(
            img,
            DecodedImage {
                id: ImageId(1),
                width: 1,
                height: 1,
                rgba8: Arc::from([255, 0, 0, 255]),
            },
        );
        let svg = tree.create_element_node(Some(root), "img", None, None, ElementRoleFlags::NONE);
        tree.set_inline_style(svg, "position: absolute; left: 180px; top: 0px; width: 40px; height: 40px;");
        (p3d_op, img, svg)
    });
    app.resize(Size::new(300.0, 200.0), 1.0);
    let t_half = Timestamp::from_micros(500_000);
    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId(p3d_op.index),
        AnimTarget::Opacity,
        1.0,
        0.0,
    ));
    let mut commit = FrameCommit::with_capacity(300, 200, Color::TRANSPARENT, 64);
    app.commit(t_half, &mut commit);
    let composed = compose(&commit, t_half);
    let persp_pushes: Vec<f32> = composed
        .primitives
        .iter()
        .enumerate()
        .filter_map(|(i, p)| match p {
            DrawPrimitive::PushLayer {
                opacity, extras, ..
            } if commit.scene.prim_layer_ids.get(i).copied().flatten()
                == Some(LayerId(p3d_op.index))
                && extras.as_ref().is_some_and(|e| e.perspective.is_some()) =>
            {
                Some(*opacity)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        persp_pushes.len(),
        1,
        "expected 1 flattened persp PushLayer"
    );
    assert!((persp_pushes[0] - 0.5).abs() < 1e-2);
    let (_, _, red_op) = find_box(&composed, Color::rgb(255, 0, 0)).expect("red");
    let (_, _, blue_op) = find_box(&composed, Color::rgb(0, 0, 255)).expect("blue");
    assert!((red_op - 1.0).abs() < 1e-2 && (blue_op - 1.0).abs() < 1e-2);

    assert!(
        commit
            .scene
            .primitives
            .iter()
            .any(|p| matches!(p, DrawPrimitive::Image { .. }))
    );
    assert!(
        app.tree_mut()
            .set_node_image_bytes(img_node, b"not-a-valid-png")
            .is_ok()
    );
    let fail_out = app.run_cold(ColdBudget {
        decode_applies: 1,
        ..ColdBudget::default()
    });
    assert!(fail_out.needs_frame);
    app.commit(t_half, &mut commit);
    assert!(commit.damage.full_repaint || !commit.damage.rects.is_empty());
    assert!(
        !commit
            .scene
            .primitives
            .iter()
            .any(|p| matches!(p, DrawPrimitive::Image { .. }))
    );

    let svg_uri = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'><rect width='20' height='20' fill='red'/></svg>";
    app.tree_mut().set_node_svg_src(svg_node, svg_uri);
    for i in 0..260 {
        app.tree_mut()
            .request_cold_font(&format!("EvictFont{i}"), ColdPriority::Visible);
    }
    assert!(app.tree_mut().cold_queue_stats().dropped_evictions >= 1);
    let drain_out = app.run_cold(ColdBudget {
        font_loads: 300,
        ..ColdBudget::default()
    });
    assert!(!drain_out.has_pending);
    app.tree_mut().set_node_svg_src(svg_node, svg_uri);
    let svg_out = app.run_cold(ColdBudget {
        decode_applies: 1,
        ..ColdBudget::default()
    });
    assert_eq!(svg_out.decodes_applied, 1);
    app.commit(t_half, &mut commit);
    assert!(
        commit
            .scene
            .primitives
            .iter()
            .any(|p| matches!(p, DrawPrimitive::CanvasBatch { .. }))
    );
}
