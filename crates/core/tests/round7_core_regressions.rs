//! Round 7 `krui-core` regression tests covering focusable non-control A11y nodes,
//! soft-keyboard `ime_bottom` scroll clamping, reactive margin/padding bindings over CSS dims,
//! hidden radio group mutual exclusion, dynamic `title` fallback labeling, `registered_scopes`
//! reset, IME preedit/blur-commit undo snapshots, non-repeatable route scope disposal, and single
//! `on_scroll` emission on diagonal 2D wheel events.

use krui_core::{accesskit, ElementRoleFlags, ImeEvent, Mods, ViewTree};
use krui_signals::{Effect, Signal};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn elem(
    tree: &mut ViewTree,
    parent: Option<krui_core::NodeId>,
    tag: &'static str,
) -> krui_core::NodeId {
    tree.create_element_node(parent, tag, None, None, ElementRoleFlags::NONE)
}

#[test]
fn on_focus_non_control_div_keeps_a11y_focus() {
    let mut tree = ViewTree::new();
    let card = elem(&mut tree, None, "div");
    tree.set_on_focus(card, || {});
    assert!(tree.set_focus_to_node(card));
    let update = tree.build_accessibility_tree(200.0, 100.0);
    assert_eq!(tree.focused_node_id(), Some(card));
    assert_ne!(update.focus.0, 1);
}

#[test]
fn reactive_margin_padding_bindings_override_css_dims() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(".box { width: 100px; height: 60px; margin: 0 auto; padding: 5%; }");
    let box_node = elem(&mut tree, None, "div");
    tree.set_element_classes(box_node, &["box"]);
    let m_sig = Signal::new(12.0_f32);
    let p_sig = Signal::new(8.0_f32);
    tree.bind_layout_margin_px(box_node, m_sig);
    tree.bind_layout_padding_px(box_node, p_sig);
    drop(tree.build_paint_scene(300, 200));
    let st = tree.node_computed_style(box_node).expect("style");
    assert_eq!(st.layout.margin.left, 12.0);
    assert_eq!(st.layout.padding.left, 8.0);
    assert!(
        st.layout.margin_dims.is_none()
            || st.layout.effective_margin_dims().left == krui_style::Dimension::Px(12.0)
    );
}

#[test]
fn hidden_radio_peers_respect_set_checked_and_mutual_exclusion() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(".hide { display: none; }");
    let form = elem(&mut tree, None, "form");
    let r_hid = tree.create_element_node(Some(form), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(r_hid, "type", "radio");
    tree.set_node_attr(r_hid, "name", "grp");
    tree.set_element_classes(r_hid, &["hide"]);
    let r_vis = tree.create_element_node(Some(form), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(r_vis, "type", "radio");
    tree.set_node_attr(r_vis, "name", "grp");
    drop(tree.build_paint_scene(200, 100));

    tree.set_checked(r_hid, true);
    assert!(tree.is_checked(r_hid));
    tree.set_checked(r_vis, true);
    assert!(!tree.is_checked(r_hid));
    assert!(tree.is_checked(r_vis));
}

#[test]
fn title_updates_and_clears_without_sticking_as_aria_label() {
    let mut tree = ViewTree::new();
    let btn = elem(&mut tree, None, "button");
    tree.set_node_attr(btn, "title", "First");
    let u1 = tree.build_accessibility_tree(200.0, 100.0);
    assert!(u1.nodes.iter().any(|(_, n)| n.label() == Some("First")));

    tree.set_title(btn, "Updated");
    let u2 = tree.build_accessibility_tree(200.0, 100.0);
    assert!(u2.nodes.iter().any(|(_, n)| n.label() == Some("Updated")));

    tree.remove_node_attr(btn, "title");
    let u3 = tree.build_accessibility_tree(200.0, 100.0);
    assert!(!u3.nodes.iter().any(|(_, n)| n.label() == Some("First")));
    assert!(!u3.nodes.iter().any(|(_, n)| n.label() == Some("Updated")));
}

#[test]
fn replace_author_stylesheets_clears_registered_scopes() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    let _ = tree.register_scoped_stylesheet("r7-card", ".r7 { width: 40px; }");
    assert!(tree.has_scoped_stylesheet("r7-card"));
    tree.set_document_stylesheets(&[".other { width: 20px; }"]);
    assert!(!tree.has_scoped_stylesheet("r7-card"));
    assert!(tree.register_scoped_stylesheet("r7-card", ".r7 { width: 80px; }"));
}

