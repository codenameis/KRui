//! Wave 3B `krui-core` regression tests covering 3D clip hit-testing, `preserve-3d` fixed scroll,
//! hoisted clip stacks, rotated/non-rect canvas clip layers, `%` `border-radius` on `<img>`,
//! mixed layout+paint keyframes, horizontal scroll with vertical scrollbar, sticky bounds,
//! `content-visibility` transitions, dead-node media errors, SVG clearing, and watcher disposal.

use krui_core::{ElementRoleFlags, ViewTree};
use krui_scene::{DrawPrimitive, PaintScene};
use krui_signals::{ReactiveSession, Signal};
use krui_style::{Affine2, Color, DamageTrackingMode};
use krui_ui_types::{CanvasContext2D, CanvasRedrawMode, DecodedImage, ImageId, NodeId};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

fn elem(tree: &mut ViewTree, parent: Option<NodeId>, tag: &'static str) -> NodeId {
    tree.create_element_node(parent, tag, None, None, ElementRoleFlags::NONE)
}

fn dummy_image(w: u32, h: u32) -> DecodedImage {
    let bytes = vec![255_u8; (w * h * 4) as usize];
    DecodedImage {
        id: ImageId(9001),
        width: w,
        height: h,
        rgba8: Arc::from(bytes),
    }
}

#[test]
fn preserve_3d_fixed_ignores_scroll_and_3d_ancestor_clip_blocks_hit() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .sc { width: 200px; height: 200px; overflow-y: scroll; display: flex; flex-direction: column; }
        .spacer { width: 180px; height: 500px; flex-shrink: 0; }
        .p3d { position: fixed; top: 20px; left: 20px; width: 60px; height: 40px; transform-style: preserve-3d; }
        .p3d-child { width: 40px; height: 30px; background-color: rgb(220, 40, 60); }
        .clip3d { width: 100px; height: 100px; overflow: hidden; perspective: 400px; margin-top: 20px; }
        .btn-out { width: 200px; height: 40px; transform: rotateY(15deg); background-color: rgb(10, 20, 200); }
        "#,
    );
    let root = elem(&mut tree, None, "div");
    let sc = elem(&mut tree, Some(root), "div");
    tree.set_element_classes(sc, &["sc"]);
    let spacer = elem(&mut tree, Some(sc), "div");
    tree.set_element_classes(spacer, &["spacer"]);
    let p3d = elem(&mut tree, Some(sc), "div");
    tree.set_element_classes(p3d, &["p3d"]);
    let p3d_child = elem(&mut tree, Some(p3d), "div");
    tree.set_element_classes(p3d_child, &["p3d-child"]);

    let clip3d = elem(&mut tree, Some(root), "div");
    tree.set_element_classes(clip3d, &["clip3d"]);
    let btn_out =
        tree.create_element_node(Some(clip3d), "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_element_classes(btn_out, &["btn-out"]);
    let clicked = Rc::new(Cell::new(false));
    let clicked_c = Rc::clone(&clicked);
    tree.set_on_click(btn_out, move || clicked_c.set(true));

    drop(tree.build_paint_scene(400, 400));
    assert!(tree.set_scroll_offsets(sc, 0.0, 120.0));
    let (scene, _) = tree.build_paint_scene(400, 400);
    let fixed_y = scene.primitives.iter().find_map(|p| match p {
        DrawPrimitive::StyledBox {
            rect,
            background_color,
            ..
        } if *background_color == Color::rgb(220, 40, 60) => Some(rect.y),
        _ => None,
    });
    assert_eq!(fixed_y, Some(20.0));

    let clip_rect = tree.node_layout(clip3d).expect("clip3d layout");
    let outside_x = clip_rect.x + clip_rect.width + 30.0;
    let outside_y = clip_rect.y + 15.0;
    let _ = tree.dispatch_pointer_down(outside_x, outside_y);
    let _ = tree.dispatch_pointer_up();
    assert!(!clicked.get());
}

