//! Wave 4 CSS engine spec, cascade, UTF-8, Kleene logic, scoping, and validation regressions.

#![cfg(test)]
#![forbid(unsafe_code)]

use krui_css_engine::css_scope::scope_component_css;
use krui_css_engine::{
    CssDomMutation, CssEngine, CssNodeId, DeviceConfig, ElementAttr, PseudoElementKind,
    StyleSheetOrigin,
};
use krui_style::{Color, DisplayMode, TextDirection};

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
fn root_rem_non_inherited_property_and_same_parent_reorder() {
    let css = r#"
        @property --local { syntax: "<color>"; inherits: false; initial-value: rgb(1, 2, 3); }
        html { font-size: 2rem; --local: rgb(200, 10, 10); }
        .item { opacity: 0.9; }
        .item:first-child { opacity: 0.25; }
        .plain { color: rgb(5, 5, 5); }
    "#;
    let (mut eng, root, body) = mount(css);
    let a = child(&mut eng, body, "div", "item");
    let b = child(&mut eng, body, "div", "item");
    let plain = child(&mut eng, body, "div", "plain");
    drop(eng.restyle());
    assert_eq!(eng.text_style(root).expect("root text").0.font_size, 32.0);
    assert_eq!(eng.paint_style(a).expect("a").opacity, 0.25);
    assert_eq!(eng.paint_style(b).expect("b").opacity, 0.9);
    assert_eq!(
        eng.paint_style(plain).expect("plain").text_color,
        Color::rgb(5, 5, 5)
    );

    // Same-parent AppendChild reorder: [a, b, plain] -> [b, plain, a]
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent: body,
        child: a,
    });
    drop(eng.restyle());
    assert_eq!(eng.paint_style(b).expect("b first").opacity, 0.25);
    assert_eq!(eng.paint_style(a).expect("a moved").opacity, 0.9);
}

#[test]
fn revert_layer_inline_custom_prop_shorthand_all_and_anon_layers() {
    let mut eng = CssEngine::new(DeviceConfig::default());
    let root = eng.alloc_element("html");
    let body = eng.alloc_element("body");
    eng.set_root_element(root);
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent: root,
        child: body,
    });
    eng.add_stylesheet(
        StyleSheetOrigin::Author,
        r#"
            @layer { .anon { opacity: 0.2; } }
            @layer base {
                .box { margin: 12px; color: rgb(1, 2, 3); --tok: rgb(10, 20, 30); }
            }
            @layer top {
                .box { margin: 24px; margin-top: revert-layer; --tok: rgb(99, 0, 0); --tok: revert-layer; }
            }
            .rev-inline { color: rgb(255, 0, 0); }
            .dir-keep { direction: rtl; opacity: 0.3; all: initial; }
            .all-iacvt { opacity: 0.2; all: var(--missing-all); }
            .tok-use { color: var(--tok); }
        "#,
    );
    eng.add_stylesheet(
        StyleSheetOrigin::Author,
        "@layer { .anon { opacity: 0.8; } }",
    );
    let anon = child(&mut eng, body, "div", "anon");
    let bx = child(&mut eng, body, "div", "box");
    let tok_use = child(&mut eng, bx, "span", "tok-use");
    let rev = child(&mut eng, body, "div", "rev-inline");
    eng.set_inline_style_if_changed(rev, "color: revert-layer".into());
    let dir_keep = child(&mut eng, body, "div", "dir-keep");
    let iacvt = child(&mut eng, body, "div", "all-iacvt");
    drop(eng.restyle());

    assert_eq!(eng.paint_style(anon).expect("anon").opacity, 0.8);
    assert_eq!(eng.layout_style(bx).expect("box").margin.top, 12.0);
    assert_eq!(eng.layout_style(bx).expect("box").margin.left, 24.0);
    assert_eq!(
        eng.paint_style(tok_use).expect("tok").text_color,
        Color::rgb(10, 20, 30)
    );
    assert_eq!(eng.paint_style(rev).expect("rev").text_color, Color::BLACK);
    assert_eq!(
        eng.text_style(dir_keep).expect("dir").0.direction,
        TextDirection::Rtl
    );
    assert_eq!(eng.paint_style(dir_keep).expect("dir op").opacity, 1.0);
    assert_eq!(eng.paint_style(iacvt).expect("iacvt").opacity, 1.0);
}

