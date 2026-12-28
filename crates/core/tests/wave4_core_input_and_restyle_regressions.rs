//! Wave 3A `krui-core` regression tests covering dirty tracking, Tier-1 keyframes + relayout,
//! `content-visibility` reset, modal traps & overlay blur, IME pinning & selection preservation,
//! control validity/routing/AccessKit guards, horizontal wheel, and non-finite input rejection.

use krui_a11y::accesskit;
use krui_core::{ElementRoleFlags, ViewTree};
use krui_scene::{DrawPrimitive, PaintScene};
use krui_style::Color;
use krui_ui_types::{
    A11yId, CalibrationPair, InputKind, KeyAction, KeyInfo, Mods, NodeId, TouchCalibrationMatrix,
};
use std::cell::Cell;
use std::rc::Rc;

fn elem(tree: &mut ViewTree, parent: Option<NodeId>, tag: &'static str) -> NodeId {
    tree.create_element_node(parent, tag, None, None, ElementRoleFlags::NONE)
}

#[test]
fn concurrent_scroll_and_paint_only_dirty_updates_rendered_scroll_position() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .sc { width: 200px; height: 100px; overflow-y: scroll; display: flex; flex-direction: column; }
        .item { width: 180px; height: 60px; background-color: rgb(255, 0, 0); flex-shrink: 0; }
        .other { width: 40px; height: 40px; background-color: rgb(0, 0, 255); }
        "#,
    );
    let sc = elem(&mut tree, None, "div");
    tree.set_element_classes(sc, &["sc"]);
    let item1 = elem(&mut tree, Some(sc), "div");
    tree.set_element_classes(item1, &["item"]);
    let item2 = elem(&mut tree, Some(sc), "div");
    tree.set_element_classes(item2, &["item"]);
    let item3 = elem(&mut tree, Some(sc), "div");
    tree.set_element_classes(item3, &["item"]);
    let other = elem(&mut tree, None, "div");
    tree.set_element_classes(other, &["other"]);

    let mut scene = PaintScene::new(200, 200, Color::TRANSPARENT);
    drop(tree.build_paint_scene_with_damage_into(200, 200, &mut scene));
    let find_first_red_y = |s: &PaintScene| -> Option<f32> {
        s.primitives.iter().find_map(|p| match p {
            DrawPrimitive::StyledBox {
                rect,
                background_color,
                ..
            } if *background_color == Color::rgb(255, 0, 0) => Some(rect.y),
            _ => None,
        })
    };
    assert_eq!(find_first_red_y(&scene), Some(0.0));

    // Paint-only mark followed by scroll must promote to full dirty so scroll renders.
    tree.set_node_attr(other, "style", "background-color: rgb(0, 255, 0);");
    assert!(tree.set_scroll_offsets(sc, 0.0, 50.0));
    drop(tree.build_paint_scene_with_damage_into(200, 200, &mut scene));
    assert_eq!(find_first_red_y(&scene), Some(-50.0));

    // Scroll followed by paint-only mark must also preserve the updated scroll offset.
    assert!(tree.set_scroll_offsets(sc, 0.0, 20.0));
    tree.set_node_attr(other, "style", "background-color: rgb(10, 20, 30);");
    drop(tree.build_paint_scene_with_damage_into(200, 200, &mut scene));
    assert_eq!(find_first_red_y(&scene), Some(-20.0));
}

#[test]
fn tier1_keyframe_node_still_relayouts_and_stylesheet_swap_clears_cv_skip() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    let css_v1 = r#"
        @keyframes fade { from { opacity: 0.2; } to { opacity: 1.0; } }
        .kf { animation: fade 400ms linear; height: 40px; }
        .w100 { width: 100px; }
        .w220 { width: 220px; }
        .cv { content-visibility: hidden; width: 100px; height: 50px; }
        .cv-child { width: 80px; height: 30px; background-color: rgb(10, 200, 30); }
    "#;
    let css_v2 = r#"
        @keyframes fade { from { opacity: 0.2; } to { opacity: 1.0; } }
        .kf { animation: fade 400ms linear; height: 40px; }
        .w100 { width: 100px; }
        .w220 { width: 220px; }
        .cv { width: 100px; height: 50px; }
        .cv-child { width: 80px; height: 30px; background-color: rgb(10, 200, 30); }
    "#;
    tree.replace_author_stylesheets(&[css_v1]);
    let root = elem(&mut tree, None, "div");
    let kf = elem(&mut tree, Some(root), "div");
    tree.set_element_classes(kf, &["kf", "w100"]);
    let cv = elem(&mut tree, Some(root), "div");
    tree.set_element_classes(cv, &["cv"]);
    let cv_child = elem(&mut tree, Some(cv), "div");
    tree.set_element_classes(cv_child, &["cv-child"]);

    drop(tree.build_paint_scene(300, 200));
    assert_eq!(tree.node_layout(kf).expect("kf").width, 100.0);

    tree.set_element_classes(kf, &["kf", "w220"]);
    drop(tree.build_paint_scene(300, 200));
    assert_eq!(tree.node_layout(kf).expect("kf relayout").width, 220.0);

    tree.replace_author_stylesheets(&[css_v2]);
    let (scene, _) = tree.build_paint_scene(300, 200);
    assert_eq!(tree.node_layout(cv_child).expect("cv child").height, 30.0);
    assert!(scene.primitives.iter().any(|p| matches!(
        p,
        DrawPrimitive::StyledBox {
            background_color, ..
        } if *background_color == Color::rgb(10, 200, 30)
    )));
}

