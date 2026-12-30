#![cfg(test)]
//! Render-vs-hit-test geometry parity tests for compositor animations across non-commuting
//! matrices, promoted overflow clips, hoisted clips, `fixed`/`sticky`/Top-Layer, and `preserve-3d`.

use krui::{FrameCommit, HostInputEvent, HostedApp};
use krui_core::{CoreApp, ElementRoleFlags};
use krui_scene::{
    AnimCurve, AnimTarget, CompositorAnimSpec, DrawPrimitive, LayerExtras, LayerId, PaintScene,
    ResolvedClipPath, apply_compositor_anims_to_scene,
};
use krui_style::{Affine2, ClipFillRule, Color, LayoutRect, Mat4};
use krui_ui_types::{PointerButton, Size, Timestamp};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn click_at(app: &mut CoreApp, x: f32, y: f32, at: Timestamp) {
    app.note_presented(at);
    drop(app.input(HostInputEvent::PointerButton {
        x,
        y,
        button: PointerButton::Primary,
        pressed: true,
        mods: krui_ui_types::Mods::default(),
        now: at,
    }));
    drop(app.input(HostInputEvent::PointerButton {
        x,
        y,
        button: PointerButton::Primary,
        pressed: false,
        mods: krui_ui_types::Mods::default(),
        now: at,
    }));
}

fn find_box_by_bg(scene: &PaintScene, target: Color) -> Option<(usize, Affine2, bool)> {
    scene.primitives.iter().enumerate().find_map(|(i, p)| {
        if let DrawPrimitive::StyledBox {
            background_color,
            transform,
            clip,
            ..
        } = p
            && *background_color == target
        {
            Some((i, *transform, clip.is_some()))
        } else {
            None
        }
    })
}

