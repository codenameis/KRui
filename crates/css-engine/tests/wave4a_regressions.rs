//! Wave 4A-1 regressions for multi-ID selectors, `::before` relayout damage, and `caret-color: currentColor`.

#![cfg(test)]
#![forbid(unsafe_code)]

use krui_css_engine::{CssDomMutation, CssEngine, DeviceConfig, StyleDamage, StyleSheetOrigin};

#[test]
fn conflicting_multi_id_never_matches_and_repeated_id_outranks_single_id() {
    let mut eng = CssEngine::new(DeviceConfig::default());
    eng.add_stylesheet(
        StyleSheetOrigin::Author,
        r#"
        #alpha#beta { background-color: #ef4444; }
        #app#app { color: #22c55e; }
        #app { color: #dc2626; }
        "#,
    );
    let root = eng.alloc_element("div");
    eng.set_root_element(root);
    let beta = eng.alloc_element("div");
    eng.apply_mutation(CssDomMutation::SetId {
        node: beta,
        id: Some("beta".into()),
    });
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent: root,
        child: beta,
    });
    let app = eng.alloc_element("div");
    eng.apply_mutation(CssDomMutation::SetId {
        node: app,
        id: Some("app".into()),
    });
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent: root,
        child: app,
    });
    drop(eng.restyle());

    let beta_style = eng.paint_style(beta).expect("beta paint");
    assert_eq!(
        beta_style.background_color.a, 0,
        "#alpha#beta must never match <div id='beta'>"
    );
    let app_style = eng.paint_style(app).expect("app paint");
    assert_eq!(
        (
            app_style.text_color.r,
            app_style.text_color.g,
            app_style.text_color.b
        ),
        (0x22, 0xc5, 0x5e),
        "#app#app specificity (2,0,0) must beat #app (1,0,0)"
    );
}

#[test]
fn before_pseudo_creation_and_size_change_report_relayout_damage() {
    let mut eng = CssEngine::new(DeviceConfig::default());
    eng.add_stylesheet(
        StyleSheetOrigin::Author,
        r#"
        .box { width: 100px; height: 40px; }
        .box.with-before::before { content: "x"; width: 12px; height: 12px; }
        .box.with-before.wide::before { content: "x"; width: 28px; height: 12px; }
        "#,
    );
    let root = eng.alloc_element("div");
    eng.set_root_element(root);
    let node = eng.alloc_element("div");
    eng.apply_mutation(CssDomMutation::SetClasses {
        node,
        classes: vec!["box".into()],
    });
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent: root,
        child: node,
    });
    drop(eng.restyle());

    eng.apply_mutation(CssDomMutation::SetClasses {
        node,
        classes: vec!["box".into(), "with-before".into()],
    });
    let dmg_create = eng.restyle();
    assert_eq!(
        dmg_create.nodes.get(&node).copied(),
        Some(StyleDamage::Relayout),
        "creating ::before must trigger Relayout damage"
    );

    eng.apply_mutation(CssDomMutation::SetClasses {
        node,
        classes: vec!["box".into(), "with-before".into(), "wide".into()],
    });
    let dmg_resize = eng.restyle();
    assert_eq!(
        dmg_resize.nodes.get(&node).copied(),
        Some(StyleDamage::Relayout),
        "resizing ::before must trigger Relayout damage"
    );
}