#[test]
fn utf8_attr_match_and_content_attr_do_not_panic_or_double_escape() {
    let css = r#"
        [data-label^="ab"], [data-label$="a"], [data-label|="ab"] { opacity: 0.1; }
        .utf8::before { content: 가나 "a\"b" attr(data-x); }
    "#;
    let (mut eng, _, body) = mount(css);
    let el = child(&mut eng, body, "div", "utf8");
    eng.apply_mutation(CssDomMutation::SetSingleAttribute {
        node: el,
        name: "data-label".into(),
        value: Some("한글".into()),
    });
    eng.apply_mutation(CssDomMutation::SetSingleAttribute {
        node: el,
        name: "data-x".into(),
        value: Some("ok".into()),
    });
    drop(eng.restyle());
    assert_eq!(eng.paint_style(el).expect("utf8").opacity, 1.0);
    assert_eq!(
        eng.pseudo_content(el, PseudoElementKind::Before).as_deref(),
        Some("a\"bok")
    );
}

#[test]
fn kleene_media_supports_selector_scope_and_style_attr() {
    let css = r#"
        @media (not (unknown-feat: 1)) { .mq-unk { opacity: 0.2; } }
        @supports (SELECTOR(.a)) { .sup-ok { opacity: 0.7; } }
        [style*="opacity: 0.5"] { color: rgb(7, 8, 9); }
        .disp { display: flex; display: initial; }
        .bblk { border-block-start: 2px solid rgb(1, 2, 3); border-block-end: 4px solid rgb(4, 5, 6); }
    "#;
    let (mut eng, _, body) = mount(css);
    let mq = child(&mut eng, body, "div", "mq-unk");
    let sup = child(&mut eng, body, "div", "sup-ok");
    let sa = child(&mut eng, body, "div", "");
    eng.set_inline_style_if_changed(sa, "opacity: 0.5".into());
    let disp = child(&mut eng, body, "div", "disp");
    let bblk = child(&mut eng, body, "div", "bblk");
    drop(eng.restyle());

    assert_eq!(eng.paint_style(mq).expect("mq").opacity, 1.0);
    assert_eq!(eng.paint_style(sup).expect("sup").opacity, 0.7);
    assert_eq!(
        eng.paint_style(sa).expect("sa").text_color,
        Color::rgb(7, 8, 9)
    );
    eng.apply_mutation(CssDomMutation::SetAttributes {
        node: sa,
        attrs: vec![ElementAttr {
            name: "disabled".into(),
            value: String::new(),
        }],
    });
    drop(eng.restyle());
    assert_eq!(eng.paint_style(sa).expect("sa after attr").opacity, 0.5);
    assert_eq!(
        eng.paint_style(sa).expect("sa after attr").text_color,
        Color::rgb(7, 8, 9)
    );
    assert_eq!(
        eng.layout_style(disp).expect("disp").display,
        DisplayMode::Inline
    );
    assert_eq!(
        eng.layout_style(bblk).expect("bblk").raw_border_edges().top,
        2.0
    );
    assert_eq!(
        eng.layout_style(bblk)
            .expect("bblk")
            .raw_border_edges()
            .bottom,
        4.0
    );

    let scoped = scope_component_css(
        "@scope (.card) to (.slot) { :is(:host, .x) { opacity: 1; } }",
        "my-el",
    )
    .expect("scope");
    assert!(
        scoped.contains(r#"@scope (.card[data-c="my-el"]) to (.slot[data-c="my-el"])"#),
        "{scoped}"
    );
    assert!(
        scoped.contains(r#":is([data-c-root="my-el"], .x[data-c="my-el"])"#),
        "{scoped}"
    );
}

#[test]
fn strict_css_validation_and_atomic_shorthands() {
    let css = r#"
        .strict {
            padding: 8px;
            padding: -10px;
            padding: auto;
            font-size: 16px;
            font-size: -10px;
            font-style: italic;
            font-style: italic junk;
            border-radius: 6px;
            border-radius: 10px / bogus;
            backdrop-filter: blur(5px);
            backdrop-filter: fake(123);
            background: rgb(90, 90, 90);
            background: linear-gradient(rgb(1, 1, 1), rgb(2, 2, 2));
            outline: 2px solid rgb(10, 20, 30);
            outline: 4px;
            color: rgb(33, 44, 55);
            color: light-dark(rgb(1, 2, 3), invalid);
            color: color-mix(in srgb junk, red, blue);
        }
        .oklch-calc {
            color: light-dark(
                oklch(0.47 calc(0.18 * 1.0) calc(145 + 0)),
                oklch(0.76 calc(0.18 * 0.82) calc(145 + 42))
            );
        }
    "#;
    let (mut eng, _, body) = mount(css);
    let st = child(&mut eng, body, "div", "strict");
    let oc = child(&mut eng, body, "div", "oklch-calc");
    drop(eng.restyle());

    let sl = eng.layout_style(st).expect("strict layout");
    let sp = eng.paint_style(st).expect("strict paint");
    let (sts, _) = eng.text_style(st).expect("strict text");
    assert_eq!(sl.padding.top, 8.0);
    assert_eq!(sts.font_size, 16.0);
    assert!(sts.italic);
    assert_eq!(sp.border_radius, 6.0);
    assert_eq!(sp.backdrop_blur_px, 5.0);
    assert_eq!(sp.background_color, Color::TRANSPARENT);
    assert_eq!(sp.outline_width, 0.0);
    assert_eq!(sp.text_color, Color::rgb(33, 44, 55));
    let oc_c = eng.paint_style(oc).expect("oklch calc").text_color;
    assert!(oc_c.g > oc_c.r && oc_c.g > oc_c.b, "got {oc_c:?}");
}

#[test]
fn non_box_shorthand_and_var_revert_layer_work_cleanly() {
    let css = r#"
        @layer base {
            .card {
                border: 2px solid rgb(1, 2, 3);
                border-radius: 6px;
                flex: 1 2 40px;
                outline: 3px solid rgb(4, 5, 6);
                background: rgb(7, 8, 9);
                place-items: center end;
                color: rgb(11, 22, 33);
            }
            .var-rev { opacity: 0.4; color: rgb(12, 34, 56); }
            .lo { border: 2px solid rgb(1, 2, 3); }
        }
        @layer top {
            .card {
                border: 8px dashed rgb(99, 0, 0);
                border-top-width: revert-layer;
                border-radius: 18px;
                border-top-left-radius: revert-layer;
                flex: 4 5 90px;
                flex-grow: revert-layer;
                outline: 9px dotted rgb(88, 0, 0);
                outline-width: revert-layer;
                background: rgb(77, 0, 0);
                background-color: revert-layer;
                place-items: start start;
                align-items: revert-layer;
            }
            .var-rev { opacity: var(--missing-rl, revert-layer); color: var(--missing-r, revert); }
            .lo { border-top-width: 8px; border-top-width: revert-layer; }
        }
        .var-all { opacity: 0.2; all: var(--missing-a, revert-layer); }
    "#;
    let (mut eng, _, body) = mount(css);
    let card = child(&mut eng, body, "div", "card");
    let vrev = child(&mut eng, body, "div", "var-rev");
    let vall = child(&mut eng, body, "div", "var-all");
    let lo = child(&mut eng, body, "div", "lo");
    drop(eng.restyle());

    let cl = eng.layout_style(card).expect("card layout");
    let cp = eng.paint_style(card).expect("card paint");
    let bw = cl.effective_border_edges();
    assert_eq!(bw.top, 2.0);
    assert_eq!(bw.left, 8.0);
    assert_eq!(cp.corner_radii.top_left, 6.0);
    assert_eq!(cp.corner_radii.top_right, 18.0);
    assert_eq!(cl.flex_grow, 1.0);
    assert_eq!(cl.flex_shrink, 5.0);
    assert_eq!(cp.outline_width, 3.0);
    assert_eq!(cp.background_color, Color::rgb(7, 8, 9));
    assert_eq!(cl.align_items, krui_style::AlignItems::Center);
    assert_eq!(cl.justify_items, Some(krui_style::AlignItems::FlexStart));

    let vp = eng.paint_style(vrev).expect("vrev paint");
    assert_eq!(vp.opacity, 0.4);
    assert_eq!(vp.text_color, Color::BLACK);
    assert_eq!(eng.paint_style(vall).expect("vall paint").opacity, 1.0);
    assert_eq!(
        eng.layout_style(lo)
            .expect("lo layout")
            .effective_border_edges()
            .top,
        2.0
    );
}

#[test]
fn sub_shorthand_inline_important_flex_bg_and_font_revert_layer() {
    let css = r#"
        @layer base {
            .bt-rl { border-top-width: 5px; border-top-style: solid; }
            .fx-swap { flex: 200px 1; }
            .fx-ch { flex: 10ch; }
            .bg-sl { background: linear-gradient(rgb(1, 1, 1), rgb(2, 2, 2)) center rgb(18, 52, 86); }
            .ft-sp { font: italic bold 16px / 24px Inter; }
        }
        @layer top {
            .bt-rl { border: 9px dashed rgb(99, 0, 0); border-top: revert-layer; }
            .fx-swap { flex: 5 6 10px; flex-grow: revert-layer; flex-basis: revert-layer; }
            .fx-ch { flex: 3 4 12px; flex-basis: revert-layer; }
            .bg-sl { background: rgb(99, 0, 0); background-color: revert-layer; }
            .ft-sp { font: normal 400 10px/12px serif; font-size: revert-layer; line-height: revert-layer; }
        }
        .imp-rl { color: rgb(12, 34, 56) !important; }
    "#;
    let (mut eng, _, body) = mount(css);
    let bt_rl = child(&mut eng, body, "div", "bt-rl");
    let imp_rl = child(&mut eng, body, "div", "imp-rl");
    eng.set_inline_style_if_changed(imp_rl, "color: revert-layer !important".into());
    let fx_swap = child(&mut eng, body, "div", "fx-swap");
    let fx_ch = child(&mut eng, body, "div", "fx-ch");
    let bg_sl = child(&mut eng, body, "div", "bg-sl");
    let ft_sp = child(&mut eng, body, "div", "ft-sp");
    drop(eng.restyle());

    let bt_bw = eng
        .layout_style(bt_rl)
        .expect("bt_rl layout")
        .effective_border_edges();
    assert_eq!((bt_bw.top, bt_bw.left), (5.0, 9.0));
    assert_eq!(
        eng.paint_style(imp_rl).expect("imp_rl paint").text_color,
        Color::BLACK
    );
    let fxs = eng.layout_style(fx_swap).expect("fx_swap layout");
    assert_eq!((fxs.flex_grow, fxs.flex_shrink), (1.0, 6.0));
    assert_eq!(fxs.flex_basis, krui_style::Dimension::Px(200.0));
    assert_eq!(
        eng.layout_style(fx_ch).expect("fx_ch layout").flex_basis,
        krui_style::Dimension::Px(80.0)
    );
    assert_eq!(
        eng.paint_style(bg_sl)
            .expect("bg_sl paint")
            .background_color,
        Color::rgb(18, 52, 86)
    );
    let (fts, _) = eng.text_style(ft_sp).expect("ft_sp text");
    assert_eq!(fts.font_size, 16.0);
    assert_eq!(fts.line_height, krui_style::LineHeight::Px(24.0));
}

#[test]
fn utf8_grid_fn_and_non_finite_viewport_or_container_are_safe() {
    let css = ".g { display: grid; grid-template-columns: a가나(1, 2); }";
    let (mut eng, _, body) = mount(css);
    let g = child(&mut eng, body, "div", "g");
    drop(eng.restyle());
    assert!(eng.layout_style(g).is_some());

    assert!(!eng.set_viewport(f32::NAN, 600.0, 1.0));
    assert!(!eng.set_viewport(800.0, f32::INFINITY, 1.0));
    assert!(!eng.set_viewport(-10.0, 600.0, 1.0));
    assert!(!eng.set_viewport(800.0, 600.0, 0.0));
    assert!(!eng.set_container_size(g, Some(f32::NAN), Some(100.0)));
    assert!(!eng.set_container_size(g, Some(100.0), Some(f32::INFINITY)));
    assert!(!eng.set_container_size(g, Some(-1.0), Some(100.0)));
}

#[cfg(feature = "taffy")]
struct OofHostNode {
    stylo: CssNodeId,
    children: Vec<taffy::NodeId>,
    cache: taffy::Cache,
    unrounded: taffy::Layout,
    final_layout: taffy::Layout,
}

#[cfg(feature = "taffy")]
struct OofHost {
    nodes: Vec<OofHostNode>,
}

#[cfg(feature = "taffy")]
impl OofHost {
    fn alloc(&mut self, stylo: CssNodeId) -> taffy::NodeId {
        let id = taffy::NodeId::from(self.nodes.len() as u64);
        self.nodes.push(OofHostNode {
            stylo,
            children: Vec::new(),
            cache: taffy::Cache::new(),
            unrounded: taffy::Layout::new(),
            final_layout: taffy::Layout::new(),
        });
        id
    }
    fn link(&mut self, parent: taffy::NodeId, child: taffy::NodeId) {
        self.nodes[usize::from(parent)].children.push(child);
    }
}

#[cfg(feature = "taffy")]
impl krui_css_engine::TaffyLayoutHost for OofHost {
    fn css_node_for_layout(&self, node: taffy::NodeId) -> Option<CssNodeId> {
        self.nodes.get(usize::from(node)).map(|n| n.stylo)
    }
    fn layout_children(&self, node: taffy::NodeId) -> &[taffy::NodeId] {
        &self.nodes[usize::from(node)].children
    }
    fn layout_cache_mut(&mut self, node: taffy::NodeId) -> &mut taffy::Cache {
        &mut self.nodes[usize::from(node)].cache
    }
    fn unrounded_layout(&self, node: taffy::NodeId) -> &taffy::Layout {
        &self.nodes[usize::from(node)].unrounded
    }
    fn set_unrounded_layout(&mut self, node: taffy::NodeId, layout: &taffy::Layout) {
        self.nodes[usize::from(node)].unrounded = *layout;
    }
    fn set_final_layout(&mut self, node: taffy::NodeId, layout: &taffy::Layout) {
        self.nodes[usize::from(node)].final_layout = *layout;
    }
    fn measure_leaf(
        &mut self,
        _: taffy::NodeId,
        known: taffy::Size<Option<f32>>,
        _: taffy::Size<taffy::AvailableSpace>,
        _: taffy::RunMode,
    ) -> taffy::Size<f32> {
        taffy::Size {
            width: known.width.unwrap_or(0.0),
            height: known.height.unwrap_or(0.0),
        }
    }
}

#[test]
fn hoisted_oof_calc_and_logical_border_inherit_work() {
    let css = r#"
        .outer { position: relative; width: 400px; height: 200px; }
        .cb { position: static; width: 200px; height: 150px; }
        .cb.rel { position: relative; }
        .mid { width: 200px; height: 150px; }
        .oof { position: absolute; width: calc(50% - 10px); height: 20px; }
        .par {
            border-top-style: solid;
            padding-inline: 12px 18px;
            border-inline-start: 4px solid rgb(10, 20, 30);
            border-start-start-radius: 9px;
        }
        .kid {
            border-top-style: inherit;
            padding-inline: inherit;
            border-inline-start: inherit;
            border-start-start-radius: inherit;
        }
    "#;
    let (mut eng, _, body) = mount(css);
    let outer = child(&mut eng, body, "div", "outer");
    let cb = child(&mut eng, outer, "div", "cb");
    let mid = child(&mut eng, cb, "div", "mid");
    let oof = child(&mut eng, mid, "div", "oof");
    #[cfg(not(feature = "taffy"))]
    let _ = oof;
    let par = child(&mut eng, body, "div", "par");
    let kid = child(&mut eng, par, "div", "kid");
    drop(eng.restyle());

    #[cfg(feature = "taffy")]
    {
        let mut host = OofHost { nodes: Vec::new() };
        let o_l = host.alloc(outer);
        let c_l = host.alloc(cb);
        let m_l = host.alloc(mid);
        let f_l = host.alloc(oof);
        host.link(o_l, c_l);
        host.link(c_l, m_l);
        host.link(m_l, f_l);
        let avail = taffy::Size {
            width: taffy::AvailableSpace::Definite(640.0),
            height: taffy::AvailableSpace::Definite(480.0),
        };
        krui_css_engine::run_taffy_layout(&eng, &mut host, o_l, avail, true);
        assert_eq!(host.nodes[usize::from(f_l)].final_layout.size.width, 190.0);

        eng.apply_mutation(CssDomMutation::SetClasses {
            node: cb,
            classes: vec!["cb".into(), "rel".into()],
        });
        drop(eng.restyle());
        host.nodes[usize::from(o_l)].cache.clear();
        host.nodes[usize::from(c_l)].cache.clear();
        krui_css_engine::run_taffy_layout(&eng, &mut host, o_l, avail, true);
        assert_eq!(host.nodes[usize::from(f_l)].final_layout.size.width, 90.0);
    }

    let kl = eng.layout_style(kid).expect("kid layout");
    let kp = eng.paint_style(kid).expect("kid paint");
    assert_eq!(kp.border_style_mask & 0x01, 0x01);
    assert_eq!((kl.padding.left, kl.padding.right), (12.0, 18.0));
    assert_eq!(kl.effective_border_edges().left, 4.0);
    assert_eq!(kp.corner_radii.top_left, 9.0);
}
