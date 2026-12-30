//! Round 6 `krui-core` regression tests covering orthographic `preserve-3d`, auto-quarantine
//! invalidation on `layout_ran`/clip/`perspective`, SVG cache invalidation & error clearing,
//! `Ctrl+Backspace`/`Enter` blur-commit flushes, deferred SC `local_clip`, over-constrained sticky,
//! and root-node background transition fast-patching.

use krui_core::{ElementRoleFlags, ViewTree};
use krui_scene::{DrawPrimitive, PaintScene};
use krui_style::Color;
use krui_ui_types::{CanvasCommand, ExternalTextureId, ImageSource, ImeEvent};
use std::cell::Cell;
use std::rc::Rc;

fn elem(
    tree: &mut ViewTree,
    parent: Option<krui_ui_types::NodeId>,
    tag: &'static str,
) -> krui_ui_types::NodeId {
    tree.create_element_node(parent, tag, None, None, ElementRoleFlags::NONE)
}

#[test]
fn orthographic_preserve_3d_child_hits_at_shifted_position() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .p3d { width: 100px; height: 100px; transform-style: preserve-3d; transform: rotateY(60deg); }
        .child { width: 100px; height: 100px; transform: translateZ(100px); }
        "#,
    );
    let parent = elem(&mut tree, None, "div");
    tree.set_element_classes(parent, &["p3d"]);
    let child = elem(&mut tree, Some(parent), "button");
    tree.set_element_classes(child, &["child"]);
    let clicked = Rc::new(Cell::new(false));
    let c = Rc::clone(&clicked);
    tree.set_on_click(child, move || c.set(true));

    let (_scene, _) = tree.build_paint_scene(400, 300);
    // rotateY(60deg) with translateZ(100px) shifts center x=50 -> x ≈ 50 + 86.6 = 136.6.
    assert!(tree.dispatch_pointer_down(136.6, 50.0));
    assert!(tree.dispatch_pointer_up_at(136.6, 50.0));
    assert!(clicked.get());
}

#[test]
fn quarantine_rescans_on_layout_ran_when_row0_shrinks() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.set_auto_quarantine_enabled(true);
    tree.add_author_stylesheet(
        r#"
        .sc { width: 200px; height: 120px; overflow-y: scroll; display: flex; flex-direction: column; }
        .row { width: 180px; height: 40px; flex-shrink: 0; }
        .tall { height: 2000px; }
        "#,
    );
    let sc = elem(&mut tree, None, "div");
    tree.set_element_classes(sc, &["sc"]);
    let mut rows = Vec::new();
    for i in 0..80 {
        let row = elem(&mut tree, Some(sc), "div");
        if i == 0 {
            tree.set_element_classes(row, &["row", "tall"]);
        } else {
            tree.set_element_classes(row, &["row"]);
        }
        let leaf = elem(&mut tree, Some(row), "span");
        tree.set_static_text(leaf, "cell");
        rows.push(row);
    }
    drop(tree.build_paint_scene(400, 300));
    // Shrink Row 0 without changing scroll container rect/scroll/affine.
    tree.set_element_classes(rows[0], &["row"]);
    let (scene, _) = tree.build_paint_scene(400, 300);
    let text_runs = scene
        .primitives
        .iter()
        .filter(|p| matches!(p, DrawPrimitive::TextGlyphs { .. }))
        .count();
    assert!(
        text_runs >= 2,
        "expected sleeping rows to wake after Row 0 shrank, saw {text_runs} text runs"
    );
}

