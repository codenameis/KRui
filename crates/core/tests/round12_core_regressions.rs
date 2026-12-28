//! Round 12 regression tests for `krui-core` Wave A fixes.

use krui_core::{ElementRoleFlags, ViewTree};
use krui_scene::DrawPrimitive;
use krui_signals::{Scope, Signal};
use krui_style::Dimension;
use krui_ui_types::NodeId;

fn elem(
    tree: &mut ViewTree,
    parent: Option<krui_ui_types::NodeId>,
    tag: &'static str,
) -> krui_ui_types::NodeId {
    tree.create_element_node(parent, tag, None, None, ElementRoleFlags::NONE)
}

#[test]
fn opacity_binding_rejects_nan_without_corrupting_reapplier() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(".op { width: 40px; height: 40px; opacity: 0.8; }");
    let box_n = elem(&mut tree, None, "div");
    tree.set_element_classes(box_n, &["op"]);
    let op = Signal::new(0.4_f32);
    tree.bind_paint_opacity(box_n, op);
    drop(tree.build_paint_scene(200, 100));
    assert!((tree.node_computed_style(box_n).expect("s1").paint.opacity - 0.4).abs() < 1e-4);

    op.set(f32::NAN);
    tree.add_author_stylesheet(".extra { color: rgb(1, 2, 3); }");
    drop(tree.build_paint_scene(200, 100));
    assert!(
        (tree.node_computed_style(box_n).expect("s2").paint.opacity - 0.4).abs() < 1e-4,
        "NaN must not overwrite reapplier last_val and let CSS 0.8 win"
    );
}

#[test]
fn scoped_paint_and_layout_eval_bindings_clean_up_on_scope_dispose() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(".box { width: 100px; height: 40px; opacity: 0.9; }");
    let box_n = elem(&mut tree, None, "div");
    tree.set_element_classes(box_n, &["box"]);
    let scope = Scope::new();
    scope.run(|| {
        tree.bind_paint_eval(box_n, || 0.3_f32, |p, v| p.opacity = v);
        tree.bind_layout_eval(box_n, || 180.0_f32, |l, v| l.width = Dimension::Px(v));
    });
    drop(tree.build_paint_scene(300, 100));
    let st1 = tree.node_computed_style(box_n).expect("st1");
    assert!((st1.paint.opacity - 0.3).abs() < 1e-4);
    assert_eq!(st1.layout.width, Dimension::Px(180.0));

    scope.dispose();
    drop(tree.build_paint_scene(300, 100));
    let st2 = tree.node_computed_style(box_n).expect("st2");
    assert!((st2.paint.opacity - 0.9).abs() < 1e-4);
    assert_eq!(st2.layout.width, Dimension::Px(100.0));
}

#[test]
fn gap_binding_clears_row_and_column_gap_and_clamps_negative_sizes() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        ".grid { display: flex; row-gap: 20px; column-gap: 30px; width: 100px; height: 50px; padding: 10px; }",
    );
    let grid = elem(&mut tree, None, "div");
    tree.set_element_classes(grid, &["grid"]);
    tree.bind_layout_gap_px(grid, Signal::new(8.0));
    tree.bind_layout_width_px(grid, Signal::new(-5.0));
    tree.bind_layout_height_px(grid, Signal::new(-3.0));
    tree.bind_layout_padding_px(grid, Signal::new(-2.0));
    drop(tree.build_paint_scene(200, 200));

    let lay = tree.node_computed_style(grid).expect("lay").layout;
    assert_eq!(lay.gap, 8.0);
    assert_eq!(lay.row_gap, None);
    assert_eq!(lay.column_gap, None);
    assert_eq!(lay.width, Dimension::Px(0.0));
    assert_eq!(lay.height, Dimension::Px(0.0));
    assert_eq!(lay.padding.left, 0.0);
}

#[test]
fn add_author_stylesheet_invalidates_document_stylesheet_hash() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    let sheet = ".doc { width: 40px; height: 40px; opacity: 0.5; }";
    let n = elem(&mut tree, None, "div");
    tree.set_element_classes(n, &["doc"]);
    tree.set_document_stylesheets(&[sheet]);
    drop(tree.build_paint_scene(100, 100));
    assert!((tree.node_computed_style(n).expect("d1").paint.opacity - 0.5).abs() < 1e-4);

    tree.add_author_stylesheet(".doc { opacity: 0.2; }");
    drop(tree.build_paint_scene(100, 100));
    assert!((tree.node_computed_style(n).expect("d2").paint.opacity - 0.2).abs() < 1e-4);

    tree.set_document_stylesheets(&[sheet]);
    drop(tree.build_paint_scene(100, 100));
    assert!(
        (tree.node_computed_style(n).expect("d3").paint.opacity - 0.5).abs() < 1e-4,
        "set_document_stylesheets must re-apply after add_author_stylesheet invalidated hash"
    );
}