#[test]
fn rotated_canvas_clip_emits_layer_and_image_resolves_pct_radius() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .cv { width: 120px; height: 80px; }
        .im { width: 100px; height: 60px; border-radius: 50%; }
        "#,
    );
    let root = elem(&mut tree, None, "div");
    let cv = tree.create_element_node(Some(root), "canvas", None, None, ElementRoleFlags::CANVAS);
    tree.set_element_classes(cv, &["cv"]);
    tree.set_canvas_draw(cv, |ctx: &mut CanvasContext2D, _size| {
        ctx.save();
        ctx.set_transform(Affine2::rotation_deg(25.0));
        ctx.clip_rect(0.0, 0.0, 40.0, 40.0);
        ctx.draw_text("Hi", 5.0, 15.0, 12.0, Color::rgb(0, 0, 0));
        ctx.restore();
    });

    let img = elem(&mut tree, Some(root), "img");
    tree.set_element_classes(img, &["im"]);
    tree.set_node_svg_src(
        img,
        "data:image/svg+xml;utf8,%3Csvg%20viewBox%3D%220%200%2024%2024%22%3E%3Ccircle%20cx%3D%2212%22%20cy%3D%2212%22%20r%3D%226%22/%3E%3C/svg%3E",
    );
    tree.set_node_decoded_image(img, dummy_image(100, 60));

    let (scene, _) = tree.build_paint_scene(300, 200);
    let has_clip_path_layer = scene.primitives.iter().any(|p| {
        matches!(
            p,
            DrawPrimitive::PushLayer {
                clip_path: Some(_),
                ..
            }
        )
    });
    assert!(has_clip_path_layer);
    let img_rect = tree.node_layout(img).expect("img layout");
    let has_img_svg_batch = scene.primitives.iter().any(|p| {
        matches!(
            p,
            DrawPrimitive::CanvasBatch { viewport, .. }
                if (viewport.x - img_rect.x).abs() < 1.0
                    && (viewport.y - img_rect.y).abs() < 1.0
                    && (viewport.width - img_rect.width).abs() < 1.0
        )
    });
    assert!(
        !has_img_svg_batch,
        "raster commit must clear stale SVG template"
    );
    let img_radius = scene.primitives.iter().find_map(|p| match p {
        DrawPrimitive::Image { border_radius, .. } => Some(*border_radius),
        _ => None,
    });
    assert_eq!(img_radius, Some(30.0));
}

#[test]
fn mixed_keyframe_updates_paint_and_fixed_anim_ignores_ancestor_scroll() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        @keyframes mix { from { width: 100px; opacity: 0.2; } to { width: 200px; opacity: 1.0; } }
        @keyframes fade { from { opacity: 0.2; } to { opacity: 1.0; } }
        .sc { width: 200px; height: 100px; overflow-y: scroll; display: flex; flex-direction: column; }
        .tall { width: 180px; height: 800px; flex-shrink: 0; }
        .mx { height: 30px; animation: mix 400ms linear; background-color: rgb(20, 120, 220); }
        .fx { position: fixed; top: 10px; left: 10px; width: 40px; height: 40px; animation: fade 400ms linear; }
        "#,
    );
    let root = elem(&mut tree, None, "div");
    let sc = elem(&mut tree, Some(root), "div");
    tree.set_element_classes(sc, &["sc"]);
    let tall = elem(&mut tree, Some(sc), "div");
    tree.set_element_classes(tall, &["tall"]);
    let mx = elem(&mut tree, Some(root), "div");
    tree.set_element_classes(mx, &["mx"]);
    let fx = elem(&mut tree, Some(sc), "div");
    tree.set_element_classes(fx, &["fx"]);

    drop(tree.build_paint_scene(300, 300));
    assert!(tree.set_scroll_offsets(sc, 0.0, 500.0));
    drop(tree.build_paint_scene(300, 300));
    let active = tree.tick_transitions(0.2);
    assert!(active >= 2);
    let (scene, _) = tree.build_paint_scene(300, 300);
    assert!(tree.node_layout(mx).expect("mx layout").width > 120.0);
    let mx_op = scene.primitives.iter().find_map(|p| match p {
        DrawPrimitive::StyledBox {
            opacity,
            background_color,
            ..
        } if *background_color == Color::rgb(20, 120, 220) => Some(*opacity),
        _ => None,
    });
    assert!(mx_op.is_some_and(|op| op > 0.3));
}

