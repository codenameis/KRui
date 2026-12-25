#![cfg(test)]
//! Host-free unit and integration tests for `krui_web::WebDomTree` and `MockDomBackend`.

use krui_signals::Signal;
use krui_web::{DomNodeId, MockDomBackend, WebDomTree};

fn with_mock<R>(tree: &WebDomTree, f: impl FnOnce(&MockDomBackend) -> R) -> R {
    tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("expected MockDomBackend");
        f(mock)
    })
}

#[test]
fn retained_ops_dedup_stylesheets_place_anchor_nodes_and_cleanup_subtrees() {
    let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    assert!(tree.register_scoped_stylesheet("card-scope", ".card { opacity: 1; }"));
    assert!(!tree.register_scoped_stylesheet("card-scope", ".card { opacity: 1; }"));
    with_mock(&tree, |mock| {
        assert_eq!(mock.stylesheets().len(), 1);
    });

    let root = tree.create_html_element(None, "div");
    let anchor = tree.create_anchor_node(Some(root));
    let item_a = tree.create_html_element(Some(root), "span");
    let item_b = tree.create_html_element(Some(root), "span");
    tree.place_dom_nodes_before_anchor(Some(root), anchor, &[item_b, item_a]);
    with_mock(&tree, |mock| {
        assert_eq!(mock.children_of(root), &[item_b, item_a, anchor]);
    });

    tree.set_node_attr(item_a, "data-state", "open");
    tree.set_css_var(item_a, "--accent", "#38bdf8");
    tree.set_css_var(item_a, "--calc", "calc(10px + 2px)");
    tree.set_css_var(item_a, "ignored-prop", "12px");
    tree.set_css_var(item_a, "--", "12px");
    tree.set_css_var(item_a, "--bad-bs", "foo\\");
    tree.set_css_var(item_a, "--bad-cmt", "/*x");
    tree.set_css_var(item_a, "--bad-dq", "\"");
    tree.set_css_var(item_a, "--bad-sq", "'");
    tree.set_css_var(item_a, "--bad-open-b", "{");
    tree.set_css_var(item_a, "--bad-close-b", "}");
    tree.set_css_var(item_a, "--bad-nl", "1\n2");
    tree.set_css_var(item_a, "--bad-cr", "1\r2");
    tree.set_css_var(item_a, "--bad-semi", "1;color:red");
    tree.set_css_var(item_a, "--bad-ff", "1\u{000C}px");
    tree.set_css_var(item_a, "--bad-shy", "1\u{00AD}px");
    tree.set_css_var(item_a, "--bad-alm", "1\u{061C}px");
    tree.set_css_var(item_a, "--bad-ls", "1\u{2028}px");
    tree.set_css_var(item_a, "--bad-rlo", "1\u{202E}px");
    tree.set_css_var(item_a, "--bad-bom", "1\u{FEFF}px");
    tree.set_css_var(item_a, "--bad-open-fn", "var(--x");
    tree.set_css_var(item_a, "--bad-open-brk", "[");
    tree.set_css_var(item_a, "--bad-misnest", "([)]");
    tree.set_css_var(item_a, "--bad\u{200B}zw", "1px");
    tree.set_css_var(item_a, "--bad\u{2060}wj", "1px");
    with_mock(&tree, |mock| {
        let node = mock.node(item_a).expect("item_a node");
        assert_eq!(
            node.attrs.get("data-state").map(String::as_str),
            Some("open")
        );
        assert_eq!(
            node.style_props.get("--accent").map(String::as_str),
            Some("#38bdf8")
        );
        assert_eq!(
            node.style_props.get("--calc").map(String::as_str),
            Some("calc(10px + 2px)")
        );
        assert_eq!(node.style_props.len(), 2);
        assert!(!node.style_props.contains_key("ignored-prop"));
    });

    tree.remove_node_attr(item_a, "data-state");
    with_mock(&tree, |mock| {
        assert!(!mock
            .node(item_a)
            .expect("item_a node")
            .attrs
            .contains_key("data-state"));
    });

    tree.set_on_click(item_a, || {});
    with_mock(&tree, |mock| {
        assert_eq!(mock.active_listener_count(), 1);
    });
    tree.unmount_dom_node(root);
    with_mock(&tree, |mock| {
        assert_eq!(mock.active_listener_count(), 0);
        assert!(mock.node(root).is_none());
        assert!(mock.node(item_a).is_none());
        assert!(mock.node(item_b).is_none());
        assert!(mock.node(anchor).is_none());
    });
}

#[test]
fn reactive_signal_bindings_and_events_update_mock_dom_and_detach_on_unmount() {
    let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let label_sig = Signal::new("초기".to_string());
    let checked_sig = Signal::new(false);
    let clicks = std::rc::Rc::new(std::cell::Cell::new(0u32));

    let root = tree.create_html_element(None, "div");
    let text_el = tree.create_html_element(Some(root), "span");
    let chk_el = tree.create_html_element(Some(root), "input");
    tree.bind_dynamic_text(text_el, move || label_sig.get());
    tree.bind_checked(chk_el, move || checked_sig.get());

    let clicks_cb = std::rc::Rc::clone(&clicks);
    tree.set_on_click(text_el, move || {
        clicks_cb.set(clicks_cb.get() + 1);
        label_sig.set("변경됨".to_string());
        checked_sig.set(true);
    });

    with_mock(&tree, |mock| {
        assert_eq!(mock.node(text_el).expect("text_el").text, "초기");
        assert!(!mock.node(chk_el).expect("chk_el").checked);
    });

    let node_id: DomNodeId = text_el;
    let handlers = with_mock(&tree, |mock| mock.click_handlers(node_id));
    for handler in handlers {
        handler();
    }
    assert_eq!(clicks.get(), 1);
    with_mock(&tree, |mock| {
        assert_eq!(mock.node(text_el).expect("text_el").text, "변경됨");
        assert!(mock.node(chk_el).expect("chk_el").checked);
    });

    tree.unmount_dom_node(root);
    with_mock(&tree, |mock| {
        assert_eq!(mock.active_listener_count(), 0);
    });
}

#[test]
fn unmounted_node_paint_effect_is_disposed_and_does_not_resurrect_node() {
    let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let root = tree.create_html_element(None, "div");
    let child = tree.create_html_element(Some(root), "div");
    let x_sig = Signal::new(10.0_f32);
    let eval_count = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let eval_c = std::rc::Rc::clone(&eval_count);
    tree.bind_paint_eval(
        child,
        move || {
            eval_c.set(eval_c.get() + 1);
            x_sig.get()
        },
        |p, v| p.transform.translate_x = v,
    );
    assert_eq!(eval_count.get(), 1);
    tree.unmount_dom_node(child);
    tree.set_node_animate_flip(child, true);
    x_sig.set(99.0);
    assert_eq!(
        eval_count.get(),
        1,
        "unmounted node effect must not re-run while parent scope is live"
    );
    with_mock(&tree, |mock| {
        assert!(mock.node(child).is_none());
    });
}
