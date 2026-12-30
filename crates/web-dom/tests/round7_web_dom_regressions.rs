#![cfg(test)]
//! Regression tests for `krui-web` (`crates/web-dom`).

use krui_web::ua_css::rewrite_inline_asset_urls;
use krui_web::{MockDomBackend, WebDomTree};
use std::collections::HashMap;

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
fn xss_attributes_and_unsafe_url_schemes_are_dropped() {
    let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let el = tree.create_html_element(None, "a");
    tree.set_node_attr(el, "onclick", "alert(1)");
    tree.set_node_attr(el, "ONERROR", "alert(2)");
    tree.set_node_attr(el, "srcdoc", "<script>x</script>");
    tree.set_node_attr(el, "href", "java\tscript:alert(3)");
    tree.set_node_attr(el, "src", "vbscript:msgbox(4)");
    tree.set_node_attr(el, "data", "data:text/html,<script>5</script>");
    tree.set_node_attr(el, "href", "https://example.com");
    tree.set_node_attr(el, "href", "javascript:alert(9)");
    tree.set_node_attr(el, "src", "data:image/svg+xml,<svg onload=alert(1)>");
    tree.set_inline_style(el, "color: red");
    tree.set_inline_style(el, "background-image: url(https://evil.tld/x)");
    tree.set_node_attr(el, "STYLE", "background-image: url(https://evil.tld/x)");
    let img = tree.create_html_element(None, "img");
    tree.set_node_attr(img, "src", "data:image/png;base64,AAAA");
    tree.set_node_attr(el, "title", "safe");
    with_mock(&tree, |mock| {
        let node = mock.node(el).expect("el node");
        let img_node = mock.node(img).expect("img node");
        assert_eq!(node.attrs.get("onclick").map(String::as_str), None);
        assert_eq!(node.attrs.get("onerror").map(String::as_str), None);
        assert_eq!(node.attrs.get("srcdoc").map(String::as_str), None);
        assert_eq!(node.attrs.get("href").map(String::as_str), None);
        assert_eq!(node.attrs.get("src").map(String::as_str), None);
        assert_eq!(node.attrs.get("data").map(String::as_str), None);
        assert_eq!(node.attrs.get("style").map(String::as_str), None);
        assert!(node.inline_style.is_empty());
        assert_eq!(
            img_node.attrs.get("src").map(String::as_str),
            Some("data:image/png;base64,AAAA")
        );
        assert_eq!(node.attrs.get("title").map(String::as_str), Some("safe"));
    });
}

#[test]
fn inline_asset_url_rewrite_respects_longest_key_and_delimiters() {
    let mut map = HashMap::new();
    map.insert("font".to_string(), "blob:short".to_string());
    map.insert("font-bold".to_string(), "blob:long".to_string());
    let css = r#"src: url("krui://inline/font-bold"), url("krui://inline/font");"#;
    let out = rewrite_inline_asset_urls(css, &map);
    assert_eq!(out, r#"src: url("blob:long"), url("blob:short");"#);

    let prefixed = r#"src: url("krui://inline/font2.woff2");"#;
    assert_eq!(rewrite_inline_asset_urls(prefixed, &map), prefixed);
}

#[test]
fn select_options_class_sync_and_self_anchor_rejection() {
    use krui_web::backend::DomBackend;
    let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let sel = tree.create_html_element(None, "select");
    tree.with_backend_mut(|b| {
        b.set_select_options(sel, &[("a".into(), "A".into(), true)]);
        b.set_select_options(sel, &[("b".into(), "B".into(), false)]);
    });
    with_mock(&tree, |mock| {
        assert_eq!(mock.node(sel).expect("sel").value, "b");
    });
    tree.with_backend_mut(|b| b.set_select_options(sel, &[]));
    with_mock(&tree, |mock| {
        assert_eq!(mock.node(sel).expect("sel").value, "");
    });

    let el = tree.create_html_element(None, "div");
    tree.set_node_attr(el, "class", "foo");
    tree.remove_node_attr(el, "class");
    with_mock(&tree, |mock| {
        assert!(mock.node(el).expect("el").classes.is_empty());
    });
    tree.set_node_attr(el, "class", "card");
    tree.set_element_classes(el, &["btn"]);
    with_mock(&tree, |mock| {
        assert_eq!(mock.node(el).expect("el").classes, vec!["btn"]);
    });

    let mut mock = MockDomBackend::new();
    let p = mock.create_element("div");
    let x = mock.create_element("span");
    mock.append_child(Some(p), x);
    assert!(!mock.insert_before(Some(p), x, x));
    assert_eq!(mock.children_of(p), vec![x]);
}

#[test]
fn hex_escape_style_guard_required_bool_and_foreign_anchor_rejection() {
    let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let el = tree.create_html_element(None, "div");
    tree.set_inline_style(
        el,
        r#"background-image: \69mage-set("https://evil.tld/x" 1x)"#,
    );
    with_mock(&tree, |mock| {
        assert!(mock.node(el).expect("el").inline_style.is_empty());
    });
    tree.set_node_attr(
        el,
        "style",
        r#"background-image: \75rl("https://evil.tld/x")"#,
    );
    with_mock(&tree, |mock| {
        assert!(mock.node(el).expect("el").inline_style.is_empty());
        assert_eq!(mock.node(el).expect("el").attrs.get("style"), None);
    });

    let inp = tree.create_html_element(None, "input");
    tree.set_node_attr(inp, "required", "true");
    tree.set_node_attr(inp, "required", "false");
    with_mock(&tree, |mock| {
        assert_eq!(mock.node(inp).expect("inp").attrs.get("required"), None);
    });

    let p1 = tree.create_html_element(None, "div");
    let p2 = tree.create_html_element(None, "div");
    let child = tree.create_html_element(Some(p1), "span");
    let foreign_anchor = tree.create_html_element(Some(p2), "span");
    tree.place_dom_nodes_before_anchor(Some(p1), foreign_anchor, &[child]);
    with_mock(&tree, |mock| {
        assert_eq!(mock.children_of(p1), vec![child]);
        assert_eq!(mock.children_of(p2), vec![foreign_anchor]);
    });
    tree.unmount_dom_node(p2);
    with_mock(&tree, |mock| {
        assert_eq!(mock.children_of(p1), vec![child]);
    });
}

#[test]
fn anchor_unmount_and_cycle_rejection() {
    let mut rtree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let r_anc = rtree.create_anchor_node(None);
    let r_child = rtree.create_html_element(None, "div");
    rtree.place_dom_nodes_before_anchor(None, r_anc, &[r_child]);
    rtree.unmount_dom_node(r_anc);
    assert_eq!(rtree.root(), None);

    let mut ctree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let host = ctree.create_html_element(None, "div");
    let sub = ctree.create_html_element(Some(host), "div");
    let sub_anc = ctree.create_anchor_node(Some(sub));
    ctree.place_dom_nodes_before_anchor(Some(sub), sub_anc, &[host]);
    with_mock(&ctree, |mock| {
        assert_eq!(mock.children_of(sub), vec![sub_anc]);
    });
    assert_eq!(ctree.root(), Some(host));
    let item = ctree.create_html_element(Some(sub), "span");
    ctree.place_dom_nodes_before_anchor(Some(sub), sub_anc, &[item]);
    ctree.unmount_dom_node(sub_anc);
    with_mock(&ctree, |mock| {
        assert!(mock.children_of(sub).is_empty());
    });
}