fn prev_local_clip_tag(scene: &PaintScene, before_idx: usize) -> Option<Option<LayerId>> {
    scene
        .primitives
        .iter()
        .enumerate()
        .take(before_idx)
        .rev()
        .find_map(|(i, p)| match p {
            DrawPrimitive::PushLayer {
                extras: Some(ex), ..
            } if ex.local_clip.is_some() => Some(scene.prim_layer_ids.get(i).copied().flatten()),
            _ => None,
        })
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

fn add_box(
    tree: &mut krui_core::ViewTree,
    parent: Option<krui_ui_types::NodeId>,
    style: &str,
) -> krui_ui_types::NodeId {
    let id = tree.create_element_node(parent, "div", None, None, ElementRoleFlags::NONE);
    tree.set_inline_style(id, style);
    id
}

fn add_btn(
    tree: &mut krui_core::ViewTree,
    parent: krui_ui_types::NodeId,
    style: &str,
    hits: &Arc<AtomicU32>,
) -> krui_ui_types::NodeId {
    let id = tree.create_element_node(Some(parent), "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_inline_style(id, style);
    let c = Arc::clone(hits);
    tree.set_on_click(id, move || {
        c.fetch_add(1, Ordering::Relaxed);
    });
    id
}

#[test]
fn non_commuting_scaled_scroller_and_rotated_child_render_hit_parity() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    krui::reset_reactive_runtime();
    let mut app = CoreApp::new();
    let k_hits = Arc::new(AtomicU32::new(0));
    let r_hits = Arc::new(AtomicU32::new(0));
    let (k_c, r_c) = (Arc::clone(&k_hits), Arc::clone(&r_hits));
    let (sc1, sc2, rot_btn) = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        tree.set_inline_style(root, "width: 400px; height: 400px;");
        let sc1 = tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
        tree.set_inline_style(
            sc1,
            "position: absolute; left: 0px; top: 0px; width: 180px; height: 260px; overflow: scroll; transform-origin: 0 0;",
        );
        add_box(tree, Some(sc1), "width: 1px; height: 400px;");
        let k = tree.create_element_node(Some(sc1), "button", None, None, ElementRoleFlags::BUTTON);
        tree.set_inline_style(
            k,
            "position: absolute; left: 0px; top: 100px; width: 60px; height: 20px; background-color: rgb(20, 180, 90);",
        );
        tree.set_on_click(k, move || {
            k_c.fetch_add(1, Ordering::Relaxed);
        });
        let sc2 = tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
        tree.set_inline_style(
            sc2,
            "position: absolute; left: 200px; top: 0px; width: 180px; height: 260px; overflow: scroll;",
        );
        add_box(tree, Some(sc2), "width: 1px; height: 400px;");
        let rb =
            tree.create_element_node(Some(sc2), "button", None, None, ElementRoleFlags::BUTTON);
        tree.set_inline_style(
            rb,
            "position: absolute; left: 20px; top: 40px; width: 40px; height: 20px; background-color: rgb(220, 40, 180);",
        );
        tree.set_on_click(rb, move || {
            r_c.fetch_add(1, Ordering::Relaxed);
        });
        (sc1, sc2, rb)
    });

    app.resize(Size::new(400.0, 400.0), 1.0);
    let mut commit = FrameCommit::with_capacity(400, 400, Color::TRANSPARENT, 64);
    let t_half = Timestamp::from_micros(500_000);
    for spec in [
        linear_anim(LayerId(sc1.index), AnimTarget::ScaleY, 1.0, 3.0),
        linear_anim(
            LayerId::scroll_content(sc1.index),
            AnimTarget::ScrollY,
            0.0,
            100.0,
        ),
        linear_anim(
            LayerId::scroll_content(sc2.index),
            AnimTarget::ScrollY,
            0.0,
            100.0,
        ),
        linear_anim(LayerId(rot_btn.index), AnimTarget::TranslateX, 0.0, 1040.0),
        linear_anim(LayerId(rot_btn.index), AnimTarget::TranslateY, 0.0, 320.0),
        linear_anim(
            LayerId(rot_btn.index),
            AnimTarget::RotateRad,
            0.0,
            2.0 * std::f32::consts::PI,
        ),
    ] {
        app.tree_mut().start_compositor_anim(spec);
    }
    app.commit(t_half, &mut commit);
    let mut composed = PaintScene::new(400, 400, Color::TRANSPARENT);
    let _ = apply_compositor_anims_to_scene(
        &commit.scene,
        &mut composed,
        &commit.layers,
        &commit.anims,
        t_half,
    );

    // Scroller sc1: ScaleY(2) * T(0, -50) maps y=100..120 to y=100..140 (NOT 150..190).
    let (_, k_tx, _) = find_box_by_bg(&composed, Color::rgb(20, 180, 90)).expect("k box");
    let (_, ky0) = k_tx.transform_point(0.0, 100.0);
    let (_, ky1) = k_tx.transform_point(0.0, 120.0);
    assert!((ky0 - 100.0).abs() < 1e-2 && (ky1 - 140.0).abs() < 1e-2);
    click_at(&mut app, 20.0, 120.0, t_half);
    assert_eq!(k_hits.load(Ordering::Relaxed), 1, "hit scaled+scrolled K");
    click_at(&mut app, 20.0, 160.0, t_half);
    assert_eq!(k_hits.load(Ordering::Relaxed), 1, "miss reversed K pos");

    // Rotated child inside scrolled sc2: center (240, 50) -> R(PI) -> (-240, -50)
    // -> T(520, 160) -> (280, 110) -> parent T(0, -50) -> (280, 60).
    let (_, r_tx, _) = find_box_by_bg(&composed, Color::rgb(220, 40, 180)).expect("r box");
    let (rx, ry) = r_tx.transform_point(240.0, 50.0);
    assert!((rx - 280.0).abs() < 1e-2 && (ry - 60.0).abs() < 1e-2);
    click_at(&mut app, 280.0, 60.0, t_half);
    assert_eq!(r_hits.load(Ordering::Relaxed), 1, "hit rotated+scrolled R");
    click_at(&mut app, 280.0, 160.0, t_half);
    assert_eq!(r_hits.load(Ordering::Relaxed), 1, "miss flipped-sign R");
}

