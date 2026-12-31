//! Integration tests covering Korean 2-bulsik IME, target pinning, password suppression,
//! and `.htmlx` semantic DOM attributes plus `@focus`/`@blur` dispatch.

mod support_controls {
    pub mod controls_form;
}

use krui_core::{ElementRoleFlags, ViewTree};
use krui_native::TestHarness;
use krui_ui_types::{Hangul2BulsikAutomaton, InputKind};
use support_controls::controls_form::ControlsForm;

#[test]
fn hangul_two_bulsik_composes_and_decomposes_cleanly() {
    let mut ime = Hangul2BulsikAutomaton::new();
    let mut committed = String::new();
    for key in ['r', 'k', 's', 'k'] {
        let step = ime.push_ascii_key(key);
        if let Some(ch) = step.committed {
            committed.push(ch);
        }
    }
    assert_eq!(committed, "가");
    assert_eq!(ime.composing_char(), Some('나'));
    if let Some(tail) = ime.flush() {
        committed.push(tail);
    }
    assert_eq!(committed, "가나");

    let _ = ime.push_ascii_key('r');
    let _ = ime.push_ascii_key('k');
    let _ = ime.push_ascii_key('f');
    let _ = ime.push_ascii_key('r');
    assert_eq!(ime.composing_char(), Some('갉'));
    let back1 = ime.backspace().expect("split double jongseong");
    assert_eq!(back1.composing, Some('갈'));
    let back2 = ime.backspace().expect("drop jongseong");
    assert_eq!(back2.composing, Some('가'));
}

#[test]
fn ime_preedit_pins_target_across_focus_change_and_suppresses_password() {
    let mut tree = ViewTree::new();
    let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
    let input_a =
        tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    let input_b =
        tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    let pw = tree.create_element_node(
        Some(root),
        "input",
        None,
        None,
        ElementRoleFlags::INPUT.with(ElementRoleFlags::SECRET, true),
    );
    drop(tree.build_paint_scene(640, 240));

    assert!(tree.set_focus_to_node(input_a));
    assert!(tree.ime_enabled());
    assert!(tree.ime_preedit("한", Some((0, "한".len()))));
    assert!(tree.has_active_ime_preedit());

    assert!(tree.set_focus_to_node(input_b));
    assert!(tree.ime_commit("한글"));
    assert_eq!(tree.node_text(input_a).as_deref(), Some("한글"));
    assert_eq!(tree.node_text(input_b).as_deref(), Some(""));

    assert!(tree.set_focus_to_node(pw));
    assert!(!tree.ime_enabled());
    assert!(!tree.ime_preedit("비밀", None));
    assert!(!tree.ime_finish_composing());
    assert!(!tree.has_active_ime_preedit());
}

#[test]
fn ime_target_pins_over_password_focus_and_defers_blur_change_until_commit() {
    use std::cell::RefCell;
    use std::rc::Rc;

    let mut tree = ViewTree::new();
    let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
    let input_a =
        tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    let pw = tree.create_element_node(
        Some(root),
        "input",
        None,
        None,
        ElementRoleFlags::INPUT.with(ElementRoleFlags::SECRET, true),
    );
    let changes: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let changes_c = Rc::clone(&changes);
    tree.set_on_change(input_a, move |val| changes_c.borrow_mut().push(val));
    drop(tree.build_paint_scene(640, 240));

    assert!(tree.set_focus_to_node(input_a));
    assert!(tree.ime_enabled());
    assert!(tree.ime_preedit("かん", Some((0, "かん".len()))));
    assert!(tree.set_focus_to_node(pw));
    assert_eq!(tree.focused_input_kind(), Some(InputKind::Password));
    assert!(
        changes.borrow().is_empty(),
        "on_change must wait for final IME commit"
    );
    assert!(tree.ime_commit("漢"));
    assert_eq!(tree.node_text(input_a).as_deref(), Some("漢"));
    assert_eq!(tree.node_text(pw).as_deref(), Some(""));
    assert_eq!(*changes.borrow(), vec!["漢".to_string()]);
    assert_eq!(tree.focused_input_kind(), Some(InputKind::Password));
}