#[test]
fn ime_preedit_selection_delete_is_undoable() {
    let mut tree = ViewTree::new();
    let a = tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(a, "value", "hello");
    assert!(tree.set_focus_to_node(a));
    assert!(tree.ime_set_selection(0..5));
    assert!(tree.ime_preedit("ㅎ", None));
    assert!(tree.ime_commit("한"));
    assert_eq!(tree.node_text(a).as_deref(), Some("한"));
    assert!(tree.dispatch_undo());
    assert!(tree.dispatch_undo());
    assert_eq!(tree.node_text(a).as_deref(), Some("hello"));
}

#[test]
fn ime_blur_commit_replacement_is_undoable() {
    let mut tree = ViewTree::new();
    let a = tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT);
    let b = tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(a, "value", "hello");
    assert!(tree.set_focus_to_node(a));
    assert!(tree.ime_set_selection(5..5));
    assert!(tree.ime_preedit("か", None));
    assert!(tree.set_focus_to_node(b));
    assert!(tree.dispatch_ime_event(ImeEvent::Commit("漢".into())));
    assert!(tree.set_focus_to_node(a));
    assert!(tree.dispatch_undo());
    assert_eq!(tree.node_text(a).as_deref(), Some("helloか"));
}

#[test]
fn diagonal_wheel_fires_on_scroll_once_per_container() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .sc { width: 100px; height: 100px; overflow: scroll; }
        .inner { width: 300px; height: 300px; flex-shrink: 0; }
        "#,
    );
    let sc = elem(&mut tree, None, "div");
    tree.set_element_classes(sc, &["sc"]);
    let inner = elem(&mut tree, Some(sc), "div");
    tree.set_element_classes(inner, &["inner"]);
    let calls = Rc::new(Cell::new(0_u32));
    let c = Rc::clone(&calls);
    tree.set_on_scroll(sc, move || c.set(c.get() + 1));
    drop(tree.build_paint_scene(200, 200));
    assert!(tree.dispatch_wheel(20.0, 20.0, -30.0, -30.0, Mods::default()));
    assert_eq!(calls.get(), 1);
}

#[test]
fn non_repeatable_keep_alive_route_disposes_previous_route_scope_on_back() {
    let mut tree = ViewTree::new();
    let _root = elem(&mut tree, None, "div");
    let drops = Rc::new(RefCell::new(0_u32));
    let mount_drops = Rc::new(RefCell::new(0_u32));
    let mounts = Rc::new(RefCell::new(0_u32));
    let drops_c = Rc::clone(&drops);
    let mount_drops_c = Rc::clone(&mount_drops);
    let mounts_c = Rc::clone(&mounts);
    let router = krui_core::create_router("a".to_string(), move |route: &String| {
        if route == "a" {
            *mounts_c.borrow_mut() += 1;
            let d = Rc::clone(&drops_c);
            let _eff = Effect::new(|| {});
            krui_signals::Scope::current().on_cleanup(move || *d.borrow_mut() += 1);
            let md = Rc::clone(&mount_drops_c);
            return krui_core::ViewFragment::new(move |t, p| {
                let md_inner = Rc::clone(&md);
                krui_signals::Scope::current().on_cleanup(move || *md_inner.borrow_mut() += 1);
                vec![elem(t, p, "div")]
            });
        }
        krui_core::ViewFragment::new(move |t, p| vec![elem(t, p, "div")])
    });
    let outlet = krui_core::RouterOutlet::__krui_props_builder()
        .router(router.clone())
        .build_props();
    drop(tree.mount(outlet));
    assert_eq!(*mounts.borrow(), 1);
    router.navigator().push("b".to_string());
    assert_eq!(*mount_drops.borrow(), 1);
    router.navigator().back();
    assert_eq!(*mounts.borrow(), 2);
    assert_eq!(*drops.borrow(), 1);
    assert_eq!(
        *mount_drops.borrow(),
        1,
        "remounted fragment scope must stay alive after back()"
    );
    router.navigator().push("c".to_string());
    assert_eq!(
        *mount_drops.borrow(),
        2,
        "remounted fragment scope must dispose on next navigation"
    );
}