#[test]
fn animated_parent_promotes_overflow_clip_and_updates_clip_path_perspective() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    krui::reset_reactive_runtime();
    let mut app = CoreApp::new();
    let parent = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        let root = add_box(tree, None, "width: 400px; height: 200px;");
        let a = add_box(
            tree,
            Some(root),
            "position: absolute; left: 0px; top: 0px; width: 120px; height: 100px;",
        );
        let c = add_box(
            tree,
            Some(a),
            "position: absolute; left: 0px; top: 0px; width: 100px; height: 80px; overflow: hidden;",
        );
        add_box(
            tree,
            Some(c),
            "position: absolute; left: 10px; top: 10px; width: 40px; height: 20px; background-color: rgb(10, 120, 240);",
        );
        a
    });
    app.resize(Size::new(400.0, 200.0), 1.0);
    let t_half = Timestamp::from_micros(500_000);
    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId(parent.index),
        AnimTarget::TranslateX,
        0.0,
        200.0,
    ));
    let mut commit = FrameCommit::with_capacity(400, 200, Color::TRANSPARENT, 64);
    app.commit(t_half, &mut commit);
    let (_, _, k_has_clip) = find_box_by_bg(&commit.scene, Color::rgb(10, 120, 240)).expect("k");
    assert!(!k_has_clip, "flat clip must be promoted to local_clip");
    let mut composed = PaintScene::new(400, 200, Color::TRANSPARENT);
    let _ = apply_compositor_anims_to_scene(
        &commit.scene,
        &mut composed,
        &commit.layers,
        &commit.anims,
        t_half,
    );
    let local_clip_tx = composed
        .primitives
        .iter()
        .enumerate()
        .find_map(|(i, p)| match p {
            DrawPrimitive::PushLayer {
                extras: Some(ex), ..
            } if ex.local_clip.is_some() => {
                assert_eq!(
                    commit.scene.prim_layer_ids.get(i).copied().flatten(),
                    Some(LayerId(parent.index))
                );
                ex.local_clip.map(|lc| lc.2.tx)
            }
            _ => None,
        });
    assert_eq!(local_clip_tx, Some(100.0));

    let rect = LayoutRect {
        x: 0.0,
        y: 0.0,
        width: 50.0,
        height: 50.0,
    };
    let mut layer = DrawPrimitive::PushLayer {
        bounds: rect,
        clip: None,
        opacity: 1.0,
        extras: Some(Arc::new(LayerExtras {
            local_clip: Some((rect, [0.0; 4], Affine2::IDENTITY)),
            clip_path: Some(ResolvedClipPath {
                fill_rule: ClipFillRule::NonZero,
                segments: Arc::from([]),
                transform: Affine2::IDENTITY,
            }),
            perspective: Some((rect, Mat4::IDENTITY)),
            filter: krui_style::CssFilterEffect::IDENTITY,
        })),
    };
    layer.apply_compositor_delta(Affine2::translation(40.0, 10.0), 0.5);
    if let DrawPrimitive::PushLayer {
        bounds,
        opacity,
        extras: Some(ex),
        ..
    } = layer
    {
        assert!((bounds.x - 40.0).abs() < 1e-3 && (bounds.y - 10.0).abs() < 1e-3);
        assert!((opacity - 0.5).abs() < 1e-3);
        assert_eq!(ex.local_clip.map(|lc| lc.2.tx), Some(40.0));
        assert_eq!(ex.clip_path.as_ref().map(|c| c.transform.tx), Some(40.0));
        assert_eq!(ex.perspective.map(|p| p.1.0[12]), Some(40.0));
    } else {
        panic!("expected PushLayer");
    }
}

