//! Wave 2 `krui-core` regression tests covering modal traps, radio isolation,
//! scroll-shift guards, rotated canvas clips, keyframes, quarantine, media diagnostics,
//! re-entrant unmount cleanup, 2-finger pinch capture release, and pure CQS queries.

use krui_core::{ElementRoleFlags, ViewTree};
use krui_scene::{DrawPrimitive, PaintScene};
use krui_signals::ReactiveSession;
use krui_style::{Color, DamageTrackingMode};
use krui_ui_types::{A11yId, CanvasCommand, CanvasContext2D, NodeId, TouchPhaseKind};
use std::cell::Cell;
use std::rc::Rc;

fn elem(tree: &mut ViewTree, parent: Option<NodeId>, tag: &'static str) -> NodeId {
    tree.create_element_node(parent, tag, None, None, ElementRoleFlags::NONE)
}

#[test]
fn modal_dialog_traps_focus_a11y_and_scroll() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .root { display: flex; flex-direction: column; width: 400px; height: 300px; }
        .bg-scroll { width: 400px; height: 100px; overflow-y: scroll; }
        .tall { width: 380px; height: 400px; }
        .dlg { width: 200px; height: 150px; }
        "#,
    );
    let root = elem(&mut tree, None, "div");
    tree.set_element_classes(root, &["root"]);
    let bg_btn = tree.create_element_node(
        Some(root),
        "button",
        None,
        Some("BG".into()),
        ElementRoleFlags::BUTTON,
    );
    let bg_scroll = elem(&mut tree, Some(root), "div");
    tree.set_element_classes(bg_scroll, &["bg-scroll"]);
    let tall = elem(&mut tree, Some(bg_scroll), "div");
    tree.set_element_classes(tall, &["tall"]);
    let dlg = elem(&mut tree, Some(root), "dialog");
    tree.set_element_classes(dlg, &["dlg"]);
    let dlg_btn = tree.create_element_node(
        Some(dlg),
        "button",
        None,
        Some("OK".into()),
        ElementRoleFlags::BUTTON,
    );

    drop(tree.build_paint_scene(400, 300));
    assert!(tree.set_focus_to_node(bg_btn));
    assert!(tree.show_modal_dialog(dlg));
    drop(tree.build_paint_scene(400, 300));

    assert_ne!(tree.focused_node_id(), Some(bg_btn));
    assert!(!tree.set_focus_to_node(bg_btn));
    assert!(tree.set_focus_to_node(dlg_btn));

    let update = tree.build_accessibility_tree(400.0, 300.0);
    let bg_a11y = A11yId::from(bg_btn).0;
    assert!(!update.nodes.iter().any(|(id, _)| id.0 == bg_a11y));

    let _ = tree.dispatch_page_down();
    assert_eq!(tree.scroll_offset_y(bg_scroll).unwrap_or(0.0), 0.0);
}