#[test]
fn checkable_and_range_role_setters_sync_type_attr_to_stylo() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        "input[type='checkbox'] { opacity: 0.25; } input[type='radio'] { opacity: 0.5; } input[type='range'] { opacity: 0.75; }",
    );
    let cb = elem(&mut tree, None, "input");
    let rb = elem(&mut tree, None, "input");
    let rg = elem(&mut tree, None, "input");
    tree.set_checkbox_role(cb);
    tree.set_radio_role(rb);
    tree.set_range_bounds(rg, 0.0, 100.0, 1.0);
    drop(tree.build_paint_scene(200, 100));

    assert_eq!(tree.node_attr(cb, "type").as_deref(), Some("checkbox"));
    assert_eq!(tree.node_attr(rb, "type").as_deref(), Some("radio"));
    assert_eq!(tree.node_attr(rg, "type").as_deref(), Some("range"));
    assert!((tree.node_computed_style(cb).expect("cb").paint.opacity - 0.25).abs() < 1e-4);
    assert!((tree.node_computed_style(rb).expect("rb").paint.opacity - 0.5).abs() < 1e-4);
    assert!((tree.node_computed_style(rg).expect("rg").paint.opacity - 0.75).abs() < 1e-4);
}

#[test]
fn checkbox_set_checked_dom_attr_and_reset_sync_text() {
    let mut tree = ViewTree::new();
    let form = elem(&mut tree, None, "form");
    let cb = elem(&mut tree, Some(form), "input");
    tree.set_checkbox_role(cb);

    tree.set_checked(cb, false);
    assert_eq!(tree.node_text(cb).as_deref(), Some("false"));
    tree.set_checked(cb, true);
    assert_eq!(tree.node_text(cb).as_deref(), Some("true"));
    tree.set_node_attr(cb, "checked", "false");
    assert_eq!(tree.node_text(cb).as_deref(), Some("false"));
    tree.set_node_attr(cb, "checked", "true");
    assert_eq!(tree.node_text(cb).as_deref(), Some("true"));
    assert!(tree.reset_form(form));
    assert_eq!(tree.node_text(cb).as_deref(), Some("false"));
}

#[test]
fn popover_attr_removal_updates_a11y_and_blurs_outside_modal() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    let outside = tree.create_element_node(None, "button", None, None, ElementRoleFlags::BUTTON);
    let dlg = elem(&mut tree, None, "dialog");
    let inside =
        tree.create_element_node(Some(dlg), "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_node_attr(outside, "aria-label", "outside-btn");
    tree.set_node_attr(inside, "aria-label", "inside-btn");
    tree.set_node_attr(dlg, "popover", "auto");
    tree.set_node_attr(dlg, "open", "");
    tree.set_node_attr(dlg, "modal", "");
    assert!(tree.set_focus_to_node(outside));
    let u1 = tree.build_accessibility_tree(200.0, 200.0);
    assert!(
        u1.nodes
            .iter()
            .any(|(_, n)| n.label() == Some("outside-btn"))
    );

    tree.remove_node_attr(dlg, "popover");
    assert_eq!(tree.focused_node_id(), None);
    let u2 = tree.build_accessibility_tree(200.0, 200.0);
    assert!(
        !u2.nodes
            .iter()
            .any(|(_, n)| n.label() == Some("outside-btn")),
        "removing popover on open modal dialog must mark a11y dirty and isolate tree"
    );
    assert!(
        u2.nodes
            .iter()
            .any(|(_, n)| n.label() == Some("inside-btn"))
    );
}

#[test]
fn progress_fill_ratio_falls_back_to_value_attr_for_non_numeric_text() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        ".bar { width: 200px; height: 20px; background-color: rgb(10, 10, 10); }",
    );
    let prog = tree.create_element_node(None, "progress", None, None, ElementRoleFlags::NONE);
    tree.set_element_classes(prog, &["bar"]);
    tree.set_node_attr(prog, "value", "50");
    tree.set_node_attr(prog, "max", "100");
    tree.set_static_text(prog, "Loading...");
    assert_eq!(tree.node_text(prog).as_deref(), Some("Loading..."));
    let (scene, _) = tree.build_paint_scene(300, 100);
    assert!(
        scene.primitives.iter().any(|p| matches!(
            p,
            DrawPrimitive::StyledBox { rect, .. }
                if rect.x.abs() < 1.0
                    && (rect.width - 100.0).abs() < 1.0
                    && (rect.height - 20.0).abs() < 1.0
        )),
        "expected 50% progress fill rect (x=0, w=100, h=20) from value attribute fallback"
    );
}