#[test]
fn deferred_z_neg_hoisted_clip_and_animated_ancestor_hoisted_clip() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    krui::reset_reactive_runtime();
    let mut app = CoreApp::new();
    let (sc, anim_a) = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        let root = add_box(
            tree,
            None,
            "width: 400px; height: 260px; overflow: hidden; border-radius: 16px;",
        );
        add_box(
            tree,
            Some(root),
            "position: relative; z-index: -1; width: 10px; height: 10px;",
        );
        let sc = add_box(
            tree,
            Some(root),
            "position: relative; width: 200px; height: 80px; overflow: scroll; border-radius: 8px; background-color: rgb(12, 22, 32);",
        );
        tree.set_static_text(sc, "scroll-text");
        add_box(
            tree,
            Some(sc),
            "position: absolute; left: 10px; top: 10px; width: 60px; height: 20px; background-color: rgb(240, 100, 20);",
        );
        let a = add_box(
            tree,
            Some(root),
            "position: absolute; left: 0px; top: 120px; width: 140px; height: 90px;",
        );
        let c = add_box(
            tree,
            Some(a),
            "position: relative; width: 120px; height: 80px; overflow: hidden; border-radius: 8px;",
        );
        add_box(
            tree,
            Some(c),
            "position: absolute; z-index: 1; left: 10px; top: 10px; width: 40px; height: 20px; background-color: rgb(80, 240, 120);",
        );
        (sc, a)
    });
    app.resize(Size::new(400.0, 260.0), 1.0);
    let t_half = Timestamp::from_micros(500_000);
    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId::scroll_content(sc.index),
        AnimTarget::ScrollY,
        0.0,
        80.0,
    ));
    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId(anim_a.index),
        AnimTarget::TranslateX,
        0.0,
        200.0,
    ));
    let mut commit = FrameCommit::with_capacity(400, 260, Color::TRANSPARENT, 64);
    app.commit(t_half, &mut commit);
    let sc_text_tag = commit
        .scene
        .primitives
        .iter()
        .enumerate()
        .find_map(|(i, p)| {
            matches!(p, DrawPrimitive::TextGlyphs { .. })
                .then(|| commit.scene.prim_layer_ids.get(i).copied().flatten())
        });
    assert_eq!(
        sc_text_tag,
        Some(Some(LayerId::scroll_content(sc.index))),
        "deferred non-SC scroller self text must carry scroll_content tag"
    );
    let (sc_abs_i, _, _) =
        find_box_by_bg(&commit.scene, Color::rgb(240, 100, 20)).expect("sc_abs box");
    assert_eq!(
        commit.scene.prim_layer_ids.get(sc_abs_i).copied().flatten(),
        Some(LayerId::scroll_content(sc.index)),
        "PositionedNonSc inside scroller must scroll"
    );
    assert_eq!(
        prev_local_clip_tag(&commit.scene, sc_abs_i),
        Some(None),
        "scroller hoisted clip must not scroll"
    );

    let (z_i, _, _) = find_box_by_bg(&commit.scene, Color::rgb(80, 240, 120)).expect("z box");
    assert_eq!(
        commit.scene.prim_layer_ids.get(z_i).copied().flatten(),
        Some(LayerId(anim_a.index))
    );
    assert_eq!(
        prev_local_clip_tag(&commit.scene, z_i),
        Some(Some(LayerId(anim_a.index))),
        "animated ancestor hoisted clip must move with z-index child"
    );
}