#[test]
fn child_caret_color_current_color_clears_inherited_explicit_color() {
    let mut eng = CssEngine::new(DeviceConfig::default());
    eng.add_stylesheet(
        StyleSheetOrigin::Author,
        r#"
        .parent { caret-color: #ff0000; }
        .child { caret-color: currentColor; }
        "#,
    );
    let root = eng.alloc_element("div");
    eng.set_root_element(root);
    let parent = eng.alloc_element("div");
    eng.apply_mutation(CssDomMutation::SetClasses {
        node: parent,
        classes: vec!["parent".into()],
    });
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent: root,
        child: parent,
    });
    let child = eng.alloc_element("input");
    eng.apply_mutation(CssDomMutation::SetClasses {
        node: child,
        classes: vec!["child".into()],
    });
    eng.apply_mutation(CssDomMutation::AppendChild { parent, child });
    drop(eng.restyle());

    let p_paint = eng.paint_style(parent).expect("parent paint");
    assert!(p_paint.caret_color.is_some());
    let c_paint = eng.paint_style(child).expect("child paint");
    assert!(
        c_paint.caret_color.is_none(),
        "caret-color: currentColor must clear inherited caret_color"
    );
    assert!(
        c_paint.flags.caret_uses_current_color(),
        "caret-color: currentColor must set caret_uses_current_color flag"
    );
}

#[test]
fn shorthand_invalid_second_token_leaves_style_untouched() {
    let mut eng = CssEngine::new(DeviceConfig::default());
    eng.add_stylesheet(
        StyleSheetOrigin::Author,
        r#"
        .box {
            display: flex;
            flex-direction: row;
            flex-wrap: nowrap;
            align-items: flex-start;
            justify-content: flex-start;
            container-name: shell;
            container-type: inline-size;
        }
        .box {
            flex-flow: column invalid-wrap;
            place-items: center invalid-justify;
            container: card / invalid-type;
        }
        "#,
    );
    let root = eng.alloc_element("div");
    eng.set_root_element(root);
    let node = eng.alloc_element("div");
    eng.apply_mutation(CssDomMutation::SetClasses {
        node,
        classes: vec!["box".into()],
    });
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent: root,
        child: node,
    });
    drop(eng.restyle());

    let layout = eng.layout_style(node).expect("layout style");
    assert_eq!(layout.flex_direction, krui_style::FlexDirection::Row);
    assert!(!layout.flex_wrap);
    assert_eq!(layout.align_items, krui_style::AlignItems::FlexStart);
    assert_eq!(
        layout.justify_content,
        krui_style::JustifyContent::FlexStart
    );
    assert_eq!(eng.container_type_axes(node), (true, false));

    eng.apply_mutation(CssDomMutation::SetInlineStyle {
        node,
        css: "container: broken / invalid-type;".into(),
    });
    drop(eng.restyle());
    assert_eq!(
        eng.container_type_axes(node),
        (true, false),
        "invalid inline container shorthand must roll back cleanly"
    );
}

#[test]
fn replace_children_move_updates_old_parent_empty_selector() {
    let mut eng = CssEngine::new(DeviceConfig::default());
    eng.add_stylesheet(
        StyleSheetOrigin::Author,
        r#"
        .bucket { background-color: #111111; }
        .bucket:empty { background-color: #00ff00; }
        "#,
    );
    let root = eng.alloc_element("div");
    eng.set_root_element(root);
    let bucket_a = eng.alloc_element("div");
    let bucket_b = eng.alloc_element("div");
    let child = eng.alloc_element("span");
    for b in [bucket_a, bucket_b] {
        eng.apply_mutation(CssDomMutation::SetClasses {
            node: b,
            classes: vec!["bucket".into()],
        });
        eng.apply_mutation(CssDomMutation::AppendChild {
            parent: root,
            child: b,
        });
    }
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent: bucket_a,
        child,
    });
    drop(eng.restyle());
    assert_eq!(
        eng.paint_style(bucket_a).expect("a").background_color.g,
        0x11
    );
    assert_eq!(
        eng.paint_style(bucket_b).expect("b").background_color.g,
        0xff
    );

    eng.apply_mutation(CssDomMutation::ReplaceChildren {
        parent: bucket_b,
        children: vec![child],
    });
    drop(eng.restyle());
    assert_eq!(
        eng.paint_style(bucket_a)
            .expect("a after move")
            .background_color
            .g,
        0xff,
        "moving child out via ReplaceChildren must activate :empty on old parent"
    );
    assert_eq!(
        eng.paint_style(bucket_b)
            .expect("b after move")
            .background_color
            .g,
        0x11
    );
}