#[test]
fn round13_declarative_checked_and_radio_initial_checked_reset() {
    let mut tree = ViewTree::new();
    let form = elem(&mut tree, None, "form");
    let cb = elem(&mut tree, Some(form), "input");
    tree.set_checkbox_role(cb);
    tree.set_node_attr(cb, "checked", "true");
    assert!(tree.is_checked(cb));
    assert!(tree.reset_form(form));
    assert!(
        tree.is_checked(cb),
        "declarative checked must survive reset"
    );

    let r1 = elem(&mut tree, Some(form), "input");
    let r2 = elem(&mut tree, Some(form), "input");
    tree.set_radio_role(r1);
    tree.set_radio_role(r2);
    tree.set_control_name(r1, "grp");
    tree.set_control_name(r2, "grp");
    tree.set_checked(r1, true);
    tree.set_checked(r2, true);
    assert!(tree.is_checked(r2) && !tree.is_checked(r1));
    assert!(tree.reset_form(form));
    assert!(
        tree.is_checked(r1) && !tree.is_checked(r2),
        "radio reset must restore only r1"
    );
}

#[test]
fn round13_radio_modal_trap_range_step_and_hidden_form_reset() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(".hid { display: none; }");
    let r_bg = elem(&mut tree, None, "input");
    tree.set_radio_role(r_bg);
    tree.set_control_name(r_bg, "mgrp");
    let dlg = elem(&mut tree, None, "dialog");
    let r_in = elem(&mut tree, Some(dlg), "input");
    tree.set_radio_role(r_in);
    tree.set_control_name(r_in, "mgrp");
    assert!(tree.show_modal_dialog(dlg));
    assert!(tree.set_focus_to_node(r_in));
    let _ = tree.dispatch_cursor_right();
    assert_eq!(tree.focused_node_id(), Some(r_in));
    assert!(!tree.is_checked(r_bg));
    assert!(tree.close_dialog(dlg));

    let rg0 = elem(&mut tree, None, "input");
    tree.set_range_bounds(rg0, 0.0, 10.0, 0.0);
    let rgn = elem(&mut tree, None, "input");
    tree.set_range_bounds(rgn, 0.0, 10.0, -5.0);
    assert!(tree.set_focus_to_node(rg0));
    let _ = tree.dispatch_cursor_right();
    assert_eq!(tree.node_range_value(rg0), Some(1.0));
    assert!(tree.set_focus_to_node(rgn));
    let _ = tree.dispatch_cursor_right();
    assert_eq!(tree.node_range_value(rgn), Some(1.0));

    let form = elem(&mut tree, None, "form");
    let hid = tree.create_element_node(Some(form), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_element_classes(hid, &["hid"]);
    tree.set_node_attr(hid, "value", "changed");
    drop(tree.build_paint_scene(200, 200));
    assert!(tree.reset_form(form));
    assert_eq!(tree.node_text(hid).as_deref(), Some(""));
}

#[test]
fn round13_stale_blur_commit_hidden_ime_and_stale_role_guards() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(".vh { visibility: hidden; }");
    let a = tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT);
    let b = tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT);
    assert!(tree.set_focus_to_node(a));
    assert!(tree.ime_preedit("한", Some((0, 1))));
    assert!(tree.set_focus_to_node(b));
    tree.set_node_attr(a, "value", "XYZ");
    let _ = tree.ime_commit("漢");
    assert_eq!(tree.node_text(a).as_deref(), Some("XYZ"));

    tree.set_element_classes(b, &["vh"]);
    drop(tree.build_paint_scene(200, 200));
    assert!(!tree.ime_preedit("가", Some((0, 1))));

    let dead = elem(&mut tree, None, "input");
    let _ = tree.unmount(dead);
    tree.set_checkbox_role(dead);
    tree.set_range_bounds(dead, 0.0, 10.0, 1.0);
    let ak = tree.build_accessibility_tree(200.0, 200.0);
    let dead_ak = krui_ui_types::A11yId::from(dead).0;
    assert!(!ak.nodes.iter().any(|(id, _)| id.0 == dead_ak));
}