#[test]
fn fixed_sticky_and_preserve3d_flat2d_compositor_parity() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    krui::reset_reactive_runtime();
    let mut app = CoreApp::new();
    let (fixed_hits, sticky_hits, p3d_hits) = (
        Arc::new(AtomicU32::new(0)),
        Arc::new(AtomicU32::new(0)),
        Arc::new(AtomicU32::new(0)),
    );
    let (sc, a2, st_sc, btn3d) = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        let root = add_box(tree, None, "width: 400px; height: 300px;");
        let sc = add_box(
            tree,
            Some(root),
            "position: absolute; left: 0px; top: 0px; width: 200px; height: 100px; overflow: scroll;",
        );
        let a2 = add_box(tree, Some(sc), "width: 200px; height: 400px;");
        add_btn(
            tree,
            a2,
            "position: fixed; left: 10px; top: 110px; width: 50px; height: 20px; background-color: rgb(250, 20, 20);",
            &fixed_hits,
        );
        let st_sc = add_box(
            tree,
            Some(root),
            "position: absolute; left: 220px; top: 0px; width: 160px; height: 120px; overflow: scroll;",
        );
        let st_tall = add_box(tree, Some(st_sc), "width: 160px; height: 400px;");
        add_btn(
            tree,
            st_tall,
            "position: sticky; top: 0px; left: 10px; margin-top: 40px; width: 50px; height: 20px; background-color: rgb(20, 250, 20);",
            &sticky_hits,
        );
        let p3d = add_box(
            tree,
            Some(root),
            "position: absolute; left: 0px; top: 150px; width: 300px; height: 60px; transform-style: preserve-3d; perspective: 400px;",
        );
        let b3d = add_btn(
            tree,
            p3d,
            "position: absolute; left: 10px; top: 10px; width: 40px; height: 20px; background-color: rgb(40, 200, 250);",
            &p3d_hits,
        );
        (sc, a2, st_sc, b3d)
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
        linear_anim(LayerId(a2.index), AnimTarget::TranslateX, 0.0, 200.0),
        linear_anim(
            LayerId::scroll_content(st_sc.index),
            AnimTarget::ScrollY,
            0.0,
            100.0,
        ),
        linear_anim(LayerId(btn3d.index), AnimTarget::TranslateX, 0.0, 200.0),
    ] {
        app.tree_mut().start_compositor_anim(spec);
    }
    let mut commit = FrameCommit::with_capacity(400, 300, Color::TRANSPARENT, 64);
    app.commit(t_half, &mut commit);
    let (fx_i, _, fx_clipped) =
        find_box_by_bg(&commit.scene, Color::rgb(250, 20, 20)).expect("fixed");
    assert_eq!(
        commit.scene.prim_layer_ids.get(fx_i).copied().flatten(),
        Some(LayerId(a2.index).with_fixed_no_scroll()),
        "S->A2->F must keep A2 transform and skip S scroll"
    );
    assert!(!fx_clipped, "fixed must escape scroller ForcePromote clip");
    let mut composed = PaintScene::new(400, 300, Color::TRANSPARENT);
    let _ = apply_compositor_anims_to_scene(
        &commit.scene,
        &mut composed,
        &commit.layers,
        &commit.anims,
        t_half,
    );
    let (_, fx_tx, _) = find_box_by_bg(&composed, Color::rgb(250, 20, 20)).expect("fx composed");
    assert!((fx_tx.tx - 100.0).abs() < 1e-2 && fx_tx.ty.abs() < 1e-2);
    click_at(&mut app, 130.0, 120.0, t_half);
    assert_eq!(fixed_hits.load(Ordering::Relaxed), 1, "fixed shifted X hit");
    click_at(&mut app, 30.0, 120.0, t_half);
    assert_eq!(fixed_hits.load(Ordering::Relaxed), 1, "fixed stale X miss");
    // Sticky on its own scroller bakes ScrollY=100 and clamps to top: 0px (y=0..20).
    click_at(&mut app, 240.0, 10.0, t_half);
    assert_eq!(
        sticky_hits.load(Ordering::Relaxed),
        1,
        "sticky clamped hit y=0..20"
    );
    click_at(&mut app, 240.0, 50.0, t_half);
    assert_eq!(sticky_hits.load(Ordering::Relaxed), 1, "sticky miss y=50");
    click_at(&mut app, 130.0, 170.0, t_half);
    assert_eq!(p3d_hits.load(Ordering::Relaxed), 1, "Flat2D hit x=130");
    click_at(&mut app, 30.0, 170.0, t_half);
    assert_eq!(p3d_hits.load(Ordering::Relaxed), 1, "Flat2D miss x=30");
}