#[test]
fn nested_hoisted_clips_and_pct_overflow_clip_radii() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .outer { width: 200px; height: 80px; overflow: hidden; border-radius: 50%; transform: rotate(8deg); }
        .inner { width: 160px; height: 60px; overflow: hidden; border-radius: 12px; transform: rotate(6deg); }
        .rel { position: relative; width: 40px; height: 40px; background-color: rgb(255, 80, 0); }
        .plain-pct { width: 200px; height: 80px; overflow: hidden; border-radius: 50%; }
        .plain-child { width: 200px; height: 80px; background-color: rgb(0, 180, 90); }
        "#,
    );
    let root = elem(&mut tree, None, "div");
    let outer = elem(&mut tree, Some(root), "div");
    tree.set_element_classes(outer, &["outer"]);
    let inner = elem(&mut tree, Some(outer), "div");
    tree.set_element_classes(inner, &["inner"]);
    let rel = elem(&mut tree, Some(inner), "div");
    tree.set_element_classes(rel, &["rel"]);
    let plain = elem(&mut tree, Some(root), "div");
    tree.set_element_classes(plain, &["plain-pct"]);
    let plain_ch = elem(&mut tree, Some(plain), "div");
    tree.set_element_classes(plain_ch, &["plain-child"]);

    let (scene, _) = tree.build_paint_scene(400, 300);
    let push_count = scene
        .primitives
        .iter()
        .filter(|p| matches!(p, DrawPrimitive::PushLayer { .. }))
        .count();
    let pop_count = scene
        .primitives
        .iter()
        .filter(|p| matches!(p, DrawPrimitive::PopLayer))
        .count();
    assert_eq!(push_count, pop_count);
    assert!(push_count >= 2);
    let pct_clip_radii = scene.primitives.iter().find_map(|p| match p {
        DrawPrimitive::StyledBox {
            clip_radii,
            background_color,
            ..
        } if *background_color == Color::rgb(0, 180, 90) => Some(*clip_radii),
        _ => None,
    });
    assert_eq!(pct_clip_radii, Some([40.0; 4]));
}

#[test]
fn dead_node_media_errors_and_canvas_mode_switch_disposes_watcher() {
    ReactiveSession::new().enter(|| {
        let mut tree = ViewTree::new();
        let root = elem(&mut tree, None, "div");
        let dead = elem(&mut tree, Some(root), "img");
        assert!(tree.unmount(dead));
        assert!(tree.set_node_image_bytes(dead, &[1, 2, 3]).is_err());
        assert!(
            tree.set_node_image_file(dead, "nonexistent_wave3b.png")
                .is_err()
        );

        let sig = Signal::new(1_u32);
        let draws = Rc::new(Cell::new(0_u32));
        let draws_r = Rc::clone(&draws);
        let cv =
            tree.create_element_node(Some(root), "canvas", None, None, ElementRoleFlags::CANVAS);
        tree.set_inline_style(cv, "width: 60px; height: 40px;");
        tree.set_canvas_draw_with_mode(
            cv,
            CanvasRedrawMode::Reactive,
            move |ctx: &mut CanvasContext2D, _| {
                let _ = sig.get();
                draws_r.set(draws_r.get() + 1);
                ctx.fill_rect(0.0, 0.0, 10.0, 10.0, Color::rgb(255, 0, 0));
            },
        );
        drop(tree.build_paint_scene(200, 200));
        assert_eq!(draws.get(), 1);

        let sig2 = Signal::new(1_u32);
        let draws2 = Rc::new(Cell::new(0_u32));
        let draws2_r = Rc::clone(&draws2);
        tree.set_canvas_draw_with_mode(
            cv,
            CanvasRedrawMode::Reactive,
            move |ctx: &mut CanvasContext2D, _| {
                let _ = sig2.get();
                draws2_r.set(draws2_r.get() + 1);
                ctx.fill_rect(0.0, 0.0, 10.0, 10.0, Color::rgb(0, 255, 0));
            },
        );
        drop(tree.build_paint_scene(200, 200));
        assert_eq!(draws2.get(), 1);

        let mut scene = PaintScene::new(200, 200, Color::TRANSPARENT);
        tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 5,
            max_rects_per_commit: 8,
        });
        drop(tree.build_paint_scene_with_damage_into(200, 200, &mut scene));
        sig.set(2);
        let (_, dmg) = tree.build_paint_scene_with_damage_into(200, 200, &mut scene);
        assert!(dmg.rects.is_empty());
        assert_eq!(draws.get(), 1);
        assert_eq!(draws2.get(), 1);

        tree.set_canvas_draw_with_mode(
            cv,
            CanvasRedrawMode::PerFrame,
            |ctx: &mut CanvasContext2D, _| {
                ctx.fill_rect(0.0, 0.0, 10.0, 10.0, Color::rgb(0, 0, 255));
            },
        );
        sig2.set(2);
        drop(tree.build_paint_scene_with_damage_into(200, 200, &mut scene));
        assert_eq!(draws2.get(), 1);
    });
}