#[test]
fn round13_close_dialog_closes_descendant_open_popovers() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet("[popover] { opacity: 0.2; } [popover]:open { opacity: 0.9; }");
    let dlg = elem(&mut tree, None, "dialog");
    let trig = tree.create_element_node(Some(dlg), "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_node_attr(trig, "popovertarget", "dlg-pop");
    let pop = elem(&mut tree, Some(dlg), "div");
    tree.set_node_attr(pop, "id", "dlg-pop");
    tree.set_node_attr(pop, "popover", "auto");
    assert!(tree.show_modal_dialog(dlg));
    drop(tree.build_paint_scene(200, 200));
    assert!(tree.set_focus_to_node(trig));
    assert!(tree.dispatch_key_activate());
    drop(tree.build_paint_scene(200, 200));
    assert!((tree.node_computed_style(pop).expect("open").paint.opacity - 0.9).abs() < 1e-4);

    assert!(tree.close_dialog(dlg));
    assert!(tree.show_modal_dialog(dlg));
    drop(tree.build_paint_scene(200, 200));
    assert!(
        (tree.node_computed_style(pop).expect("reopen").paint.opacity - 0.2).abs() < 1e-4,
        "popover inside closed dialog must not resurrect open when dialog reopens"
    );
}

#[test]
fn round13_router_direct_dead_anchor_unmount_leaks_zero_nodes() {
    use krui_core::{Router, RouterOutlet, ViewFragment};
    use std::cell::Cell;
    use std::rc::Rc;

    let mut tree = ViewTree::new();
    let root = elem(&mut tree, None, "div");
    let anchor_slot: Rc<Cell<Option<NodeId>>> = Rc::new(Cell::new(None));
    let anchor_clone = Rc::clone(&anchor_slot);
    let router = Router::new("a", move |r: &&'static str| {
        if *r == "b" {
            let ac = Rc::clone(&anchor_clone);
            ViewFragment::new(move |t: &mut ViewTree, parent: Option<NodeId>| {
                let node = elem(t, parent, "div");
                if let Some(a) = ac.get() {
                    let _ = t.unmount(a);
                }
                vec![node]
            })
        } else {
            ViewFragment::new(|t: &mut ViewTree, parent: Option<NodeId>| {
                vec![elem(t, parent, "div")]
            })
        }
    });
    let ids = RouterOutlet::__krui_props_builder()
        .router(router.clone())
        .build_props()
        .mount(&mut tree, Some(root));
    anchor_slot.set(Some(ids[0]));
    router.navigator().push("b");
    assert_eq!(
        tree.node_count(),
        1,
        "only root should remain after anchor unmount during route mount"
    );
}

#[test]
fn round14_dialog_open_attr_close_and_role_switch_secret_cleanup() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet("[popover] { opacity: 0.2; } [popover]:open { opacity: 0.9; }");
    let dlg = elem(&mut tree, None, "dialog");
    let trig = tree.create_element_node(Some(dlg), "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_node_attr(trig, "popovertarget", "r14-pop");
    let pop = elem(&mut tree, Some(dlg), "div");
    tree.set_node_attr(pop, "id", "r14-pop");
    tree.set_node_attr(pop, "popover", "auto");
    assert!(tree.show_modal_dialog(dlg));
    drop(tree.build_paint_scene(200, 200));
    assert!(tree.set_focus_to_node(trig));
    assert!(tree.dispatch_key_activate());
    drop(tree.build_paint_scene(200, 200));
    assert!((tree.node_computed_style(pop).expect("open").paint.opacity - 0.9).abs() < 1e-4);

    tree.remove_node_attr(dlg, "open");
    tree.set_node_attr(dlg, "open", "");
    drop(tree.build_paint_scene(200, 200));
    assert!((tree.node_computed_style(pop).expect("closed").paint.opacity - 0.2).abs() < 1e-4);
    let bg = tree.create_element_node(None, "button", None, None, ElementRoleFlags::BUTTON);
    assert!(tree.set_focus_to_node(bg));

    let n = elem(&mut tree, None, "input");
    tree.set_node_attr(n, "type", "password");
    tree.set_node_attr(n, "value", "1234");
    tree.set_range_bounds(n, 0.0, 100.0, 1.0);
    tree.set_static_text(n, "42");
    let ak = tree.build_accessibility_tree(200.0, 200.0);
    let nid = krui_ui_types::A11yId::from(n).0;
    let node = ak.nodes.iter().find(|(id, _)| id.0 == nid).expect("slider");
    assert_eq!(node.1.value(), Some("42"));
    assert_ne!(node.1.value(), Some("••••"));
}