#[test]
fn top_layer_dialog_ignores_animated_ancestor_in_render_and_hit_test() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    krui::reset_reactive_runtime();
    let mut app = CoreApp::new();
    let dlg_hits = Arc::new(AtomicU32::new(0));
    let anim_dlg_parent = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        let root = add_box(tree, None, "width: 400px; height: 300px;");
        let ap = add_box(
            tree,
            Some(root),
            "position: absolute; left: 0px; top: 220px; width: 100px; height: 40px;",
        );
        let dlg = tree.create_element_node(Some(ap), "dialog", None, None, ElementRoleFlags::NONE);
        tree.set_node_attr(dlg, "open", "true");
        tree.set_node_attr(dlg, "modal", "true");
        tree.set_inline_style(
            dlg,
            "position: fixed; left: 220px; top: 10px; width: 120px; height: 60px;",
        );
        add_btn(
            tree,
            dlg,
            "position: absolute; left: 10px; top: 10px; width: 50px; height: 20px; background-color: rgb(250, 220, 20);",
            &dlg_hits,
        );
        ap
    });
    app.resize(Size::new(400.0, 300.0), 1.0);
    let (t0, t_half) = (Timestamp(0), Timestamp::from_micros(500_000));
    app.tree_mut().start_compositor_anim(CompositorAnimSpec {
        layer_id: LayerId(anim_dlg_parent.index),
        target: AnimTarget::TranslateX,
        start_at: t0,
        duration_us: 1_000_000,
        from: 0.0,
        to: 100.0,
        curve: AnimCurve::Linear,
    });
    let mut commit = FrameCommit::with_capacity(400, 300, Color::TRANSPARENT, 64);
    app.commit(t_half, &mut commit);
    let (dl_i, _, _) = find_box_by_bg(&commit.scene, Color::rgb(250, 220, 20)).expect("dlg btn");
    assert_eq!(
        commit.scene.prim_layer_ids.get(dl_i).copied().flatten(),
        None
    );

    // Dialog sits in Top Layer at base x=230..280, y=20..40.
    click_at(&mut app, 250.0, 30.0, t_half);
    assert_eq!(dlg_hits.load(Ordering::Relaxed), 1, "dialog base hit");
    click_at(&mut app, 300.0, 30.0, t_half);
    assert_eq!(dlg_hits.load(Ordering::Relaxed), 1, "dialog shifted miss");
}

#[test]
fn fast_patch_push_layer_opacity_perspective_and_hoisted_scroll_clip() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    krui::reset_reactive_runtime();
    let t_half = Timestamp::from_micros(500_000);
    let mut app = CoreApp::new();
    let p3d_hits = Arc::new(AtomicU32::new(0));
    let (card, sc) = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        tree.set_damage_tracking_mode(krui_ui_types::DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 32,
        });
        let root = add_box(tree, None, "width: 400px; height: 300px;");
        let card = add_box(
            tree,
            Some(root),
            "position: absolute; left: 0px; top: 0px; width: 60px; height: 30px; background-color: rgb(30, 80, 160);",
        );
        let sc = add_box(
            tree,
            Some(root),
            "position: absolute; left: 0px; top: 50px; width: 200px; height: 100px; overflow: scroll;",
        );
        let c = add_box(
            tree,
            Some(sc),
            "width: 160px; height: 80px; overflow: hidden; border-radius: 6px;",
        );
        add_box(
            tree,
            Some(c),
            "position: relative; left: 10px; top: 10px; width: 40px; height: 20px; background-color: rgb(90, 190, 40);",
        );
        let btn = add_btn(
            tree,
            root,
            "position: absolute; left: 20px; top: 180px; width: 80px; height: 40px; transform: perspective(400px) rotateY(30deg); background-color: rgb(180, 90, 240);",
            &p3d_hits,
        );
        tree.start_compositor_anim(linear_anim(LayerId(card.index), AnimTarget::TranslateX, 0.0, 200.0));
        tree.start_compositor_anim(linear_anim(LayerId::scroll_content(sc.index), AnimTarget::ScrollY, 0.0, 120.0));
        tree.start_compositor_anim(linear_anim(LayerId(btn.index), AnimTarget::TranslateX, 0.0, 200.0));
        (card, sc)
    });
    app.resize(Size::new(400.0, 300.0), 1.0);
    let mut commit = FrameCommit::with_capacity(400, 300, Color::TRANSPARENT, 64);
    app.commit(t_half, &mut commit);
    app.with_tree_reactive(|tree| {
        tree.reset_perf_scene_stats();
        tree.set_inline_style(
            card,
            "position: absolute; left: 0px; top: 0px; width: 60px; height: 30px; background-color: rgb(30, 80, 160); box-shadow: 0px 4px 8px rgb(0, 0, 0);",
        );
    });
    app.commit(t_half, &mut commit);
    let (card_i, _, _) = find_box_by_bg(&commit.scene, Color::rgb(30, 80, 160)).expect("card");
    assert_eq!(
        commit.scene.prim_layer_ids.get(card_i).copied().flatten(),
        Some(LayerId(card.index))
    );
    let (r_i, _, _) = find_box_by_bg(&commit.scene, Color::rgb(90, 190, 40)).expect("r");
    assert_eq!(
        prev_local_clip_tag(&commit.scene, r_i),
        Some(Some(LayerId::scroll_content(sc.index)))
    );
    click_at(&mut app, 160.0, 200.0, t_half);
    assert_eq!(
        p3d_hits.load(Ordering::Relaxed),
        1,
        "projected 3D shifted hit"
    );
    click_at(&mut app, 60.0, 200.0, t_half);
    assert_eq!(
        p3d_hits.load(Ordering::Relaxed),
        1,
        "projected 3D stale miss"
    );
    verify_push_layer_dedup_and_nonfinite_guard(t_half);
}

