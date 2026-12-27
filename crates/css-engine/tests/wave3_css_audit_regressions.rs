//! Wave 3 CSS engine adversarial audit regressions (scoping, supports, cascade, selectors,
//! invalidation, damage, DOM sync, `@layer`/shorthand atomicity, and non-finite color rejection).

#![cfg(test)]
#![forbid(unsafe_code)]

use krui_css_engine::css_scope::scope_component_css;
use krui_css_engine::{
    CssDomMutation, CssEngine, CssNodeId, DeviceConfig, ElementAttr, PseudoElementKind,
    StyleDamage, StyleSheetOrigin,
};
use krui_style::{Color, TransformListRef};

fn mount(css: &str) -> (CssEngine, CssNodeId, CssNodeId) {
    let mut eng = CssEngine::new(DeviceConfig::default());
    let root = eng.alloc_element("html");
    let body = eng.alloc_element("body");
    eng.set_root_element(root);
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent: root,
        child: body,
    });
    eng.add_stylesheet(StyleSheetOrigin::Author, css);
    (eng, root, body)
}

fn child(eng: &mut CssEngine, parent: CssNodeId, tag: &str, cls: &str) -> CssNodeId {
    let n = eng.alloc_element(tag);
    if !cls.is_empty() {
        eng.apply_mutation(CssDomMutation::SetClasses {
            node: n,
            classes: vec![cls.into()],
        });
    }
    eng.apply_mutation(CssDomMutation::AppendChild { parent, child: n });
    n
}

#[test]
fn css_scope_preserves_trailing_var_with_keyframes() {
    let out = scope_component_css(
        "@keyframes p { to { opacity: 1; } } .x { color: var(--fg) }",
        "my-card",
    )
    .expect("scope css");
    assert!(out.contains("var(--fg)"), "expected var(--fg) in: {out}");
    assert!(!out.contains("color: var( }"), "truncated var() in: {out}");
}

#[test]
fn supports_registry_and_token_scanning_accept_valid_declarations() {
    let css = r#"
        :root { --p: 800px; --cc: rgb(10, 20, 30); --sc: rgb(40, 50, 60) rgb(70, 80, 90); --c: rgb(255, 0, 0); }
        @supports (perspective: 800px) and (caret-color: rgb(10, 20, 30)) and (selector(:has(span))) and (-webkit-backdrop-filter: blur(8px)) {
            .glass {
                -webkit-backdrop-filter: blur(8px);
                color: var(--c /* from theme */, rgb(0, 0, 255));
                perspective: var(--p);
                caret-color: var(--cc);
                scrollbar-color: var(--sc);
            }
            .glass::before { content: "var(foo)"; }
        }
        @supports (bogus-prop: 1px) {
            .glass { opacity: 0.1; }
        }
    "#;
    let (mut eng, _, body) = mount(css);
    let el = child(&mut eng, body, "div", "glass");
    drop(eng.restyle());
    let paint = eng.paint_style(el).expect("paint");
    assert_eq!(paint.backdrop_blur_px, 8.0);
    assert_eq!(paint.opacity, 1.0);
    assert_eq!(paint.text_color, Color::rgb(255, 0, 0));
    assert_eq!(paint.standalone_transform.perspective_px, Some(800.0));
    assert_eq!(paint.caret_color, Some(Color::rgb(10, 20, 30)));
    assert_eq!(
        paint.scrollbar_color,
        Some((Color::rgb(40, 50, 60), Color::rgb(70, 80, 90)))
    );
    assert_eq!(
        eng.pseudo_content(el, PseudoElementKind::Before).as_deref(),
        Some("var(foo)")
    );
}