#[test]
fn unhiding_modal_ancestor_blurs_outside_focus() {
    let mut tree = ViewTree::new();
    let bg = tree.create_element_node(None, "button", None, None, ElementRoleFlags::BUTTON);
    let wrap = elem(&mut tree, None, "div");
    tree.set_node_attr(wrap, "hidden", "true");
    let dlg = elem(&mut tree, Some(wrap), "dialog");
    tree.set_node_attr(dlg, "open", "true");
    tree.set_node_attr(dlg, "modal", "true");
    assert!(tree.set_focus_to_node(bg));
    tree.remove_node_attr(wrap, "hidden");
    assert_eq!(tree.focused_node_id(), None);
}

#[test]
fn empty_late_ime_commit_preserves_auto_committed_blur_text() {
    let mut tree = ViewTree::new();
    let a = tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT);
    let b = tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(a, "value", "hello");
    assert!(tree.set_focus_to_node(a));
    assert!(tree.ime_set_selection(5..5));
    assert!(tree.ime_preedit("か", None));
    assert!(tree.set_focus_to_node(b));
    assert!(tree.dispatch_ime_event(ImeEvent::Commit(String::new())));
    assert_eq!(tree.node_text(a).as_deref(), Some("helloか"));
}

#[test]
fn removing_href_unregisters_focusable_link_and_empty_aria_label_falls_back() {
    let mut tree = ViewTree::new();
    let a = elem(&mut tree, None, "a");
    tree.set_node_attr(a, "href", "https://example.com");
    assert!(tree.set_focus_to_node(a));
    tree.remove_node_attr(a, "href");
    let u_link = tree.build_accessibility_tree(200.0, 100.0);
    assert!(!u_link
        .nodes
        .iter()
        .any(|(_, n)| n.role() == accesskit::Role::Link));

    let btn = elem(&mut tree, None, "button");
    tree.set_title(btn, "Save");
    tree.set_aria_label(btn, "");
    let u_btn = tree.build_accessibility_tree(200.0, 100.0);
    assert!(u_btn.nodes.iter().any(|(_, n)| n.label() == Some("Save")));
}

#[test]
fn noop_accesskit_set_value_skips_callbacks_and_ime_inset_targets_only_focused_scroll() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        ".sc { width: 100px; height: 100px; overflow: scroll; } \
         .small { width: 100px; height: 50px; flex-shrink: 0; }",
    );
    let other_sc = elem(&mut tree, None, "div");
    tree.set_element_classes(other_sc, &["sc"]);
    let other_child = elem(&mut tree, Some(other_sc), "div");
    tree.set_element_classes(other_child, &["small"]);
    let inp_sc = elem(&mut tree, None, "div");
    tree.set_element_classes(inp_sc, &["sc"]);
    let input =
        tree.create_element_node(Some(inp_sc), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(input, "value", "hello");
    let calls = Rc::new(Cell::new(0_u32));
    let c1 = Rc::clone(&calls);
    tree.set_on_input(input, move |_| c1.set(c1.get() + 1));
    let c2 = Rc::clone(&calls);
    tree.set_on_change(input, move |_| c2.set(c2.get() + 1));
    assert!(tree.dispatch_a11y_action(accesskit::ActionRequest {
        action: accesskit::Action::SetValue,
        target: accesskit::NodeId(krui_core::A11yId::from(input).0),
        data: Some(accesskit::ActionData::Value("hello".into())),
    }));
    assert_eq!(calls.get(), 0);
    drop(tree.build_paint_scene(300, 400));
    assert!(tree.set_focus_to_node(input));

    tree.set_viewport_insets(
        krui_core::ViewportInsets {
            ime_bottom: 120.0,
            ..krui_core::ViewportInsets::default()
        },
        400.0,
    );
    drop(tree.build_paint_scene(300, 400));
    assert_eq!(tree.node_scroll_y(other_sc), Some(0.0));
    assert!(!tree.dispatch_wheel(10.0, 10.0, 0.0, -50.0, Mods::default()));
}