#[test]
fn modal_dialog_traps_wheel_and_keydown_and_close_blurs_inner_input() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .root { width: 400px; height: 300px; display: flex; flex-direction: column; }
        .sc { width: 400px; height: 100px; overflow-y: scroll; }
        .tall { width: 380px; height: 400px; }
        .dlg { width: 200px; height: 150px; }
        .inp { width: 120px; height: 30px; }
        "#,
    );
    let root = elem(&mut tree, None, "div");
    tree.set_element_classes(root, &["root"]);
    let sc = elem(&mut tree, Some(root), "div");
    tree.set_element_classes(sc, &["sc"]);
    let tall = elem(&mut tree, Some(sc), "div");
    tree.set_element_classes(tall, &["tall"]);
    let dlg = elem(&mut tree, Some(root), "dialog");
    tree.set_element_classes(dlg, &["dlg"]);
    let inp = tree.create_element_node(Some(dlg), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_element_classes(inp, &["inp"]);
    tree.set_node_attr(inp, "value", "hi");

    let root_key_hit = Rc::new(Cell::new(false));
    let rkh = Rc::clone(&root_key_hit);
    tree.set_on_keydown(root, move |_| rkh.set(true));

    drop(tree.build_paint_scene(400, 300));
    assert!(tree.show_modal_dialog(dlg));
    drop(tree.build_paint_scene(400, 300));

    assert!(!tree.dispatch_wheel(10.0, 10.0, 0.0, -50.0, Mods::default()));
    assert_eq!(tree.scroll_offset_y(sc).unwrap_or(0.0), 0.0);

    let _ = tree.dispatch_key_down("a");
    assert!(!root_key_hit.get());

    assert!(tree.set_focus_to_node(inp));
    assert!(tree.close_dialog(dlg));
    assert_eq!(tree.focused_node_id(), None);
    assert!(!tree.dispatch_text_input("leak"));
    assert_eq!(tree.node_text(inp), Some("hi".to_string()));
}

#[test]
fn ime_pinning_does_not_keep_ime_enabled_on_password_field() {
    let mut tree = ViewTree::new();
    let root = elem(&mut tree, None, "div");
    let text_a = tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    let pw_b = tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(pw_b, "type", "password");
    tree.set_node_attr(text_a, "value", "abcdef");
    assert!(tree.set_focus_to_node(text_a));
    assert!(tree.ime_preedit("한", None));
    assert!(tree.set_focus_to_node(pw_b));
    assert_eq!(tree.focused_input_kind(), Some(InputKind::Password));
}

#[test]
fn ime_delete_surrounding_preserves_selection_and_password_scalars() {
    let mut tree = ViewTree::new();
    let root = elem(&mut tree, None, "div");
    let text_a = tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    let pw_b = tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(pw_b, "type", "password");
    tree.set_node_attr(text_a, "value", "abcdef");
    tree.set_node_attr(pw_b, "value", "e\u{0301}x");

    assert!(tree.set_focus_to_node(text_a));
    assert!(tree.ime_set_selection(2..4));
    assert!(tree.ime_delete_surrounding(1, 1));
    assert_eq!(tree.node_text(text_a), Some("acdf".to_string()));
    assert_eq!(tree.selected_text(), Some("cd".to_string()));

    assert!(tree.set_focus_to_node(pw_b));
    assert!(tree.ime_set_selection(9..9));
    assert!(tree.ime_delete_surrounding(3, 0));
    assert_eq!(tree.node_text(pw_b), Some("e\u{0301}".to_string()));
    assert!(tree.ime_delete_surrounding(3, 0));
    assert_eq!(tree.node_text(pw_b), Some("".to_string()));

    tree.set_node_attr(pw_b, "value", "e\u{0301}");
    assert!(tree.ime_set_selection(3..3));
    assert!(tree.ime_delete_surrounding(0, 3));
    assert_eq!(tree.node_text(pw_b), Some("".to_string()));
}

#[test]
fn password_value_replace_snaps_cursor_to_grapheme_boundary() {
    let mut tree = ViewTree::new();
    let root = elem(&mut tree, None, "div");
    let pw = tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(pw, "type", "password");
    tree.set_node_attr(pw, "value", "abcde");
    assert!(tree.set_focus_to_node(pw));
    assert!(tree.ime_set_selection(6..6));
    tree.set_node_attr(pw, "value", "a\u{0301}\u{0302}b");
    assert!(tree.ime_delete_surrounding(3, 0));
    assert_eq!(tree.node_text(pw), Some("b".to_string()));
}