#[test]
fn svg_data_uri_replace_invalidates_cache_and_errors_clear_stale_svg() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(".pic { width: 40px; height: 40px; }");
    let img = elem(&mut tree, None, "img");
    tree.set_element_classes(img, &["pic"]);
    let red_svg = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='40' height='40'><rect width='40' height='40' fill='%23ff0000'/></svg>";
    let blue_svg = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='40' height='40'><rect width='40' height='40' fill='%230000ff'/></svg>";

    tree.set_node_attr(img, "src", red_svg);
    let _ = tree.run_cold(krui_host_api::ColdBudget::idle());
    let (s1, _) = tree.build_paint_scene(100, 100);
    assert!(s1.primitives.iter().any(|p| match p {
        DrawPrimitive::CanvasBatch { commands, .. } => commands.iter().any(|c| matches!(
            c,
            CanvasCommand::FillRect { color, .. } if *color == Color::rgb(255, 0, 0)
        )),
        _ => false,
    }));

    tree.set_node_attr(img, "src", blue_svg);
    let _ = tree.run_cold(krui_host_api::ColdBudget::idle());
    let (s2, _) = tree.build_paint_scene(100, 100);
    assert!(s2.primitives.iter().any(|p| match p {
        DrawPrimitive::CanvasBatch { commands, .. } => commands.iter().any(|c| matches!(
            c,
            CanvasCommand::FillRect { color, .. } if *color == Color::rgb(0, 0, 255)
        )),
        _ => false,
    }));

    tree.mount_external_texture(img, ExternalTextureId(7), 40, 40);
    let (s3, _) = tree.build_paint_scene(100, 100);
    assert!(
        !s3.primitives
            .iter()
            .any(|p| matches!(p, DrawPrimitive::CanvasBatch { .. }))
    );
    assert!(s3.primitives.iter().any(|p| matches!(
        p,
        DrawPrimitive::Image { payload, .. }
            if matches!(payload.source, ImageSource::External { id: ExternalTextureId(7), .. })
    )));

    tree.set_node_attr(img, "src", blue_svg);
    let _ = tree.run_cold(krui_host_api::ColdBudget::idle());
    drop(tree.build_paint_scene(100, 100));
    tree.set_node_attr(img, "src", "data:text/plain,not-an-image");
    let _ = tree.run_cold(krui_host_api::ColdBudget::idle());
    let (s4, _) = tree.build_paint_scene(100, 100);
    assert!(
        !s4.primitives
            .iter()
            .any(|p| matches!(p, DrawPrimitive::CanvasBatch { .. }))
    );

    tree.set_node_attr(img, "src", blue_svg);
    let _ = tree.run_cold(krui_host_api::ColdBudget::idle());
    drop(tree.build_paint_scene(100, 100));
    assert!(tree.set_node_image_bytes(img, b"not-an-image").is_ok());
    let _ = tree.run_cold(krui_host_api::ColdBudget::idle());
    assert!(tree.node_media_error(img).is_some());
    let (s5, _) = tree.build_paint_scene(100, 100);
    assert!(
        !s5.primitives
            .iter()
            .any(|p| matches!(p, DrawPrimitive::CanvasBatch { .. }))
    );

    tree.set_node_attr(img, "src", blue_svg);
    let _ = tree.run_cold(krui_host_api::ColdBudget::idle());
    drop(tree.build_paint_scene(100, 100));
    tree.load_node_image_src_async(img, "");
    let (s6, _) = tree.build_paint_scene(100, 100);
    assert!(
        !s6.primitives
            .iter()
            .any(|p| matches!(p, DrawPrimitive::CanvasBatch { .. }))
    );
}

#[test]
fn ctrl_backspace_flushes_stale_blur_commit() {
    let mut tree = ViewTree::new();
    let root = elem(&mut tree, None, "div");
    let a = tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    let b = tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(b, "value", "hello world");

    assert!(tree.set_focus_to_node(a));
    assert!(tree.dispatch_ime_event(ImeEvent::Preedit {
        text: "한".into(),
        cursor_offset: None,
    }));
    assert!(tree.set_focus_to_node(b));
    assert!(tree.dispatch_cursor_end());
    assert!(tree.dispatch_delete_word_backward());
    assert!(tree.dispatch_ime_event(ImeEvent::Commit("Z".into())));
    assert_eq!(tree.node_text(a).as_deref(), Some("한"));
    assert_eq!(tree.node_text(b).as_deref(), Some("hello Z"));
}

#[test]
fn multiline_enter_flushes_stale_blur_commit() {
    let mut tree = ViewTree::new();
    let root = elem(&mut tree, None, "div");
    let a = tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    let ta = tree.create_element_node(Some(root), "textarea", None, None, ElementRoleFlags::NONE);

    assert!(tree.set_focus_to_node(a));
    assert!(tree.dispatch_ime_event(ImeEvent::Preedit {
        text: "가".into(),
        cursor_offset: None,
    }));
    assert!(tree.set_focus_to_node(ta));
    assert!(tree.dispatch_key_enter());
    assert!(tree.dispatch_ime_event(ImeEvent::Commit("X".into())));
    assert_eq!(tree.node_text(a).as_deref(), Some("가"));
    assert_eq!(tree.node_text(ta).as_deref(), Some("\nX"));
}