#[test]
fn cascade_revert_var_keywords_and_pass1_order() {
    let css = r#"
        .rev { color: rgb(255, 0, 0); }
        .parent { color: rgb(0, 128, 0); --k: var(--missing, initial); --reset: var(--missing, initial); --bad-init: initial; }
        .var-init { color: var(--k); }
        .var-iacvt { color: var(--bad-init); }
        .var-all { opacity: 0.1; all: var(--reset); }
        .ld { color: light-dark(rgb(1, 2, 3), rgb(4, 5, 6)); color-scheme: dark; }
        .cc { color: rgb(255, 0, 0); color: currentColor; }
    "#;
    let (mut eng, _, body) = mount(css);
    let rev = child(&mut eng, body, "div", "rev");
    eng.set_inline_style_if_changed(rev, "color: revert".into());
    let parent = child(&mut eng, body, "div", "parent");
    let var_init = child(&mut eng, parent, "div", "var-init");
    let var_iacvt = child(&mut eng, parent, "div", "var-iacvt");
    let var_all = child(&mut eng, parent, "div", "var-all");
    let ld = child(&mut eng, body, "div", "ld");
    let cc = child(&mut eng, parent, "div", "cc");
    drop(eng.restyle());

    assert_ne!(
        eng.paint_style(rev).expect("rev").text_color,
        Color::rgb(255, 0, 0)
    );
    assert_eq!(
        eng.paint_style(var_init).expect("var-init").text_color,
        Color::BLACK
    );
    assert_eq!(
        eng.paint_style(var_iacvt).expect("var-iacvt").text_color,
        Color::rgb(0, 128, 0)
    );
    assert_eq!(eng.paint_style(var_all).expect("var-all").opacity, 1.0);
    assert_eq!(
        eng.paint_style(ld).expect("ld").text_color,
        Color::rgb(4, 5, 6)
    );
    assert_eq!(
        eng.paint_style(cc).expect("cc").text_color,
        Color::rgb(0, 128, 0)
    );
}

#[test]
fn cascade_independent_transform_reset_and_inherit_copy() {
    let css = r#"
        .parent { opacity: 0.4; gap: 12px; padding-left: 14px; z-index: 7; transform: translateX(10px); }
        .indep { translate: 10px 20px; rotate: 30deg; scale: 2; translate: initial; }
        .inh { opacity: inherit; gap: inherit; padding-left: inherit; z-index: inherit; transform: inherit; }
    "#;
    let (mut eng, _, body) = mount(css);
    let parent = child(&mut eng, body, "div", "parent");
    let indep = child(&mut eng, body, "div", "indep");
    let inh = child(&mut eng, parent, "div", "inh");
    drop(eng.restyle());

    let indep_tf = eng.paint_style(indep).expect("indep").standalone_transform;
    assert_eq!(indep_tf.rotate_deg, 30.0);
    assert_eq!(indep_tf.scale_x, 2.0);
    assert!(matches!(
        indep_tf.translate_x,
        krui_style::standalone_transform::TranslateAxis::Px(x) if x == 0.0
    ));
    let inh_p = eng.paint_style(inh).expect("inh paint");
    let inh_l = eng.layout_style(inh).expect("inh layout");
    assert_eq!(inh_p.opacity, 0.4);
    assert_eq!(inh_l.gap, 12.0);
    assert_eq!(inh_l.padding.left, 14.0);
    assert_eq!(inh_l.z_index, 7);
    assert!(inh_l.has_z_index);
    assert_ne!(inh_p.transform_list, TransformListRef::Empty);
}

#[test]
fn host_fn_visited_list_and_selector_invalidation() {
    let css = r#"
        :host(.active) { opacity: 0.5; }
        a:visited span, .ok { color: rgb(1, 200, 3); }
        :dir(rtl) { color: rgb(9, 8, 7); }
        [id^="btn-"] .id-child { opacity: 0.3; }
        .item:nth-last-child(odd of .active) { opacity: 0.2; }
    "#;
    let (mut eng, root, body) = mount(css);
    let inner_active = child(&mut eng, body, "div", "active");
    let ok = child(&mut eng, body, "div", "ok");
    let dir_host = child(&mut eng, body, "div", "");
    let rtl_leaf = child(&mut eng, dir_host, "span", "");
    let id_host = child(&mut eng, body, "div", "");
    let id_child = child(&mut eng, id_host, "span", "id-child");
    let list_p = child(&mut eng, body, "div", "");
    let i1 = child(&mut eng, list_p, "div", "item active");
    let i2 = child(&mut eng, list_p, "div", "item");
    drop(eng.restyle());

    assert_eq!(eng.paint_style(inner_active).expect("inner").opacity, 1.0);
    eng.apply_mutation(CssDomMutation::SetClasses {
        node: root,
        classes: vec!["active".into()],
    });
    drop(eng.restyle());
    assert_eq!(eng.paint_style(root).expect("root").opacity, 0.5);
    assert_eq!(
        eng.paint_style(ok).expect("ok").text_color,
        Color::rgb(1, 200, 3)
    );

    eng.apply_mutation(CssDomMutation::SetSingleAttribute {
        node: dir_host,
        name: "dir".into(),
        value: Some("rtl".into()),
    });
    drop(eng.restyle());
    assert_eq!(
        eng.paint_style(rtl_leaf).expect("rtl").text_color,
        Color::rgb(9, 8, 7)
    );

    eng.apply_mutation(CssDomMutation::SetId {
        node: id_host,
        id: Some("btn-save".into()),
    });
    drop(eng.restyle());
    assert_eq!(eng.paint_style(id_child).expect("id child").opacity, 0.3);

    eng.apply_mutation(CssDomMutation::SetClasses {
        node: i2,
        classes: vec!["item".into(), "active".into()],
    });
    drop(eng.restyle());
    assert_eq!(eng.paint_style(i1).expect("i1").opacity, 1.0);
    assert_eq!(eng.paint_style(i2).expect("i2").opacity, 0.2);
}