#[test]
fn round14_static_text_clears_ime_data_uri_case_and_paint_nan_guard() {
    use std::cell::Cell;
    use std::rc::Rc;

    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    let inp = tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT);
    let other = tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT);
    assert!(tree.set_focus_to_node(inp));
    assert!(tree.ime_preedit("か", Some((0, 1))));
    assert!(tree.set_focus_to_node(other));
    tree.set_static_text(inp, "helloか");
    let _ = tree.ime_commit("漢");
    assert_eq!(tree.node_text(inp).as_deref(), Some("helloか"));

    let img = elem(&mut tree, None, "img");
    tree.set_node_attr(
        img,
        "src",
        "DATA:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'/>",
    );
    assert!(tree.node_media_error(img).is_none());

    let box_n = elem(&mut tree, None, "div");
    let rad = Signal::new(8.0_f32);
    let blur = Signal::new(4.0_f32);
    tree.bind_paint_eval(box_n, move || rad.get(), |p, v| p.border_radius = v);
    tree.bind_paint_eval(box_n, move || blur.get(), |p, v| p.backdrop_blur_px = v);
    rad.set(f32::NAN);
    blur.set(f32::NAN);
    drop(tree.build_paint_scene(200, 100));
    let ps = tree.node_computed_style(box_n).expect("box").paint;
    assert_eq!(ps.border_radius, 8.0);
    assert_eq!(ps.backdrop_blur_px, 4.0);

    let r1 = elem(&mut tree, None, "input");
    let r2 = elem(&mut tree, None, "input");
    tree.set_radio_role(r1);
    tree.set_radio_role(r2);
    tree.set_control_name(r1, "r14g");
    tree.set_control_name(r2, "r14g");
    let hits = Rc::new(Cell::new(0_usize));
    let h1 = Rc::clone(&hits);
    let h2 = Rc::clone(&hits);
    tree.set_on_checked_change(r1, move |_| h1.set(h1.get() + 1));
    tree.set_on_checked_change(r2, move |_| h2.set(h2.get() + 1));
    tree.set_checked(r1, true);
    tree.set_checked(r2, true);
    assert_eq!(hits.get(), 0);
}

#[test]
fn round14_slider_drag_extreme_f32_bounds_stays_finite() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    let rg = elem(&mut tree, None, "input");
    tree.set_range_bounds(rg, -1e38, 1e38, 1.0);
    drop(tree.build_paint_scene(300, 100));
    let rect = tree.node_layout(rg).expect("slider rect");
    let cx = rect.x + rect.width * 0.5;
    let cy = rect.y + rect.height * 0.5;
    let _ = tree.dispatch_pointer_down(cx, cy);
    let val = tree.node_range_value(rg).expect("range val");
    assert!(val.is_finite() && val.abs() < 1e37, "got {val}");
}

#[test]
fn round15_radio_activation_without_on_checked_change_fires_input_and_change() {
    use std::cell::RefCell;
    use std::rc::Rc;

    let mut tree = ViewTree::new();
    let r = elem(&mut tree, None, "input");
    tree.set_radio_role(r);
    tree.set_control_name(r, "r15-no-cc");
    tree.set_static_text(r, "opt-a");
    let inputs = Rc::new(RefCell::new(Vec::<String>::new()));
    let changes = Rc::new(RefCell::new(Vec::<String>::new()));
    let inp_log = Rc::clone(&inputs);
    let chg_log = Rc::clone(&changes);
    tree.set_on_input(r, move |v| inp_log.borrow_mut().push(v));
    tree.set_on_change(r, move |v| chg_log.borrow_mut().push(v));

    assert!(tree.set_focus_to_node(r));
    assert!(tree.dispatch_key_activate());
    assert!(tree.is_checked(r));
    assert_eq!(*inputs.borrow(), vec!["opt-a"]);
    assert_eq!(*changes.borrow(), vec!["opt-a"]);

    assert!(tree.dispatch_key_activate());
    assert_eq!(inputs.borrow().len(), 1);
    assert_eq!(changes.borrow().len(), 1);
}