#[test]
fn deferred_sc_local_clip_wraps_own_content_inside_push_layer() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .sc { width: 200px; height: 200px; position: relative; z-index: 1; }
        .neg { position: absolute; z-index: -1; width: 20px; height: 20px; }
        .outer { width: 120px; height: 80px; overflow: hidden; border-radius: 16px; }
        .clipped { width: 80px; height: 40px; overflow: hidden; border-radius: 16px; background: rgb(1, 2, 3); }
        "#,
    );
    let sc = elem(&mut tree, None, "div");
    tree.set_element_classes(sc, &["sc"]);
    let neg = elem(&mut tree, Some(sc), "div");
    tree.set_element_classes(neg, &["neg"]);
    let outer = elem(&mut tree, Some(sc), "div");
    tree.set_element_classes(outer, &["outer"]);
    let clipped = elem(&mut tree, Some(outer), "div");
    tree.set_element_classes(clipped, &["clipped"]);
    tree.set_static_text(clipped, "Hello");

    let (scene, _) = tree.build_paint_scene(300, 300);
    let mut depth = 0_usize;
    let mut saw_text_inside_local_clip = false;
    let mut in_local_clip = false;
    for p in &scene.primitives {
        match p {
            DrawPrimitive::PushLayer { extras, .. } => {
                depth += 1;
                if extras.as_ref().is_some_and(|e| e.local_clip.is_some()) {
                    in_local_clip = true;
                }
            }
            DrawPrimitive::PopLayer => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    in_local_clip = false;
                }
            }
            DrawPrimitive::TextGlyphs { .. } if in_local_clip => {
                saw_text_inside_local_clip = true;
            }
            _ => {}
        }
    }
    assert!(saw_text_inside_local_clip);
}

#[test]
fn over_constrained_sticky_opposing_insets_prefer_top_and_left() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .sc { width: 100px; height: 100px; overflow: scroll; }
        .st { position: sticky; top: 20px; bottom: 20px; left: 20px; right: 20px; width: 80px; height: 80px; background: rgb(10, 200, 30); }
        .pad { width: 240px; height: 240px; }
        "#,
    );
    let sc = elem(&mut tree, None, "div");
    tree.set_element_classes(sc, &["sc"]);
    let st = elem(&mut tree, Some(sc), "div");
    tree.set_element_classes(st, &["st"]);
    let pad = elem(&mut tree, Some(sc), "div");
    tree.set_element_classes(pad, &["pad"]);

    let (scene, _) = tree.build_paint_scene(300, 300);
    let sticky_rect = scene.primitives.iter().find_map(|p| match p {
        DrawPrimitive::StyledBox {
            rect,
            background_color,
            ..
        } if *background_color == Color::rgb(10, 200, 30) => Some(*rect),
        _ => None,
    });
    let r = sticky_rect.expect("sticky rect");
    assert!((r.y - 20.0).abs() < 0.5, "expected y=20, got {}", r.y);
    assert!((r.x - 20.0).abs() < 0.5, "expected x=20, got {}", r.x);
}

#[test]
fn root_node_background_transition_uses_paint_slot_fast_patch() {
    let mut tree = ViewTree::new();
    tree.set_damage_tracking_mode(krui_ui_types::DamageTrackingMode::BoundingRects {
        split_area_ratio_x10: 15,
        max_rects_per_commit: 32,
    });
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .root { width: 120px; height: 60px; background-color: rgb(255, 0, 0); transition: background-color 200ms linear; }
        .root.alt { background-color: rgb(0, 0, 255); }
        "#,
    );
    let root = elem(&mut tree, None, "div");
    tree.set_element_classes(root, &["root"]);
    let mut scene = PaintScene::new(200, 120, Color::rgba(0, 0, 0, 0));
    drop(tree.build_paint_scene_with_damage_into(200, 120, &mut scene));

    tree.set_element_classes(root, &["root", "alt"]);
    assert!(tree.tick_transitions(0.1) > 0);
    let (_, out) = tree.build_paint_scene_with_damage_into(200, 120, &mut scene);
    assert!(
        !out.rects.is_empty() && !out.full_repaint,
        "expected partial PaintSlot patch on root background-color transition, got {out:?}"
    );
}