#[test]
fn round9_accesskit_edit_preserves_initial_text_clears_preedit_and_rejects_bad_slider() {
    let mut tree = ViewTree::new();
    let form = elem(&mut tree, None, "form");
    let input = tree.create_element_node(Some(form), "input", None, None, ElementRoleFlags::INPUT);
    let reset = tree.create_element_node(
        Some(form),
        "button",
        None,
        Some("Reset".into()),
        ElementRoleFlags::BUTTON,
    );
    tree.set_node_attr(reset, "type", "reset");
    assert!(tree.set_focus_to_node(input));
    tree.ime_preedit("ㅎ", Some((3, 3)));
    assert!(tree.dispatch_a11y_action(accesskit::ActionRequest {
        action: accesskit::Action::SetValue,
        target: accesskit::NodeId(krui_core::A11yId::from(input).0),
        data: Some(accesskit::ActionData::Value("bob".into())),
    }));
    assert_eq!(tree.node_text(input).as_deref(), Some("bob"));
    assert_eq!(
        tree.focused_ime_state().map(|s| s.preedit),
        Some(String::new())
    );
    assert!(tree.dispatch_a11y_action(accesskit::ActionRequest {
        action: accesskit::Action::Click,
        target: accesskit::NodeId(krui_core::A11yId::from(reset).0),
        data: None,
    }));
    assert_eq!(tree.node_text(input).as_deref(), Some(""));

    let slider = tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(slider, "type", "range");
    tree.set_node_attr(slider, "min", "0");
    tree.set_node_attr(slider, "max", "1");
    tree.set_node_attr(slider, "step", "0.00001");
    tree.set_node_attr(slider, "value", "0");
    let slider_calls = Rc::new(Cell::new(0_u32));
    let sc = Rc::clone(&slider_calls);
    tree.set_on_change(slider, move |_| sc.set(sc.get() + 1));
    assert!(!tree.dispatch_a11y_action(accesskit::ActionRequest {
        action: accesskit::Action::SetValue,
        target: accesskit::NodeId(krui_core::A11yId::from(slider).0),
        data: Some(accesskit::ActionData::Value("abc".into())),
    }));
    assert_eq!(slider_calls.get(), 0);
    assert!(tree.dispatch_a11y_action(accesskit::ActionRequest {
        action: accesskit::Action::SetValue,
        target: accesskit::NodeId(krui_core::A11yId::from(slider).0),
        data: Some(accesskit::ActionData::NumericValue(0.00001)),
    }));
    assert_eq!(tree.node_text(slider).as_deref(), Some("0.00001"));
    assert!(!tree.dispatch_a11y_action(accesskit::ActionRequest {
        action: accesskit::Action::SetValue,
        target: accesskit::NodeId(krui_core::A11yId::from(slider).0),
        data: Some(accesskit::ActionData::NumericValue(f64::NAN)),
    }));
}

#[test]
fn round9_disable_value_sync_reset_and_bool_attrs_clear_ime_and_track_a11y() {
    let mut tree = ViewTree::new();
    let input = tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT);
    assert!(tree.set_focus_to_node(input));
    tree.ime_preedit("ㅎ", Some((3, 3)));
    tree.set_node_attr(input, "disabled", "true");
    assert!(tree.focused_ime_state().is_none());
    tree.set_node_attr(input, "disabled", "false");

    assert!(tree.set_focus_to_node(input));
    tree.ime_preedit("か", Some((3, 3)));
    tree.set_node_attr(input, "value", "NEW");
    assert_eq!(tree.node_text(input).as_deref(), Some("NEW"));
    assert_eq!(
        tree.focused_ime_state().map(|s| s.preedit),
        Some(String::new())
    );

    let link = elem(&mut tree, None, "a");
    drop(tree.build_accessibility_tree(400.0, 300.0));
    assert!(!tree.needs_a11y_update());
    tree.set_node_attr(link, "href", "https://example.com");
    assert!(tree.needs_a11y_update());

    let box_el = elem(&mut tree, None, "div");
    tree.set_node_attr(box_el, "hidden", "false");
    let dlg = elem(&mut tree, None, "dialog");
    tree.set_node_attr(dlg, "open", "false");
    tree.set_node_attr(dlg, "modal", "false");
    let btn = tree.create_element_node(
        Some(box_el),
        "button",
        None,
        Some("OK".into()),
        ElementRoleFlags::BUTTON,
    );
    assert!(tree.set_focus_to_node(btn));
}