#[test]
fn radios_in_different_forms_do_not_collide() {
    let mut tree = ViewTree::new();
    let root = elem(&mut tree, None, "div");
    let form_a = elem(&mut tree, Some(root), "form");
    let form_b = elem(&mut tree, Some(root), "form");
    let r_a1 = tree.create_element_node(Some(form_a), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(r_a1, "type", "radio");
    tree.set_node_attr(r_a1, "name", "plan");
    let r_b1 = tree.create_element_node(Some(form_b), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(r_b1, "type", "radio");
    tree.set_node_attr(r_b1, "name", "plan");

    tree.set_node_attr(r_a1, "checked", "true");
    assert!(tree.is_checked(r_a1));
    tree.set_node_attr(r_b1, "checked", "true");
    assert!(tree.is_checked(r_a1));
    assert!(tree.is_checked(r_b1));
}

#[test]
fn filtered_and_opacity_ancestors_disable_scroll_shift_hint() {
    for anc_css in [
        "filter: blur(4px);",
        "opacity: 0.5;",
        "clip-path: inset(4px);",
    ] {
        let mut tree = ViewTree::new();
        tree.set_unstyled(true);
        tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 32,
        });
        tree.add_author_stylesheet(&format!(
            ".anc {{ width: 300px; height: 200px; {anc_css} }}
             .sc {{ width: 300px; height: 150px; overflow-y: scroll; background: #ffffff; }}
             .item {{ width: 280px; height: 600px; background: #112233; }}"
        ));
        let anc = elem(&mut tree, None, "div");
        tree.set_element_classes(anc, &["anc"]);
        let sc = elem(&mut tree, Some(anc), "div");
        tree.set_element_classes(sc, &["sc"]);
        let item = elem(&mut tree, Some(sc), "div");
        tree.set_element_classes(item, &["item"]);

        let mut scene = PaintScene::new(300, 200, Color::WHITE);
        drop(tree.build_paint_scene_with_damage_into(300, 200, &mut scene));
        assert!(tree.set_scroll_offsets(sc, 0.0, 20.0));
        let (_, dmg) = tree.build_paint_scene_with_damage_into(300, 200, &mut scene);
        assert!(
            dmg.scroll_shift.is_none(),
            "ancestor `{anc_css}` must suppress ScrollShiftHint"
        );
    }
}

#[test]
fn rotated_canvas_clip_keeps_fill_rect_inside_canvas_batch() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(".cv { width: 200px; height: 200px; }");
    let cv = tree.create_element_node(None, "canvas", None, None, ElementRoleFlags::CANVAS);
    tree.set_element_classes(cv, &["cv"]);
    tree.set_canvas_draw(cv, |ctx: &mut CanvasContext2D, _size| {
        ctx.rotate(30_f32.to_radians());
        ctx.clip_rect(10.0, 10.0, 70.0, 70.0);
        ctx.fill_rect(0.0, 0.0, 100.0, 100.0, Color::rgb(255, 0, 0));
        ctx.draw_text("hi", 20.0, 20.0, 14.0, Color::WHITE);
    });
    let (scene, _) = tree.build_paint_scene(200, 200);
    assert!(scene
        .primitives
        .iter()
        .any(|p| matches!(p, DrawPrimitive::CanvasBatch { commands, .. } if commands.iter().any(|c| matches!(c, CanvasCommand::FillRect { .. })))));
}

#[test]
fn remote_image_without_loader_records_explicit_media_error() {
    ReactiveSession::new().enter(|| {
        let mut tree = ViewTree::new();
        let img = elem(&mut tree, None, "img");
        let err = tree.set_node_image_file(img, "https://example.invalid/pic.png");
        assert!(err.is_err());
        assert!(tree.node_media_error(img).is_some());
        assert!(!tree.take_media_diagnostics().is_empty());

        tree.load_node_image_src_async(img, "https://example.invalid/pic2.png");
        assert!(
            tree.node_media_error(img)
                .is_some_and(|e| e.contains("AssetLoader"))
        );
        assert!(!tree.take_media_diagnostics().is_empty());
    });
}

#[test]
fn reentrant_unmount_cleanup_and_two_finger_pinch_release_capture() {
    ReactiveSession::new().enter(|| {
        let mut tree = ViewTree::new();
        let root = elem(&mut tree, None, "div");
        tree.set_inline_style(root, "width: 300px; height: 300px;");
        let child = elem(&mut tree, Some(root), "button");
        tree.set_inline_style(child, "width: 100px; height: 50px;");
        drop(tree.build_paint_scene(300, 300));

        assert!(tree.set_node_pointer_capture(child));
        let cleaned = Rc::new(Cell::new(false));
        let cleaned_c = Rc::clone(&cleaned);
        tree.attach_bare_directive(child, move |ctx: krui_core::DirectiveContext| {
            let cleaned_inner = Rc::clone(&cleaned_c);
            ctx.on_cleanup(move || {
                cleaned_inner.set(true);
            });
        });
        assert!(tree.unmount(child));
        assert!(cleaned.get());
        assert!(!tree.release_node_pointer_capture(child));

        let mut clock = krui_signals::FrameClock::new();
        let target = elem(&mut tree, Some(root), "button");
        tree.set_inline_style(target, "width: 200px; height: 200px;");
        drop(tree.build_paint_scene(300, 300));
        assert!(tree.set_node_pointer_capture(target));
        let _ = tree.dispatch_touch(&mut clock, 1, TouchPhaseKind::Started, (50.0, 50.0), 0.01);
        let _ = tree.dispatch_touch(&mut clock, 2, TouchPhaseKind::Started, (120.0, 50.0), 0.01);
        let _ = tree.dispatch_touch(&mut clock, 2, TouchPhaseKind::Moved, (180.0, 50.0), 0.02);
        assert!(!tree.release_node_pointer_capture(target));
    });
}

#[test]
fn cqs_queries_do_not_flush_pending_restyle() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(".box { width: 40px; height: 40px; background: #111111; }");
    let node = elem(&mut tree, None, "div");
    tree.set_element_classes(node, &["box"]);
    assert!(tree.has_pending_restyle());

    let _ = tree.node_computed_style(node);
    let _ = tree.node_effective_paint(node);
    let _ = tree.hovered_cursor_kind();
    let _ = tree.has_active_transitions();
    let _ = tree.active_transition_count();

    assert!(
        tree.has_pending_restyle(),
        "&self query APIs must not implicitly flush pending restyle"
    );
    tree.flush_pending_restyle_if_dirty();
    assert!(!tree.has_pending_restyle());
}
