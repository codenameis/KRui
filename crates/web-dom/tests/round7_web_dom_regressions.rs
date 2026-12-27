#![cfg(test)]
//! Round 7 regression tests for `krui-web` (`crates/web-dom`).

use krui_signals::{ReactiveSession, Signal};
use krui_style::FastPathTransform;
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
    // Safe image data URI and benign attrs remain allowed.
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
fn bind_select_options_cleans_up_tracked_static_option_nodes() {
    let session = ReactiveSession::new();
    session.enter(|| {
        let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
        let sel = tree.create_html_element(None, "select");
        tree.add_select_option(sel, "a", "A", true);
        tree.add_select_option(sel, "b", "B", false);
        let initial_children = with_mock(&tree, |mock| {
            mock.node(sel).expect("select").children.clone()
        });
        assert_eq!(initial_children.len(), 2);
        let opts = Signal::new(vec![("c".to_string(), "C".to_string(), true)]);
        tree.bind_select_options(sel, move || opts.get());
        with_mock(&tree, |mock| {
            for old_id in &initial_children {
                assert!(mock.node(*old_id).is_none(), "orphaned <option> leaked");
            }
        });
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
fn non_finite_transform_and_scale_bindings_do_not_emit_nan_css() {
    let session = ReactiveSession::new();
    session.enter(|| {
        let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
        let el = tree.create_html_element(None, "div");
        let tx = Signal::new(f32::NAN);
        let sx = Signal::new(f32::INFINITY);
        let tf = Signal::new(FastPathTransform {
            translate_x: f32::NAN,
            translate_y: f32::NEG_INFINITY,
            rotate_deg: f32::NAN,
            scale_x: f32::INFINITY,
            scale_y: f32::NAN,
        });
        tree.bind_paint_translate_x(el, tx);
        tree.bind_paint_scale_x(el, sx);
        tree.bind_paint_fast_transform(el, tf);
        let eval_sig = Signal::new(f32::INFINITY);
        tree.bind_paint_eval(
            el,
            move || eval_sig.get(),
            |ps, v| {
                ps.opacity = v;
                ps.transform.translate_x = v;
            },
        );
        tree.bind_layout_eval(
            el,
            move || f32::INFINITY,
            |ls, v| {
                ls.width = krui_style::Dimension::Px(v);
                ls.gap = v;
            },
        );
        tree.set_range_bounds(el, f32::NAN, f32::INFINITY, 1.0);
        with_mock(&tree, |mock| {
            let node = mock.node(el).expect("el node");
            for prop in ["translate", "scale", "transform", "opacity", "gap"] {
                assert_eq!(
                    node.style_props.get(prop).map(String::as_str),
                    None,
                    "initial non-finite binding must not emit {prop}"
                );
            }
            assert_eq!(node.attrs.get("min").map(String::as_str), None);
            assert_eq!(node.attrs.get("max").map(String::as_str), None);
            assert_eq!(node.attrs.get("step").map(String::as_str), Some("1"));
        });
        tx.set(12.0);
        sx.set(2.0);
        eval_sig.set(0.5);
        tx.set(f32::NAN);
        sx.set(f32::INFINITY);
        eval_sig.set(f32::NAN);
        with_mock(&tree, |mock| {
            let node = mock.node(el).expect("el node");
            assert_eq!(
                node.style_props.get("translate").map(String::as_str),
                Some("12.00px 0.00px")
            );
            assert_eq!(
                node.style_props.get("scale").map(String::as_str),
                Some("2.0000 1.0000")
            );
            assert_eq!(
                node.style_props.get("opacity").map(String::as_str),
                Some("0.5000")
            );
        });
    });
}

#[test]
fn round13_web_dom_wave_d_regressions() {
    use krui_web::backend::DomBackend;
    let sess = ReactiveSession::new();
    sess.enter(|| {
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
        tree.set_node_attr(el, "class", "foo");
        tree.bind_dynamic_class(el, || "bar".into());
        with_mock(&tree, |mock| {
            let node = mock.node(el).expect("el");
            assert_eq!(node.classes, vec!["foo", "bar"]);
            assert_eq!(node.attrs.get("class"), None);
        });
        tree.set_node_attr(el, "class", "card");
        tree.set_element_classes(el, &["btn"]);
        with_mock(&tree, |mock| {
            assert_eq!(mock.node(el).expect("el").classes, vec!["btn", "bar"]);
        });
        tree.remove_node_attr(el, "class");
        with_mock(&tree, |mock| {
            assert_eq!(mock.node(el).expect("el").classes, vec!["bar"]);
        });

        let mut mock = MockDomBackend::new();
        let p = mock.create_element("div");
        let x = mock.create_element("span");
        mock.append_child(Some(p), x);
        assert!(!mock.insert_before(Some(p), x, x));
        assert_eq!(mock.children_of(p), vec![x]);
    });
}

#[test]
fn round10_hex_escape_style_guard_non_finite_preservation_and_stale_nodes() {
    let session = ReactiveSession::new();
    session.enter(|| {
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

        let tx = Signal::new(12.0_f32);
        let op = Signal::new(0.4_f32);
        let gap = Signal::new(8.0_f32);
        let width_px = Signal::new(120.0_f32);
        tree.bind_paint_translate_x(el, tx);
        tree.bind_paint_eval(el, move || op.get(), |ps, v| ps.opacity = v);
        tree.bind_layout_eval(el, move || gap.get(), |ls, v| ls.gap = v);
        tree.bind_layout_eval(
            el,
            move || width_px.get(),
            |ls, v| {
                ls.width = if v >= 0.0 {
                    krui_style::Dimension::Px(v)
                } else {
                    krui_style::Dimension::Auto
                };
            },
        );
        tx.set(f32::NAN);
        op.set(f32::NAN);
        gap.set(f32::NAN);
        width_px.set(-1.0);
        with_mock(&tree, |mock| {
            let props = &mock.node(el).expect("el").style_props;
            assert_eq!(
                props.get("translate").map(String::as_str),
                Some("12.00px 0.00px")
            );
            assert_eq!(props.get("opacity").map(String::as_str), Some("0.4000"));
            assert_eq!(props.get("gap").map(String::as_str), Some("8.00px"));
            assert_eq!(props.get("width").map(String::as_str), Some(""));
        });

        let dead = tree.create_html_element(None, "select");
        tree.unmount_dom_node(dead);
        tree.set_node_attr(dead, "id", "ghost-slot");
        tree.add_select_option(dead, "a", "A", false);
        with_mock(&tree, |mock| {
            assert!(mock.node(dead).is_none());
        });
    });
}

#[test]
fn round11_web_dom_wave_d_regressions() {
    let session = ReactiveSession::new();
    session.enter(|| {
        let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
        let el = tree.create_html_element(None, "div");
        tree.set_element_classes(el, &["btn", "active"]);
        let dyn_cls = Signal::new("active extra".to_string());
        tree.bind_dynamic_class(el, move || dyn_cls.get());
        dyn_cls.set(String::new());
        with_mock(&tree, |mock| {
            let classes = &mock.node(el).expect("el").classes;
            assert!(classes.iter().any(|c| c == "btn"));
            assert!(classes.iter().any(|c| c == "active"));
            assert!(!classes.iter().any(|c| c == "extra"));
        });

        let inp = tree.create_html_element(None, "input");
        tree.set_node_attr(inp, "required", "true");
        tree.set_node_attr(inp, "required", "false");
        with_mock(&tree, |mock| {
            assert_eq!(mock.node(inp).expect("inp").attrs.get("required"), None);
        });

        let tf = Signal::new(krui_style::FastPathTransform {
            translate_x: 42.0,
            translate_y: 10.0,
            rotate_deg: 15.0,
            scale_x: 2.0,
            scale_y: 3.0,
        });
        tree.bind_paint_fast_transform(el, tf);
        tf.set(krui_style::FastPathTransform {
            translate_x: f32::NAN,
            translate_y: f32::INFINITY,
            rotate_deg: f32::NAN,
            scale_x: f32::NAN,
            scale_y: f32::NEG_INFINITY,
        });
        let pct_px = Signal::new(50.0_f32);
        tree.bind_layout_eval(
            el,
            move || pct_px.get(),
            |ls, v| ls.width = krui_style::Dimension::Percent(v),
        );
        with_mock(&tree, |mock| {
            let props = &mock.node(el).expect("el").style_props;
            assert_eq!(
                props.get("transform").map(String::as_str),
                Some("translate(42.000px, 10.000px) rotate(15.000deg) scale(2.0000, 3.0000)")
            );
            assert_eq!(props.get("width").map(String::as_str), Some("50.00%"));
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
    });
}

#[test]
fn round12_anchor_unmount_and_cycle_rejection() {
    let sess = ReactiveSession::new();
    sess.enter(|| {
        // Root-level anchor unmount leaves zero zombie IDs in `tree.root()`.
        let mut rtree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
        let r_anc = rtree.create_anchor_node(None);
        let r_child = rtree.create_html_element(None, "div");
        rtree.place_dom_nodes_before_anchor(None, r_anc, &[r_child]);
        rtree.unmount_dom_node(r_anc);
        assert_eq!(rtree.root(), None);

        // Child-level anchor unmount and ancestor-cycle rejection leave zero zombies.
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
    });
}

#[test]
fn round15_remove_class_attr_preserves_dynamic_classes_on_browser_parity_mock() {
    let sess = ReactiveSession::new();
    sess.enter(|| {
        let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
        let el = tree.create_html_element(None, "div");
        tree.set_node_attr(el, "class", "static-a");
        tree.bind_dynamic_class(el, || "dyn-b".into());
        tree.remove_node_attr(el, "class");
        with_mock(&tree, |mock| {
            assert_eq!(mock.node(el).expect("el").classes, vec!["dyn-b"]);
        });

        let plain = tree.create_html_element(None, "div");
        tree.set_node_attr(plain, "class", "only-static");
        tree.remove_node_attr(plain, "class");
        with_mock(&tree, |mock| {
            assert!(mock.node(plain).expect("plain").classes.is_empty());
        });

        use krui_web::DomBackend;
        let mut mock = MockDomBackend::new();
        let id = mock.create_element("div");
        mock.set_classes(id, &["a"]);
        mock.remove_attr(id, "class");
        assert!(mock.node(id).expect("n").classes.is_empty());
    });
}