#[test]
fn round10_modal_isolation_popover_remove_escape_same_value_ime_href_and_fixed_insets() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        ".bg { width: 200px; height: 120px; overflow: scroll; } \
         .tall { width: 200px; height: 600px; flex-shrink: 0; } \
         .fix { position: fixed; top: 320px; left: 0; width: 200px; height: 60px; }",
    );
    let bg_btn = tree.create_element_node(None, "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_node_attr(bg_btn, "id", "bg-act");
    let bg_clicks = Rc::new(Cell::new(0_u32));
    let bc = Rc::clone(&bg_clicks);
    tree.set_on_click(bg_btn, move || bc.set(bc.get() + 1));

    let bg_pop = elem(&mut tree, None, "div");
    tree.set_node_attr(bg_pop, "id", "bg-pop");
    tree.set_node_attr(bg_pop, "popover", "auto");

    let dlg = elem(&mut tree, None, "dialog");
    tree.set_node_attr(dlg, "open", "");
    tree.set_node_attr(dlg, "modal", "");
    assert!(tree.show_modal_dialog(dlg));
    let lbl = elem(&mut tree, Some(dlg), "label");
    tree.set_node_attr(lbl, "for", "bg-act");
    let trig = tree.create_element_node(Some(dlg), "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_node_attr(trig, "popovertarget", "bg-pop");
    drop(tree.build_paint_scene(400, 400));
    let _ = tree.dispatch_a11y_action(accesskit::ActionRequest {
        action: accesskit::Action::Click,
        target: accesskit::NodeId(krui_core::A11yId::from(lbl).0),
        data: None,
    });
    let _ = tree.dispatch_a11y_action(accesskit::ActionRequest {
        action: accesskit::Action::Click,
        target: accesskit::NodeId(krui_core::A11yId::from(trig).0),
        data: None,
    });
    assert_eq!(bg_clicks.get(), 0);
    // Close modal before inspecting background a11y tree so closed popover absence proves trigger isolation.
    assert!(tree.close_dialog(dlg));
    let bg_pop_a11y = krui_core::A11yId::from(bg_pop).0;
    let upd_bg = tree.build_accessibility_tree(400.0, 400.0);
    assert!(!upd_bg.nodes.iter().any(|(id, _)| id.0 == bg_pop_a11y));

    // Hidden auto popover does not eat Escape before modal dialog.
    let hid_wrap = elem(&mut tree, None, "div");
    let hid_pop = elem(&mut tree, Some(hid_wrap), "div");
    tree.set_node_attr(hid_pop, "id", "hid-pop");
    tree.set_node_attr(hid_pop, "popover", "auto");
    let hid_trig = tree.create_element_node(None, "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_node_attr(hid_trig, "popovertarget", "hid-pop");
    let _ = tree.dispatch_a11y_action(accesskit::ActionRequest {
        action: accesskit::Action::Click,
        target: accesskit::NodeId(krui_core::A11yId::from(hid_trig).0),
        data: None,
    });
    tree.set_node_attr(hid_wrap, "hidden", "");
    assert!(tree.show_modal_dialog(dlg));
    assert!(!tree.set_focus_to_node(bg_btn));
    assert!(tree.dispatch_key_escape());
    assert!(tree.set_focus_to_node(bg_btn));

    // Removing `popover` closes open popover cleanly; re-adding starts closed.
    let pop = elem(&mut tree, None, "div");
    tree.set_node_attr(pop, "id", "man-pop");
    tree.set_node_attr(pop, "popover", "manual");
    let pop_btn =
        tree.create_element_node(Some(pop), "button", None, None, ElementRoleFlags::BUTTON);
    let pop_trig = tree.create_element_node(None, "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_node_attr(pop_trig, "popovertarget", "man-pop");
    let _ = tree.dispatch_a11y_action(accesskit::ActionRequest {
        action: accesskit::Action::Click,
        target: accesskit::NodeId(krui_core::A11yId::from(pop_trig).0),
        data: None,
    });
    assert!(tree.set_focus_to_node(pop_btn));
    tree.remove_node_attr(pop, "popover");
    tree.set_node_attr(pop, "popover", "manual");
    // Re-added popover starts closed so child button is semantically hidden & unfocusable.
    assert!(!tree.set_focus_to_node(pop_btn));
}

#[test]
fn round10_same_value_ime_href_blur_and_fixed_insets() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        ".bg { width: 200px; height: 120px; overflow: scroll; } \
         .tall { width: 200px; height: 600px; flex-shrink: 0; } \
         .fix { position: fixed; top: 320px; left: 0; width: 200px; height: 60px; }",
    );
    // Same-value attribute sync clears stale IME preedit.
    let input = tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(input, "value", "hello");
    assert!(tree.set_focus_to_node(input));
    assert!(tree.ime_preedit("ㅎ", Some((3, 3))));
    tree.set_node_attr(input, "value", "hello");
    assert_eq!(
        tree.focused_ime_state().map(|s| s.preedit),
        Some(String::new())
    );

    // Removing href drops focus for plain <a>, but preserves focusability for <button> or listener-bound <a>.
    let plain_a = elem(&mut tree, None, "a");
    tree.set_node_attr(plain_a, "href", "https://example.com");
    assert!(tree.set_focus_to_node(plain_a));
    tree.remove_node_attr(plain_a, "href");
    assert_eq!(tree.focused_node_id(), None);
    let a = elem(&mut tree, None, "a");
    tree.set_node_attr(a, "href", "https://example.com");
    let blurs = Rc::new(Cell::new(0_u32));
    let bl = Rc::clone(&blurs);
    tree.set_on_blur(a, move || bl.set(bl.get() + 1));
    assert!(tree.set_focus_to_node(a));
    tree.remove_node_attr(a, "href");
    assert_eq!(tree.focused_node_id(), Some(a));
    assert_eq!(blurs.get(), 0);
    let btn = tree.create_element_node(None, "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_node_attr(btn, "href", "https://example.com");
    assert!(tree.set_focus_to_node(btn));
    tree.remove_node_attr(btn, "href");
    assert_eq!(tree.focused_node_id(), Some(btn));

    // PositionMode::Fixed stops IME inset scrolling from scrolling background scroller.
    let bg_sc = elem(&mut tree, None, "div");
    tree.set_element_classes(bg_sc, &["bg"]);
    let tall = elem(&mut tree, Some(bg_sc), "div");
    tree.set_element_classes(tall, &["tall"]);
    let fix = elem(&mut tree, Some(bg_sc), "div");
    tree.set_element_classes(fix, &["fix"]);
    let fix_input =
        tree.create_element_node(Some(fix), "input", None, None, ElementRoleFlags::INPUT);
    drop(tree.build_paint_scene(400, 400));
    assert!(tree.set_focus_to_node(fix_input));
    tree.set_viewport_insets(
        krui_core::ViewportInsets {
            ime_bottom: 180.0,
            ..krui_core::ViewportInsets::default()
        },
        400.0,
    );
    assert_eq!(tree.node_scroll_y(bg_sc), Some(0.0));
}

#[test]
fn round11_modal_escape_details_select_value_and_a11y_forwarding() {
    let mut tree = ViewTree::new();
    tree.add_author_stylesheet(
        "details, summary { display: flex; width: 120px; height: 24px; }
         .dlg { width: 200px; height: 120px; }",
    );
    // Background auto popover does not steal Escape from an active modal dialog.
    let bg_pop = elem(&mut tree, None, "div");
    tree.set_node_attr(bg_pop, "id", "bg-open");
    tree.set_node_attr(bg_pop, "popover", "auto");
    let pop_trig = tree.create_element_node(None, "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_node_attr(pop_trig, "popovertarget", "bg-open");
    let _ = tree.dispatch_a11y_action(accesskit::ActionRequest {
        action: accesskit::Action::Click,
        target: accesskit::NodeId(krui_core::A11yId::from(pop_trig).0),
        data: None,
    });
    let dlg = elem(&mut tree, None, "dialog");
    tree.set_element_classes(dlg, &["dlg"]);
    assert!(tree.show_modal_dialog(dlg));
    let bg_btn = tree.create_element_node(None, "button", None, None, ElementRoleFlags::BUTTON);
    assert!(!tree.set_focus_to_node(bg_btn));
    assert!(tree.dispatch_key_escape());
    assert!(tree.set_focus_to_node(bg_btn));

    // `<details open="false">` opens on the very first `<summary>` click.
    let det = elem(&mut tree, None, "details");
    tree.set_node_attr(det, "open", "false");
    let sum = elem(&mut tree, Some(det), "summary");
    drop(tree.build_paint_scene(400, 400));
    let _ = tree.dispatch_a11y_action(accesskit::ActionRequest {
        action: accesskit::Action::Click,
        target: accesskit::NodeId(krui_core::A11yId::from(sum).0),
        data: None,
    });
    assert_eq!(tree.node_attr(det, "open").as_deref(), Some(""));

    // Multi-selected `<option>` is last-wins on reset and programmatic `value` syncs `ArrowUp`.
    let form = elem(&mut tree, None, "form");
    let sel = tree.create_element_node(Some(form), "select", None, None, ElementRoleFlags::NONE);
    tree.add_select_option(sel, "a", "A", false);
    tree.add_select_option(sel, "b", "B", true);
    tree.add_select_option(sel, "c", "C", true);
    tree.set_node_attr(sel, "value", "a");
    assert!(tree.reset_form(form));
    assert_eq!(tree.node_text(sel).as_deref(), Some("c"));
    tree.set_node_attr(sel, "value", "a");
    tree.set_node_attr(sel, "value", "c");
    assert!(tree.set_focus_to_node(sel));
    assert!(tree.dispatch_cursor_up());
    assert_eq!(tree.node_text(sel).as_deref(), Some("b"));

    // Same-value attribute reset restores `node.text` after user typing even without IME.
    let inp = tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(inp, "value", "hello");
    assert!(tree.set_focus_to_node(inp));
    assert!(tree.dispatch_key_text("!"));
    assert_eq!(tree.node_text(inp).as_deref(), Some("!hello"));
    tree.set_node_attr(inp, "value", "hello");
    assert_eq!(tree.node_text(inp).as_deref(), Some("hello"));
}

#[test]
fn round11_accesskit_label_forwards_click_and_submit_and_validity_updates() {
    let mut tree = ViewTree::new();
    // AccessKit Click on `<label for="save">` forwards click & form submit to `<button>`.
    let clicks = Rc::new(Cell::new(0_u32));
    let submits = Rc::new(Cell::new(0_u32));
    let (cl, sb) = (Rc::clone(&clicks), Rc::clone(&submits));
    let f2 = elem(&mut tree, None, "form");
    tree.set_on_submit(f2, move || sb.set(sb.get() + 1));
    let save = tree.create_element_node(Some(f2), "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_node_attr(save, "id", "save-btn");
    tree.set_node_attr(save, "type", "submit");
    tree.set_on_click(save, move || cl.set(cl.get() + 1));
    let lbl = elem(&mut tree, Some(f2), "label");
    tree.set_node_attr(lbl, "for", "save-btn");
    let _ = tree.dispatch_a11y_action(accesskit::ActionRequest {
        action: accesskit::Action::Click,
        target: accesskit::NodeId(krui_core::A11yId::from(lbl).0),
        data: None,
    });
    assert_eq!(clicks.get(), 1);
    assert_eq!(submits.get(), 1);

    // `ime_commit` and programmatic `checked` updates clear `:invalid`.
    let form = elem(&mut tree, None, "form");
    let req_inp =
        tree.create_element_node(Some(form), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(req_inp, "required", "true");
    let req_cb = tree.create_element_node(Some(form), "input", None, None, ElementRoleFlags::NONE);
    tree.set_node_attr(req_cb, "type", "checkbox");
    tree.set_node_attr(req_cb, "required", "true");
    assert!(!tree.submit_form(form));
    assert!(tree.is_invalid(req_inp));
    assert!(tree.is_invalid(req_cb));
    assert!(tree.set_focus_to_node(req_inp));
    assert!(tree.ime_commit("한"));
    assert!(!tree.is_invalid(req_inp));
    tree.set_checked(req_cb, true);
    assert!(!tree.is_invalid(req_cb));
    tree.set_checked(req_cb, false);
    assert!(!tree.submit_form(form));
    assert!(tree.is_invalid(req_cb));
    tree.set_node_attr(req_cb, "checked", "true");
    assert!(!tree.is_invalid(req_cb));
}

#[test]
fn round11_deferred_blur_change_and_wide_range_quantize() {
    let mut tree = ViewTree::new();
    // Deferred blur `on_change` fires when AccessKit SetValue matches already-spliced text.
    let blur_inp = tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT);
    let changes = Rc::new(Cell::new(0_u32));
    let ch = Rc::clone(&changes);
    tree.set_on_change(blur_inp, move |_| ch.set(ch.get() + 1));
    assert!(tree.set_focus_to_node(blur_inp));
    assert!(tree.ime_preedit("가", Some((3, 3))));
    let other = tree.create_element_node(None, "button", None, None, ElementRoleFlags::BUTTON);
    assert!(tree.set_focus_to_node(other));
    let _ = tree.dispatch_a11y_action(accesskit::ActionRequest {
        action: accesskit::Action::SetValue,
        target: accesskit::NodeId(krui_core::A11yId::from(blur_inp).0),
        data: Some(accesskit::ActionData::Value("가".into())),
    });
    assert_eq!(changes.get(), 1);

    // Wide range bounds do not overflow `f32` during quantization.
    let sl = tree.create_element_node(None, "input", None, None, ElementRoleFlags::NONE);
    tree.set_node_attr(sl, "type", "range");
    tree.set_node_attr(sl, "min", "-1e33");
    tree.set_node_attr(sl, "max", "1e33");
    tree.set_node_attr(sl, "step", "1e-6");
    tree.set_node_attr(sl, "value", "0");
    assert_eq!(tree.node_text(sl).as_deref(), Some("0"));
}

#[test]
fn round11_non_finite_insets_and_router_dead_anchor_reentrancy() {
    let mut tree = ViewTree::new();
    tree.add_author_stylesheet(
        ".bg { display: flex; flex-direction: column; width: 200px; height: 200px; overflow-y: scroll; }
         .tall { width: 200px; height: 500px; flex-shrink: 0; }",
    );
    // Non-finite `viewport_height` or `ime_bottom` does not falsely scroll or clamp.
    let sc = elem(&mut tree, None, "div");
    tree.set_element_classes(sc, &["bg"]);
    let tall = elem(&mut tree, Some(sc), "div");
    tree.set_element_classes(tall, &["tall"]);
    let inp = tree.create_element_node(Some(sc), "input", None, None, ElementRoleFlags::INPUT);
    drop(tree.build_paint_scene(200, 200));
    assert!(tree.set_focus_to_node(inp));
    tree.set_viewport_insets(
        krui_core::ViewportInsets {
            ime_bottom: 120.0,
            ..krui_core::ViewportInsets::default()
        },
        f32::NAN,
    );
    assert_eq!(tree.node_scroll_y(sc), Some(0.0));
    tree.set_viewport_insets(
        krui_core::ViewportInsets {
            ime_bottom: f32::INFINITY,
            ..krui_core::ViewportInsets::default()
        },
        200.0,
    );
    assert_eq!(tree.viewport_insets().ime_bottom, 120.0);

    // RouterOutlet dead-anchor reentrancy guard skips invoking factory after unmount.
    let session = krui_signals::ReactiveSession::new();
    session.enter(|| {
        let calls = Rc::new(Cell::new(0_u32));
        let cl = Rc::clone(&calls);
        let root = elem(&mut tree, None, "div");
        let tree_ref = tree.clone();
        let router = krui_core::create_router("a".to_string(), move |r| {
            if r == "a" {
                let calls_inner = Rc::clone(&cl);
                let mut tr = tree_ref.clone();
                return krui_core::ViewFragment::new(move |t, p| {
                    calls_inner.set(calls_inner.get() + 1);
                    krui_signals::Scope::current().on_cleanup(move || {
                        let _ = tr.unmount(root);
                    });
                    vec![elem(t, p, "div")]
                });
            }
            krui_core::ViewFragment::new(|t, p| vec![elem(t, p, "div")])
        });
        let outlet = krui_core::RouterOutlet::__krui_props_builder()
            .router(router.clone())
            .build_props();
        drop(outlet.mount(&mut tree, Some(root)));
        router.navigator().push("b".to_string());
        router.navigator().back();
        assert_eq!(calls.get(), 1);
    });
}