fn plain_box(rect: LayoutRect, background_color: Color) -> DrawPrimitive {
    DrawPrimitive::StyledBox {
        rect,
        clip: None,
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        corner_radii: [0.0; 4],
        effects: None,
    }
}

fn verify_push_layer_dedup_and_nonfinite_guard(t_half: Timestamp) {
    let rect = LayoutRect {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 100.0,
    };
    let mut base = PaintScene::new(200, 200, Color::TRANSPARENT);
    base.primitives.extend([
        DrawPrimitive::PushLayer {
            bounds: rect,
            clip: None,
            opacity: 1.0,
            extras: None,
        },
        plain_box(rect, Color::WHITE),
        DrawPrimitive::PopLayer,
        DrawPrimitive::PushLayer {
            bounds: rect,
            clip: None,
            opacity: 1.0,
            extras: Some(Arc::new(LayerExtras {
                perspective: Some((rect, Mat4::IDENTITY)),
                ..LayerExtras::default()
            })),
        },
        plain_box(rect, Color::BLACK),
        DrawPrimitive::PopLayer,
    ]);
    base.prim_layer_ids = vec![
        Some(LayerId(1)),
        Some(LayerId(1)),
        None,
        Some(LayerId(2)),
        Some(LayerId(2)),
        None,
    ];
    let mut anims = krui_scene::CompositorAnimBatch::default();
    anims.upsert(linear_anim(LayerId(1), AnimTarget::Opacity, 1.0, 0.0));
    anims.upsert(linear_anim(LayerId(2), AnimTarget::TranslateX, 0.0, 200.0));
    let mut out = PaintScene::new(200, 200, Color::TRANSPARENT);
    let _ = apply_compositor_anims_to_scene(
        &base,
        &mut out,
        &krui_scene::LayerPropsTable::default(),
        &anims,
        t_half,
    );
    let DrawPrimitive::PushLayer {
        opacity: op_layer, ..
    } = &out.primitives[0]
    else {
        panic!("push 0");
    };
    let DrawPrimitive::StyledBox {
        opacity: op_child, ..
    } = &out.primitives[1]
    else {
        panic!("child 1");
    };
    assert!((*op_layer - 0.5).abs() < 1e-3 && (*op_child - 1.0).abs() < 1e-3);
    let DrawPrimitive::PushLayer {
        bounds: pb,
        extras: Some(ex),
        ..
    } = &out.primitives[3]
    else {
        panic!("push 3");
    };
    let DrawPrimitive::StyledBox { transform: pt, .. } = &out.primitives[4] else {
        panic!("child 4");
    };
    assert!(
        (pb.x - 100.0).abs() < 1e-3
            && (ex.perspective.expect("p").1.0[12] - 100.0).abs() < 1e-3
            && pt.tx.abs() < 1e-3
    );
    let mut nan_layer = out.primitives[3].clone();
    nan_layer.apply_compositor_delta(
        Affine2 {
            a: f32::NAN,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx: f32::INFINITY,
            ty: 0.0,
        },
        f32::NAN,
    );
    if let DrawPrimitive::PushLayer {
        bounds, opacity, ..
    } = nan_layer
    {
        assert!(
            bounds.x.is_finite()
                && bounds.y.is_finite()
                && bounds.width.is_finite()
                && bounds.height.is_finite()
                && opacity.is_finite()
        );
    }
}