#[test]
fn border_damage_id_clear_inline_attr_and_replace_children_sync() {
    let css = r#"
        .box { box-sizing: border-box; width: 100px; height: 40px; border-style: solid; border-width: 1px; }
        .box.thick { border-width: 10px; }
        #hero { opacity: 0.6; }
        .attr-parent { color: rgb(200, 10, 10); }
    "#;
    let (mut eng, _, body) = mount(css);
    let b = child(&mut eng, body, "div", "box");
    let hero = child(&mut eng, body, "div", "");
    let rp = child(&mut eng, body, "div", "attr-parent");
    let old_ch = child(&mut eng, rp, "div", "");
    drop(eng.restyle());

    eng.apply_mutation(CssDomMutation::SetClasses {
        node: b,
        classes: vec!["box".into(), "thick".into()],
    });
    let rep = eng.restyle();
    assert_eq!(rep.nodes.get(&b), Some(&StyleDamage::Relayout));

    eng.apply_mutation(CssDomMutation::SetId {
        node: hero,
        id: Some("hero".into()),
    });
    drop(eng.restyle());
    assert_eq!(eng.paint_style(hero).expect("hero on").opacity, 0.6);
    eng.apply_mutation(CssDomMutation::SetAttributes {
        node: hero,
        attrs: vec![ElementAttr {
            name: "id".into(),
            value: String::new(),
        }],
    });
    drop(eng.restyle());
    assert_eq!(eng.paint_style(hero).expect("hero cleared").opacity, 1.0);
    eng.apply_mutation(CssDomMutation::SetAttributes {
        node: hero,
        attrs: vec![
            ElementAttr {
                name: "id".into(),
                value: String::new(),
            },
            ElementAttr {
                name: "style".into(),
                value: "opacity: 0.4".into(),
            },
        ],
    });
    drop(eng.restyle());
    assert_eq!(eng.paint_style(hero).expect("hero inline").opacity, 0.4);

    assert_eq!(
        eng.paint_style(old_ch).expect("old child").text_color,
        Color::rgb(200, 10, 10)
    );
    eng.apply_mutation(CssDomMutation::ReplaceChildren {
        parent: rp,
        children: Vec::new(),
    });
    drop(eng.restyle());
    assert_eq!(
        eng.paint_style(old_ch).expect("detached old").text_color,
        Color::BLACK
    );
}

#[test]
fn layer_shorthands_and_non_finite_colors_are_atomic() {
    let css = r#"
        @layer;
        @layer a, b { .bad-layer { opacity: 0.1; } }
        .atom {
            font: italic 700 18px/1.5 sans-serif;
            font: bogus 12px sans-serif;
            font: 12px/bogus sans-serif;
            background: rgb(11, 22, 33);
            background: rgb(44, 55, 66) ???;
            transition: opacity 250ms ease;
            transition: ???;
            animation: fade 300ms linear;
            animation: ???;
            color: rgb(5, 6, 7);
            color: rgb(NaN, 0, 0);
            color: hsl(Infinity 50% 50%);
        }
        .bad-layer { opacity: 0.9; }
        @layer foo
    "#;
    let (mut eng, _, body) = mount(css);
    let atom = child(&mut eng, body, "div", "atom");
    let bl = child(&mut eng, body, "div", "bad-layer");
    drop(eng.restyle());

    let (ts, _) = eng.text_style(atom).expect("text");
    assert!(ts.italic);
    assert_eq!(ts.font_weight, 700);
    assert_eq!(ts.font_size, 18.0);
    let p = eng.paint_style(atom).expect("paint");
    assert_eq!(p.background_color, Color::rgb(11, 22, 33));
    assert_eq!(p.text_color, Color::rgb(5, 6, 7));
    assert_ne!(p.transition, krui_style::TransitionSpec::NONE);
    assert_ne!(p.animations, krui_style::AnimationListRef::Empty);
    assert_eq!(eng.paint_style(bl).expect("bl").opacity, 0.9);
}