#[test]
fn round15_layout_slot_cleanup_preserves_frame0_layout_transition() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        ".anim { width: 100px; height: 40px; transition: width 200ms linear; }",
    );
    let n = elem(&mut tree, None, "div");
    tree.set_element_classes(n, &["anim"]);
    drop(tree.build_paint_scene(400, 100));

    let scope = Scope::new();
    let w_sig = Signal::new(300.0_f32);
    scope.run(|| {
        tree.bind_layout_width_px(n, w_sig);
    });
    drop(tree.build_paint_scene(400, 100));
    let _ = tree.tick_transitions(0.25);
    drop(tree.build_paint_scene(400, 100));
    let before = tree.node_layout(n).expect("bound rect").width;
    assert!((before - 300.0).abs() < 1.0, "expected 300px, got {before}");

    scope.dispose();
    drop(tree.build_paint_scene(400, 100));
    let frame0 = tree.node_layout(n).expect("frame0 rect").width;
    assert!(
        (frame0 - 300.0).abs() < 5.0,
        "frame 0 must start at 300px instead of jumping to 100px, got {frame0}"
    );
    let _ = tree.tick_transitions(0.1);
    drop(tree.build_paint_scene(400, 100));
    let mid = tree.node_layout(n).expect("mid rect").width;
    assert!(
        (mid - 200.0).abs() < 15.0,
        "expected mid-transition ~200px, got {mid}"
    );
}

#[test]
fn round15_radio_initial_unchecked_survives_first_selection_and_resets() {
    let mut tree = ViewTree::new();
    let form = elem(&mut tree, None, "form");
    let r1 = elem(&mut tree, Some(form), "input");
    let r2 = elem(&mut tree, Some(form), "input");
    tree.set_radio_role(r1);
    tree.set_radio_role(r2);
    tree.set_control_name(r1, "r15-grp");
    tree.set_control_name(r2, "r15-grp");
    tree.set_checked(r1, false);
    tree.set_checked(r2, false);
    tree.set_checked(r1, true);
    assert!(tree.is_checked(r1) && !tree.is_checked(r2));
    assert!(tree.reset_form(form));
    assert!(
        !tree.is_checked(r1) && !tree.is_checked(r2),
        "reset must restore initially unchecked radio group"
    );
}

#[test]
fn round15_dialog_close_preserves_popover_focus_blur_change_and_ime_callbacks() {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    for (use_false_attr, with_preedit) in
        [(false, false), (true, false), (false, true), (true, true)]
    {
        let mut tree = ViewTree::new();
        tree.set_unstyled(true);
        let dlg = elem(&mut tree, None, "dialog");
        let trig =
            tree.create_element_node(Some(dlg), "button", None, None, ElementRoleFlags::BUTTON);
        tree.set_node_attr(trig, "popovertarget", "r15-pop");
        let pop = elem(&mut tree, Some(dlg), "div");
        tree.set_node_attr(pop, "id", "r15-pop");
        tree.set_node_attr(pop, "popover", "auto");
        let inp = tree.create_element_node(Some(pop), "input", None, None, ElementRoleFlags::INPUT);
        let blurred = Rc::new(Cell::new(false));
        let changed = Rc::new(RefCell::new(Vec::<String>::new()));
        let ime_inputs = Rc::new(RefCell::new(Vec::<String>::new()));
        let b = Rc::clone(&blurred);
        let c = Rc::clone(&changed);
        let i = Rc::clone(&ime_inputs);
        tree.set_on_blur(inp, move || b.set(true));
        tree.set_on_change(inp, move |v| c.borrow_mut().push(v));
        tree.set_on_input(inp, move |v| i.borrow_mut().push(v));

        assert!(tree.show_modal_dialog(dlg));
        drop(tree.build_paint_scene(200, 200));
        assert!(tree.set_focus_to_node(trig));
        assert!(tree.dispatch_key_activate());
        drop(tree.build_paint_scene(200, 200));
        assert!(tree.set_focus_to_node(inp));
        if with_preedit {
            assert!(tree.ime_preedit("a", Some((0, 1))));
        } else {
            assert!(tree.ime_commit("x"));
        }
        if use_false_attr {
            tree.set_node_attr(dlg, "open", "false");
        } else {
            tree.remove_node_attr(dlg, "open");
        }
        assert!(
            blurred.get(),
            "on_blur lost (use_false_attr={use_false_attr}, with_preedit={with_preedit})"
        );
        if with_preedit {
            assert_eq!(
                *ime_inputs.borrow(),
                vec!["a"],
                "ime_blur_input lost (use_false_attr={use_false_attr})"
            );
        } else {
            assert_eq!(
                *changed.borrow(),
                vec!["x"],
                "on_change lost (use_false_attr={use_false_attr})"
            );
        }
    }
}
