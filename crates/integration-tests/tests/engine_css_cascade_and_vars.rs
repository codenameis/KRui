//! Engine regression suite: CSS cascade specificity, pseudo-states, `var()` inheritance, and `@property`.

#![cfg(test)]
#![forbid(unsafe_code)]

use krui_core::{ElementRoleFlags, ViewTree};
use krui_style::Color;
use krui_ui_types::NodeId;

fn elem(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    tag: &'static str,
    classes: &[&str],
) -> NodeId {
    let id = tree.create_element_node(parent, tag, None, None, ElementRoleFlags::NONE);
    tree.set_element_classes(id, classes);
    id
}

fn bg_color(tree: &ViewTree, id: NodeId) -> Color {
    tree.node_effective_paint(id)
        .expect("effective paint")
        .background_color
}

fn border_color(tree: &ViewTree, id: NodeId) -> Color {
    tree.node_effective_paint(id)
        .expect("effective paint")
        .border_color
}

#[test]
fn cascade_priority_important_inline_and_ancestor_hover() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .stage { width: 320px; height: 180px; }
        .btn { width: 100px; height: 32px; background-color: #111111; }
        .btn:hover { background-color: #2563eb; }
        .dark-true .btn:hover { background-color: #9333ea; }
        #imp-btn { background-color: #ef4444 !important; }
        #imp-btn:hover { background-color: #eab308; }
        "#,
    );
    let stage = elem(&mut tree, None, "div", &["stage"]);
    let btn = elem(&mut tree, Some(stage), "button", &["btn"]);
    let imp = tree.create_element_node(
        Some(stage),
        "button",
        Some("imp-btn".into()),
        None,
        ElementRoleFlags::BUTTON,
    );
    tree.set_element_classes(imp, &["btn"]);
    tree.set_inline_style(imp, "background-color: #06b6d4");

    drop(tree.build_paint_scene(320, 180));
    assert_eq!(
        bg_color(&tree, btn),
        Color::parse_css("#111111").expect("hex")
    );
    assert_eq!(
        bg_color(&tree, imp),
        Color::parse_css("#ef4444").expect("hex"),
        "!important author rule must override inline style"
    );

    let btn_rect = tree.node_layout(btn).expect("btn layout");
    let _ = tree.dispatch_pointer_move(btn_rect.x + 10.0, btn_rect.y + 10.0);
    drop(tree.build_paint_scene(320, 180));
    assert_eq!(
        bg_color(&tree, btn),
        Color::parse_css("#2563eb").expect("hex"),
        ":hover must restyle button background"
    );

    tree.set_element_classes(stage, &["stage", "dark-true"]);
    drop(tree.build_paint_scene(320, 180));
    assert_eq!(
        bg_color(&tree, btn),
        Color::parse_css("#9333ea").expect("hex"),
        "ancestor class change must restyle descendant :hover rule"
    );

    let imp_rect = tree.node_layout(imp).expect("imp layout");
    let _ = tree.dispatch_pointer_move(imp_rect.x + 10.0, imp_rect.y + 10.0);
    drop(tree.build_paint_scene(320, 180));
    assert_eq!(
        bg_color(&tree, imp),
        Color::parse_css("#ef4444").expect("hex"),
        "!important rule must hold over non-important :hover"
    );
}

#[test]
fn checked_disabled_and_invalid_selectors_apply_cleanly() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .wrap { width: 200px; height: 100px; }
        input { width: 24px; height: 24px; border: 2px solid #334155; background-color: #ffffff; }
        input[type="checkbox"]:checked:disabled {
            background-color: #16a34a;
            border-color: #14532d;
        }
        input[type="text"]:required {
            background-color: #fef3c7;
        }
        input[type="text"]:invalid {
            border-color: #dc2626;
        }
        "#,
    );
    let wrap = elem(&mut tree, None, "div", &["wrap"]);
    let chk = tree.create_element_node(Some(wrap), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(chk, "type", "checkbox");
    tree.set_checked(chk, true);
    tree.set_disabled(chk, true);

    let req = tree.create_element_node(Some(wrap), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(req, "type", "text");
    tree.set_node_attr(req, "required", "true");
    tree.set_invalid(req, true);

    drop(tree.build_paint_scene(200, 100));
    assert_eq!(
        bg_color(&tree, chk),
        Color::parse_css("#16a34a").expect("hex")
    );
    assert_eq!(
        border_color(&tree, chk),
        Color::parse_css("#14532d").expect("hex")
    );
    assert_eq!(
        bg_color(&tree, req),
        Color::parse_css("#fef3c7").expect("hex"),
        ":required selector must match input with required attr"
    );
    assert_eq!(
        border_color(&tree, req),
        Color::parse_css("#dc2626").expect("hex"),
        ":invalid selector must match invalidated input"
    );
}

#[test]
fn custom_property_inheritance_fallback_and_at_property_validation() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        @property --badge-bg {
            syntax: "<color>";
            inherits: true;
            initial-value: #0ea5e9;
        }
        .theme-root { --accent: #10b981; --badge-bg: #7c3aed; }
        .override-bad { --badge-bg: 42px; }
        .card { width: 80px; height: 30px; background-color: var(--accent, #f97316); }
        .fallback { width: 80px; height: 30px; background-color: var(--missing, #f59e0b); }
        .badge { width: 80px; height: 30px; background-color: var(--badge-bg); }
        "#,
    );
    let root = elem(&mut tree, None, "div", &["theme-root"]);
    let card = elem(&mut tree, Some(root), "div", &["card"]);
    let fb = elem(&mut tree, Some(root), "div", &["fallback"]);
    let valid_badge = elem(&mut tree, Some(root), "div", &["badge"]);
    let bad_scope = elem(&mut tree, Some(root), "div", &["override-bad"]);
    let bad_badge = elem(&mut tree, Some(bad_scope), "div", &["badge"]);
    let standalone_bad = elem(&mut tree, None, "div", &["override-bad"]);
    let standalone_badge = elem(&mut tree, Some(standalone_bad), "div", &["badge"]);

    drop(tree.build_paint_scene(320, 200));
    assert_eq!(
        bg_color(&tree, card),
        Color::parse_css("#10b981").expect("hex"),
        "inherited var(--accent) must resolve on child"
    );
    assert_eq!(
        bg_color(&tree, fb),
        Color::parse_css("#f59e0b").expect("hex"),
        "undefined var() must use fallback value"
    );
    assert_eq!(
        bg_color(&tree, valid_badge),
        Color::parse_css("#7c3aed").expect("hex")
    );
    assert_eq!(
        bg_color(&tree, bad_badge),
        Color::parse_css("#7c3aed").expect("hex"),
        "invalid @property value '42px' with inherits: true keeps inherited '#7c3aed'"
    );
    assert_eq!(
        bg_color(&tree, standalone_badge),
        Color::parse_css("#0ea5e9").expect("hex"),
        "invalid @property value '42px' without inherited parent falls back to initial-value '#0ea5e9'"
    );
}