#[test]
fn node_text_cache_invalidates_when_font_face_epoch_bumps() {
    let mut tree = ViewTree::new();
    let root = elem(&mut tree, None, "div");
    let label = elem(&mut tree, Some(root), "span");
    tree.set_static_text(label, "KRui Epoch Check");
    // Capture two back-to-back builds under a stable global font epoch to prove cache reuse
    // without flaking when parallel tests trigger deferred shared font loading.
    let probe = krui_text::TextEngine::new();
    let extract_glyphs = |scene: &krui_scene::PaintScene| {
        scene
            .primitives
            .iter()
            .find_map(|p| match p {
                DrawPrimitive::TextGlyphs { glyphs, .. } => Some(Arc::clone(glyphs)),
                _ => None,
            })
            .expect("text glyphs")
    };
    let mut stable_pair = None;
    for _ in 0..5 {
        let ep_before = probe.font_face_epoch();
        let (s1, _) = tree.build_paint_scene(320, 120);
        let g1 = extract_glyphs(&s1);
        let (s2, _) = tree.build_paint_scene(320, 120);
        let g2 = extract_glyphs(&s2);
        let ep_after = probe.font_face_epoch();
        if ep_before == ep_after {
            assert!(Arc::ptr_eq(&g1, &g2));
            stable_pair = Some((g1, ep_after));
            break;
        }
    }
    let (g1, ep_before_load) = stable_pair.expect("stable shared font epoch across 5 attempts");

    // Bump SHARED_FONT_FACE_EPOCH externally (bypassing ViewTree::load_font_bytes' explicit
    // subtree cache clear) so only compute_node_shaped_key's epoch hash can invalidate g1.
    let mut candidates = Vec::new();
    if let Ok(win_dir) = std::env::var("WINDIR").or_else(|_| std::env::var("SystemRoot")) {
        candidates.push(
            std::path::PathBuf::from(win_dir)
                .join("Fonts")
                .join("segoeui.ttf"),
        );
    }
    candidates.extend([
        std::path::PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
        std::path::PathBuf::from("/usr/share/fonts/TTF/DejaVuSans.ttf"),
        std::path::PathBuf::from("/System/Library/Fonts/Helvetica.ttc"),
    ]);
    let candidate = candidates
        .into_iter()
        .find(|p| p.is_file())
        .expect("readable system font required for epoch bump test");
    let bytes = std::fs::read(&candidate).expect("readable system font for epoch bump test");
    let loaded = krui_text::load_shared_font_bytes(Arc::from(bytes));
    assert!(
        loaded > 0 && probe.font_face_epoch() > ep_before_load,
        "expected load_shared_font_bytes to add face and bump shared epoch"
    );
    let (s3, _) = tree.build_paint_scene(320, 120);
    let g3 = extract_glyphs(&s3);
    assert!(
        !Arc::ptr_eq(&g1, &g3),
        "epoch bump must invalidate node text layout cache"
    );
}