#[test]
fn modal_tab_trap_slider_track_dynamic_attrs_and_ancestor_activation_work() {
    use std::cell::Cell;
    use std::rc::Rc;

    let mut tree = ViewTree::new();
    let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
    let bg_btn =
        tree.create_element_node(Some(root), "button", None, None, ElementRoleFlags::BUTTON);
    let slider = tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_inline_style(slider, "width: 120px; height: 24px; padding-left: 20px;");
    tree.set_node_attr(slider, "type", "range");
    tree.set_node_attr(slider, "value", "50");
    let dyn_chk =
        tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(dyn_chk, "type", "checkbox");

    let form = tree.create_element_node(Some(root), "form", None, None, ElementRoleFlags::NONE);
    let submitted = Rc::new(Cell::new(0_u32));
    let sub_c = Rc::clone(&submitted);
    tree.set_on_submit(form, move || sub_c.set(sub_c.get() + 1));
    let submit_btn =
        tree.create_element_node(Some(form), "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_node_attr(submit_btn, "type", "submit");
    let btn_label =
        tree.create_element_node(Some(submit_btn), "span", None, None, ElementRoleFlags::NONE);
    tree.set_static_text(btn_label, "Save");

    let link = tree.create_element_node(Some(root), "a", None, None, ElementRoleFlags::NONE);
    tree.set_node_attr(link, "href", "/target");
    let link_span =
        tree.create_element_node(Some(link), "span", None, None, ElementRoleFlags::NONE);
    tree.set_static_text(link_span, "Go");

    let dlg = tree.create_element_node(Some(root), "dialog", None, None, ElementRoleFlags::NONE);
    tree.set_node_attr(dlg, "open", "");
    tree.set_node_attr(dlg, "modal", "");
    let dlg_interior =
        tree.create_element_node(Some(dlg), "div", None, None, ElementRoleFlags::NONE);
    tree.set_inline_style(dlg_interior, "width: 100px; height: 40px;");
    let dlg_btn =
        tree.create_element_node(Some(dlg), "button", None, None, ElementRoleFlags::BUTTON);
    drop(tree.build_paint_scene(640, 480));

    let chk_rect = tree.node_layout(dyn_chk).expect("dynamic checkbox rect");
    assert!(chk_rect.width >= 20.0 && chk_rect.height >= 20.0);
    let rng_rect = tree.node_layout(slider).expect("dynamic slider rect");
    assert!(rng_rect.width >= 120.0 && rng_rect.height >= 24.0);

    tree.set_node_attr(dlg, "hidden", "");
    drop(tree.build_paint_scene(640, 480));
    tree.dispatch_pointer_down(rng_rect.x + 7.0, rng_rect.y + 12.0);
    tree.dispatch_pointer_up_at(rng_rect.x + 7.0, rng_rect.y + 12.0);
    assert_eq!(tree.node_range_value(slider), Some(0.0));
    let bl = tree.node_layout(btn_label).expect("btn label");
    tree.dispatch_pointer_down(bl.x + 2.0, bl.y + 2.0);
    tree.dispatch_pointer_up_at(bl.x + 2.0, bl.y + 2.0);
    assert_eq!(submitted.get(), 1);
    let ls = tree.node_layout(link_span).expect("link span");
    tree.dispatch_pointer_down(ls.x + 2.0, ls.y + 2.0);
    tree.dispatch_pointer_up_at(ls.x + 2.0, ls.y + 2.0);
    assert_eq!(tree.last_activated_link().as_deref(), Some("/target"));

    tree.remove_node_attr(dlg, "hidden");
    drop(tree.build_paint_scene(640, 480));
    let di = tree.node_layout(dlg_interior).expect("dlg interior");
    tree.dispatch_pointer_down(di.x + 2.0, di.y + 2.0);
    tree.dispatch_pointer_up_at(di.x + 2.0, di.y + 2.0);
    let _ = tree.dispatch_key_tab(false);
    assert_eq!(tree.focused_node_id(), Some(dlg_btn));
    assert_ne!(tree.focused_node_id(), Some(bg_btn));
}

#[test]
fn htmlx_semantic_input_attrs_and_focus_blur_events_sync_to_view_tree() {
    let ctx = ();
    let mut harness = TestHarness::<ControlsForm, ()>::mount(&ctx).expect("mount controls form");
    harness.layout(640, 240);

    let root = harness.root_node().expect("root form node");
    assert_eq!(harness.node_attr(root, "id").as_deref(), Some("main-form"));
    assert_eq!(
        harness.tree().node_aria_label(root).as_deref(),
        Some("설정 폼")
    );

    let pw = harness.find_nodes_by_class("pw")[0];
    assert_eq!(
        harness.tree().node_input_kind(pw),
        Some(InputKind::Password)
    );
    assert_eq!(
        harness.tree().node_placeholder(pw).as_deref(),
        Some("핀 입력")
    );

    let rng = harness.find_nodes_by_class("rng")[0];
    assert_eq!(harness.tree().node_range_value(rng), Some(0.0));

    let counts = harness.find_nodes_by_class("focus-counts")[0];
    assert_eq!(harness.node_text(counts).as_deref(), Some("0:0"));

    assert!(harness.tree().clone().set_focus_to_node(pw));
    harness.flush_turn();
    assert_eq!(harness.node_text(counts).as_deref(), Some("1:0"));

    let chk = harness.find_nodes_by_class("chk")[0];
    assert!(harness.tree().clone().set_focus_to_node(chk));
    harness.flush_turn();
    assert_eq!(harness.node_text(counts).as_deref(), Some("1:1"));
}

#[test]
fn password_ime_delete_surrounding_and_set_selection_map_masked_bullet_bytes() {
    let mut tree = ViewTree::new();
    let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
    let pw = tree.create_element_node(
        Some(root),
        "input",
        None,
        None,
        ElementRoleFlags::INPUT.with(ElementRoleFlags::SECRET, true),
    );
    drop(tree.build_paint_scene(320, 80));
    assert!(tree.set_focus_to_node(pw));
    assert!(tree.dispatch_key_text("abcd"));
    let st = tree.focused_editing_state().expect("password state");
    assert_eq!(st.text, "••••");
    assert_eq!(st.selection, 12..12);

    assert!(tree.ime_delete_surrounding(3, 0));
    assert_eq!(tree.node_text(pw).as_deref(), Some("abc"));

    assert!(tree.ime_set_selection(3..6));
    assert_eq!(tree.selected_text(), None);
    let sel_state = tree.focused_editing_state().expect("selected state");
    assert_eq!(sel_state.selection, 3..6);
    assert_eq!(tree.node_selection_anchor_char_idx(pw), Some(1));
}

#[test]
fn pending_blur_commit_does_not_lock_out_password_field_or_lose_on_change() {
    use krui_ui_types::{KeyAction, KeyInfo, Mods};
    use std::cell::RefCell;
    use std::rc::Rc;

    let mut tree = ViewTree::new();
    let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
    let input_a =
        tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    let pw = tree.create_element_node(
        Some(root),
        "input",
        None,
        None,
        ElementRoleFlags::INPUT.with(ElementRoleFlags::SECRET, true),
    );
    let changes: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let changes_c = Rc::clone(&changes);
    tree.set_on_change(input_a, move |val| changes_c.borrow_mut().push(val));
    drop(tree.build_paint_scene(640, 240));

    assert!(tree.set_focus_to_node(input_a));
    assert!(tree.ime_enabled());
    assert!(tree.ime_preedit("한", Some((0, "한".len()))));
    assert!(tree.set_focus_to_node(pw));

    let routed = tree.dispatch_routed_key(
        &KeyInfo::Character {
            logical: "x".to_string(),
            text: Some("x".to_string()),
        },
        Mods::default(),
        false,
    );
    assert_ne!(routed, KeyAction::None);
    assert!(tree.dispatch_key_text("x"));
    assert_eq!(tree.node_text(pw).as_deref(), Some("x"));
    assert_eq!(*changes.borrow(), vec!["한".to_string()]);
    assert_eq!(tree.focused_input_kind(), Some(InputKind::Password));
}

#[test]
fn pending_blur_commit_flushes_and_routes_new_preedit_to_focused_input() {
    use std::cell::RefCell;
    use std::rc::Rc;

    let mut tree = ViewTree::new();
    let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
    let input_a =
        tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    let input_b =
        tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    let changes: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let changes_c = Rc::clone(&changes);
    tree.set_on_change(input_a, move |val| changes_c.borrow_mut().push(val));
    drop(tree.build_paint_scene(640, 240));

    assert!(tree.set_focus_to_node(input_a));
    assert!(tree.ime_enabled());
    assert!(tree.ime_preedit("한", Some((0, "한".len()))));
    assert!(tree.set_focus_to_node(input_b));

    assert!(tree.ime_preedit("가", None));
    assert!(tree.ime_commit("가"));
    assert_eq!(tree.node_text(input_a).as_deref(), Some("한"));
    assert_eq!(tree.node_text(input_b).as_deref(), Some("가"));
    assert_eq!(*changes.borrow(), vec!["한".to_string()]);
}

#[test]
fn english_typing_and_space_work_immediately_before_hangul_toggle_key() {
    use krui_ui_types::{KeyAction, KeyInfo, Mods};

    let mut tree = ViewTree::new();
    let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
    let input = tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(input, "type", "text");
    tree.set_input_kind(input, InputKind::Text);
    drop(tree.build_paint_scene(640, 240));

    assert!(tree.set_focus_to_node(input));
    // Simulate Windows WM_CHAR typing before any [한/영] / Ime::Enabled session.
    let key_a = KeyInfo::Character {
        logical: "a".to_string(),
        text: Some("a".to_string()),
    };
    assert_eq!(
        tree.dispatch_routed_key(&key_a, Mods::NONE, false),
        KeyAction::InsertText("a".to_string())
    );
    assert!(tree.dispatch_key_text("a"));
    assert_eq!(
        tree.dispatch_routed_key(&KeyInfo::Space, Mods::NONE, false),
        KeyAction::Space
    );
    assert!(tree.dispatch_key_space());

    // Now simulate Hangul IME cycle and return to English.
    assert!(tree.ime_enabled());
    assert!(tree.ime_preedit("한", Some((0, "한".len()))));
    assert!(tree.ime_commit("한"));
    assert!(tree.ime_disabled());

    let key_b = KeyInfo::Character {
        logical: "b".to_string(),
        text: Some("b".to_string()),
    };
    assert_eq!(
        tree.dispatch_routed_key(&key_b, Mods::NONE, false),
        KeyAction::InsertText("b".to_string())
    );
    assert!(tree.dispatch_key_text("b"));
    assert_eq!(tree.node_text(input).as_deref(), Some("a 한b"));
}

#[test]
fn hangul_preedit_collapsed_zero_cursor_places_caret_after_composing_syllable() {
    let mut tree = ViewTree::new();
    let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
    let input = tree.create_element_node(Some(root), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_inline_style(input, "width: 240px; height: 32px; font-size: 16px;");
    drop(tree.build_paint_scene(640, 240));

    assert!(tree.set_focus_to_node(input));
    assert!(tree.ime_enabled());
    assert!(tree.ime_commit("가"));
    drop(tree.build_paint_scene(640, 240));
    let caret_before = tree
        .focused_ime_cursor_area()
        .expect("caret rect after committing '가'")
        .x;

    assert!(tree.ime_preedit("나", Some((0, 0))));
    drop(tree.build_paint_scene(640, 240));
    let caret_hangul_zero = tree
        .focused_ime_cursor_area()
        .expect("caret rect during Hangul preedit (0,0)")
        .x;

    assert!(tree.ime_preedit("나", Some((0, "나".len()))));
    drop(tree.build_paint_scene(640, 240));
    let caret_hangul_end = tree
        .focused_ime_cursor_area()
        .expect("caret rect during Hangul preedit (0,len)")
        .x;

    assert!(
        caret_hangul_zero > caret_before + 4.0,
        "Hangul preedit with collapsed (0,0) cursor must place caret behind composing syllable: before={caret_before}, zero={caret_hangul_zero}"
    );
    assert!(
        (caret_hangul_zero - caret_hangul_end).abs() < 0.5,
        "Hangul (0,0) caret must match end-of-preedit caret: zero={caret_hangul_zero}, end={caret_hangul_end}"
    );

    assert!(tree.ime_preedit("にほんご", Some((0, 0))));
    drop(tree.build_paint_scene(640, 240));
    let caret_jp_zero = tree
        .focused_ime_cursor_area()
        .expect("caret rect during Japanese preedit (0,0)")
        .x;
    assert!(
        (caret_jp_zero - caret_before).abs() < 0.5,
        "non-Hangul (0,0) preedit cursor must stay at start of preedit: before={caret_before}, jp_zero={caret_jp_zero}"
    );
}