#[test]
fn controls_horizontal_wheel_disabled_enter_and_a11y_set_value_guards() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .hsc { width: 100px; height: 60px; overflow-x: scroll; display: flex; flex-direction: row; }
        .wide { width: 300px; height: 50px; flex-shrink: 0; }
        "#,
    );
    let hsc = elem(&mut tree, None, "div");
    tree.set_element_classes(hsc, &["hsc"]);
    let wide = elem(&mut tree, Some(hsc), "div");
    tree.set_element_classes(wide, &["wide"]);

    let form = elem(&mut tree, None, "form");
    let r1 = tree.create_element_node(Some(form), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(r1, "type", "radio");
    tree.set_node_attr(r1, "name", "g");
    tree.set_node_attr(r1, "required", "true");
    let r2 = tree.create_element_node(Some(form), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(r2, "type", "radio");
    tree.set_node_attr(r2, "name", "g");
    tree.set_node_attr(r2, "required", "true");

    let inp = tree.create_element_node(Some(form), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(inp, "value", "a\nb\rc");
    assert_eq!(tree.node_text(inp), Some("a b c".to_string()));
    tree.set_node_attr(inp, "value", "x\r\ny");
    assert_eq!(tree.node_text(inp), Some("x y".to_string()));

    drop(tree.build_paint_scene(300, 200));
    assert!(tree.dispatch_wheel(10.0, 10.0, -40.0, 0.0, Mods::default()));

    assert!(!tree.submit_form(form));
    assert!(tree.is_invalid(r1));
    assert!(tree.is_invalid(r2));
    tree.set_node_attr(r2, "checked", "true");
    assert!(!tree.is_invalid(r1));
    assert!(!tree.is_invalid(r2));

    assert!(tree.set_focus_to_node(r1));
    assert_eq!(
        tree.dispatch_routed_key(&KeyInfo::Backspace, Mods::default(), false),
        KeyAction::None
    );
    assert_eq!(
        tree.dispatch_routed_key(&KeyInfo::ArrowRight, Mods::default(), false),
        KeyAction::CursorRight
    );
}

#[test]
fn controls_disabled_enter_and_a11y_set_value_guards() {
    let mut tree = ViewTree::new();
    let form = elem(&mut tree, None, "form");
    let submitted = Rc::new(Cell::new(false));
    let sub_c = Rc::clone(&submitted);
    tree.set_on_submit(form, move || sub_c.set(true));
    let dis_inp =
        tree.create_element_node(Some(form), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(dis_inp, "disabled", "true");

    let btn = tree.create_element_node(
        Some(form),
        "button",
        None,
        Some("Save".into()),
        ElementRoleFlags::BUTTON,
    );
    tree.set_static_text(btn, "Save");

    drop(tree.build_paint_scene(300, 200));
    assert!(!tree.set_focus_to_node(dis_inp));
    assert!(!tree.dispatch_key_enter());
    assert!(!submitted.get());

    let btn_req = accesskit::ActionRequest {
        action: accesskit::Action::SetValue,
        target: accesskit::NodeId(A11yId::from(btn).0),
        data: Some(accesskit::ActionData::Value("pwn".into())),
    };
    assert!(!tree.dispatch_accesskit_action(&btn_req));
    assert_eq!(tree.node_text(btn), Some("Save".to_string()));

    let slider = tree.create_element_node(Some(form), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(slider, "type", "range");
    let nan_req = accesskit::ActionRequest {
        action: accesskit::Action::SetValue,
        target: accesskit::NodeId(A11yId::from(slider).0),
        data: Some(accesskit::ActionData::NumericValue(f64::NAN)),
    };
    assert!(!tree.dispatch_accesskit_action(&nan_req));
}

#[test]
fn non_finite_inputs_are_rejected_without_poisoning_state() {
    let mut tree = ViewTree::new();
    let sc = elem(&mut tree, None, "div");
    assert!(!tree.set_scroll_offsets(sc, f32::NAN, 10.0));
    assert!(!tree.set_scroll_offsets(sc, 10.0, f32::INFINITY));
    assert!(!tree.tick_pointer_drag_autoscroll(f32::NAN));
    let _ = tree.tick_transitions(f32::MAX);

    let bad_pairs = [
        CalibrationPair {
            raw: (f32::NAN, 0.0),
            screen: (0.0, 0.0),
        },
        CalibrationPair {
            raw: (1.0, 0.0),
            screen: (1.0, 0.0),
        },
        CalibrationPair {
            raw: (0.0, 1.0),
            screen: (0.0, 1.0),
        },
    ];
    assert!(TouchCalibrationMatrix::from_three_points(bad_pairs).is_none());
}
