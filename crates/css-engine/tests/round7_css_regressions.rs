//! Round 7 regression tests for `krui-css-engine`.

#![cfg(test)]
#![forbid(unsafe_code)]

use krui_css_engine::{
    CssDomMutation, CssEngine, CssNodeId, DeviceConfig, ElementAttr, StyleSheetOrigin,
};
use krui_style::{Color, TextDirection};

fn mount_with_sheet(css: &str, origin: StyleSheetOrigin) -> (CssEngine, CssNodeId, CssNodeId) {
    let mut eng = CssEngine::new(DeviceConfig::default());
    let root = eng.alloc_element("html");
    let body = eng.alloc_element("body");
    eng.set_root_element(root);
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent: root,
        child: body,
    });
    eng.add_stylesheet(origin, css);
    (eng, root, body)
}

fn append_el(eng: &mut CssEngine, parent: CssNodeId, tag: &str, cls: &str) -> CssNodeId {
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
fn scope_donut_implicit_start_and_quoted_parens() {
    let css = r#"
        @scope (.card) to (.slot) {
            .item { color: rgb(10, 200, 30); }
        }
        @scope to (.stop) {
            .free { opacity: 0.4; }
        }
        @scope ([data-x="a)b"]) to ([data-y="c(d"]) {
            .q { opacity: 0.6; }
        }
    "#;
    let (mut eng, _root, body) = mount_with_sheet(css, StyleSheetOrigin::Author);
    let card = append_el(&mut eng, body, "div", "card");
    let inside = append_el(&mut eng, card, "span", "item");
    let slot = append_el(&mut eng, card, "div", "slot");
    let hole = append_el(&mut eng, slot, "span", "item");

    let free_ok = append_el(&mut eng, body, "div", "free");
    let stop = append_el(&mut eng, body, "div", "stop");
    let free_stopped = append_el(&mut eng, stop, "div", "free");

    let q_host = append_el(&mut eng, body, "div", "");
    eng.apply_mutation(CssDomMutation::SetAttributes {
        node: q_host,
        attrs: vec![ElementAttr {
            name: "data-x".into(),
            value: "a)b".into(),
        }],
    });
    let q_in = append_el(&mut eng, q_host, "span", "q");
    let q_lim = append_el(&mut eng, q_host, "div", "");
    eng.apply_mutation(CssDomMutation::SetAttributes {
        node: q_lim,
        attrs: vec![ElementAttr {
            name: "data-y".into(),
            value: "c(d".into(),
        }],
    });
    let q_out = append_el(&mut eng, q_lim, "span", "q");

    drop(eng.restyle());
    assert_eq!(
        eng.paint_style(inside).expect("inside").text_color,
        Color::rgb(10, 200, 30)
    );
    assert_ne!(
        eng.paint_style(hole).expect("hole").text_color,
        Color::rgb(10, 200, 30)
    );
    assert_eq!(eng.paint_style(free_ok).expect("free_ok").opacity, 0.4);
    assert_eq!(
        eng.paint_style(free_stopped).expect("free_stopped").opacity,
        1.0
    );
    assert_eq!(eng.paint_style(q_in).expect("q_in").opacity, 0.6);
    assert_eq!(eng.paint_style(q_out).expect("q_out").opacity, 1.0);
}

#[test]
fn registered_property_validates_sibling_var_reference() {
    let css = r#"
        @property --accent { syntax: "<color>"; inherits: false; initial-value: rgb(1, 2, 3); }
        .box {
            --raw: 42px;
            --accent: var(--raw);
            color: var(--accent);
        }
    "#;
    let (mut eng, _root, body) = mount_with_sheet(css, StyleSheetOrigin::Author);
    let b = append_el(&mut eng, body, "div", "box");
    drop(eng.restyle());
    assert_eq!(
        eng.paint_style(b).expect("box").text_color,
        Color::rgb(1, 2, 3)
    );
}

#[test]
fn has_never_match_and_webkit_pseudo_element_do_not_poison_list() {
    let css = r#"
        .t:has(#a#b) { opacity: 0.1; }
        input:-webkit-autofill::placeholder, .ok { opacity: 0.5; }
    "#;
    let (mut eng, _root, body) = mount_with_sheet(css, StyleSheetOrigin::Author);
    let t = append_el(&mut eng, body, "div", "t");
    let ok = append_el(&mut eng, body, "div", "ok");
    drop(eng.restyle());
    assert_eq!(eng.paint_style(t).expect("t").opacity, 1.0);
    assert_eq!(eng.paint_style(ok).expect("ok").opacity, 0.5);
}

#[test]
fn ua_and_author_layers_do_not_collide() {
    let (mut eng, _root, body) = mount_with_sheet(
        "@layer base { .x { opacity: 0.2; } }",
        StyleSheetOrigin::UserAgent,
    );
    eng.add_stylesheet(
        StyleSheetOrigin::Author,
        "@layer base { .x { opacity: 0.8; } }",
    );
    let x = append_el(&mut eng, body, "div", "x");
    drop(eng.restyle());
    assert_eq!(eng.paint_style(x).expect("x").opacity, 0.8);
}

#[test]
fn aspect_ratio_slash_and_overflow_and_rtl_logical_corners() {
    let css = r#"
        .ratio-ok { aspect-ratio: 16 / 9; }
        .ratio-ovf { aspect-ratio: 1e308 / 1e-308; }
        .rtl-box { direction: rtl; border-start-start-radius: 12px; border-end-end-radius: 6px; }
        .ltr-box { direction: ltr; border-start-start-radius: 12px; border-end-end-radius: 6px; }
        .child-inh { direction: rtl; border-start-start-radius: inherit; }
        .child-ini { direction: rtl; border-start-start-radius: initial; }
    "#;
    let (mut eng, _root, body) = mount_with_sheet(css, StyleSheetOrigin::Author);
    let r_ok = append_el(&mut eng, body, "div", "ratio-ok");
    let r_ovf = append_el(&mut eng, body, "div", "ratio-ovf");
    let rtl = append_el(&mut eng, body, "div", "rtl-box");
    let ltr = append_el(&mut eng, body, "div", "ltr-box");
    let child_inh = append_el(&mut eng, rtl, "div", "child-inh");
    let child_ini = append_el(&mut eng, rtl, "div", "child-ini");
    drop(eng.restyle());

    let ok_layout = eng.layout_style(r_ok).expect("ratio-ok");
    let ovf_layout = eng.layout_style(r_ovf).expect("ratio-ovf");
    assert!(ok_layout.aspect_ratio.is_some());
    assert!(ovf_layout.aspect_ratio.is_none());

    let ltr_radii = eng.paint_style(ltr).expect("ltr").corner_radii;
    let rtl_radii = eng.paint_style(rtl).expect("rtl").corner_radii;
    assert_eq!(
        eng.text_style(rtl).expect("rtl text").0.direction,
        TextDirection::Rtl
    );
    assert_eq!(
        [
            ltr_radii.top_left,
            ltr_radii.top_right,
            ltr_radii.bottom_right,
            ltr_radii.bottom_left,
        ],
        [12.0, 0.0, 6.0, 0.0]
    );
    assert_eq!(
        [
            rtl_radii.top_left,
            rtl_radii.top_right,
            rtl_radii.bottom_right,
            rtl_radii.bottom_left,
        ],
        [0.0, 12.0, 0.0, 6.0]
    );
    assert_eq!(
        eng.paint_style(child_inh)
            .expect("inh")
            .corner_radii
            .top_right,
        12.0
    );
    assert_eq!(
        eng.paint_style(child_ini)
            .expect("ini")
            .corner_radii
            .top_right,
        0.0
    );
}

#[test]
fn logical_shorthand_reverts_and_media_gated_at_rules_flip() {
    let css = r#"
        @layer base {
            .flow { flex-direction: column; margin-inline: 10px; padding-block: 8px; }
        }
        @layer top {
            .flow { flex-flow: row wrap; flex-direction: revert-layer; margin-inline-start: revert-layer; padding-block-start: revert-layer; }
        }
        @media (min-width: 900px) {
            @property --gate { syntax: "<color>"; inherits: true; initial-value: rgb(9, 99, 199); }
        }
        .gated { color: var(--gate, rgb(200, 10, 10)); }
        .bad-anim { transition-property: 123px; animation-name: 123; }
    "#;
    let (mut eng, _root, body) = mount_with_sheet(css, StyleSheetOrigin::Author);
    let _ = eng.set_viewport(600.0, 800.0, 1.0);
    let gated = append_el(&mut eng, body, "div", "gated");
    let bad = append_el(&mut eng, body, "div", "bad-anim");
    let flow = append_el(&mut eng, body, "div", "flow");
    drop(eng.restyle());
    let flow_layout = eng.layout_style(flow).expect("flow layout");
    assert_eq!(
        flow_layout.flex_direction,
        krui_style::FlexDirection::Column
    );
    assert_eq!(flow_layout.margin.left, 10.0);
    assert_eq!(flow_layout.padding.top, 8.0);
    assert_eq!(
        eng.paint_style(gated).expect("narrow").text_color,
        Color::rgb(200, 10, 10)
    );
    assert!(eng.paint_style(bad).expect("bad").animations.is_empty());

    assert!(eng.set_viewport(1200.0, 800.0, 1.0));
    drop(eng.restyle());
    assert_eq!(
        eng.paint_style(gated).expect("wide").text_color,
        Color::rgb(9, 99, 199)
    );
}

#[test]
fn round8_media_scheme_pointer_nested_reverts_and_border_inherit() {
    let css = r#"
        @media (prefers-color-scheme: dark) {
            @property --dg { syntax: "<color>"; inherits: true; initial-value: rgb(12, 34, 56); }
        }
        .dg { color: var(--dg, rgb(200, 20, 20)); }
        @layer base { .bl { border-left-width: 4px; border-left-style: solid; } }
        @layer top { .bl { border-inline: 2px solid rgb(255, 0, 0); border-left-width: revert-layer; } }
        @property --cyc { syntax: "<color>"; inherits: false; initial-value: rgb(1, 2, 3); }
        .cyc { --cyc: var(--cyc); --sib: var(--cyc); color: var(--sib); }
        .bw { border: 4px none rgb(255, 0, 0); border-style: solid; }
        .rp { border-top-left-radius: 50%; }
        .rc { border-top-left-radius: inherit; }
        .cp { color: rgb(255, 0, 0); border: 2px solid; }
        .cc { color: rgb(0, 0, 255); border-top-color: inherit; }
    "#;
    let (mut eng, _root, body) = mount_with_sheet(css, StyleSheetOrigin::Author);
    let dg = append_el(&mut eng, body, "div", "dg");
    let bl = append_el(&mut eng, body, "div", "bl");
    let cyc = append_el(&mut eng, body, "div", "cyc");
    let bw = append_el(&mut eng, body, "div", "bw");
    let rp = append_el(&mut eng, body, "div", "rp");
    let rc = append_el(&mut eng, rp, "div", "rc");
    let cp = append_el(&mut eng, body, "div", "cp");
    let cc = append_el(&mut eng, cp, "div", "cc");
    drop(eng.restyle());

    assert_eq!(
        eng.paint_style(dg).expect("light").text_color,
        Color::rgb(200, 20, 20)
    );
    assert_eq!(
        eng.layout_style(bl)
            .expect("bl")
            .border_edges
            .expect("edges")
            .left,
        4.0
    );
    assert_eq!(
        eng.paint_style(cyc).expect("cyc").text_color,
        Color::rgb(1, 2, 3)
    );
    assert_eq!(eng.layout_style(bw).expect("bw").border_width, 4.0);
    assert_eq!(eng.paint_style(rc).expect("rc").border_radius, 0.0);
    assert_eq!(eng.paint_style(rc).expect("rc").corner_radii_pct_mask, 0x01);
    assert_eq!(
        eng.paint_style(cc)
            .expect("cc")
            .border_side_colors
            .expect("sides")[0],
        Color::rgb(255, 0, 0)
    );

    eng.set_color_scheme(krui_style::ColorScheme::Dark);
    drop(eng.restyle());
    assert_eq!(
        eng.paint_style(dg).expect("dark").text_color,
        Color::rgb(12, 34, 56)
    );
}

#[test]
fn round8_parser_guards_origin_keyframes_property_selector_color_mix_clip() {
    let css = r#"
        @property --good { syntax: "<color>"; inherits: false; initial-value: rgb(4, 5, 6); }
        @property --good { syntax: "<color>"; inherits: false; initial-value: bogus; }
        @property --good { syntax: <color>; inherits: false; initial-value: rgb(9, 9, 9); }
        .prop { color: var(--good); }
        .o1 { transform-origin: top; }
        .o2 { transform-origin: top right; }
        .o3 { transform-origin: 10px 20px bogus; }
        .cm { color: rgb(7, 8, 9); color: color-mix(in srgb, red 2e38%, blue 2e38%); }
        .cl { clip-path: inset(10px round bogus); }
        div:not(::before) { opacity: 0.2; }
        div::before.cls { opacity: 0.3; }
        @keyframes kf { -20% { opacity: 0.1; } 0% { opacity: 0.5; } 150% { opacity: 0.9; } 100% { opacity: 1; } }
        .kf { animation: kf 1s linear; }
    "#;
    let (mut eng, _root, body) = mount_with_sheet(css, StyleSheetOrigin::Author);
    let prop = append_el(&mut eng, body, "div", "prop");
    let o1 = append_el(&mut eng, body, "div", "o1");
    let o2 = append_el(&mut eng, body, "div", "o2");
    let o3 = append_el(&mut eng, body, "div", "o3");
    let cm = append_el(&mut eng, body, "div", "cm");
    let cl = append_el(&mut eng, body, "div", "cl");
    let div_cls = append_el(&mut eng, body, "div", "cls");
    drop(eng.restyle());

    assert_eq!(
        eng.paint_style(prop).expect("prop").text_color,
        Color::rgb(4, 5, 6)
    );
    let po1 = eng.paint_style(o1).expect("o1");
    assert_eq!(
        po1.standalone_transform.origin_x,
        krui_style::OriginAxis::Percent(50.0)
    );
    assert_eq!(
        po1.standalone_transform.origin_y,
        krui_style::OriginAxis::Percent(0.0)
    );
    let po2 = eng.paint_style(o2).expect("o2");
    assert_eq!(
        po2.standalone_transform.origin_x,
        krui_style::OriginAxis::Percent(100.0)
    );
    assert_eq!(
        po2.standalone_transform.origin_y,
        krui_style::OriginAxis::Percent(0.0)
    );
    let po3 = eng.paint_style(o3).expect("o3");
    assert_eq!(
        po3.standalone_transform.origin_x,
        krui_style::OriginAxis::CENTER
    );
    assert_eq!(
        eng.paint_style(cm).expect("cm").text_color,
        Color::rgb(7, 8, 9)
    );
    assert!(eng.paint_style(cl).expect("cl").clip_path.is_none());
    assert_eq!(eng.paint_style(div_cls).expect("div_cls").opacity, 1.0);
    let kfs = eng.keyframes_defs();
    let kf = kfs
        .iter()
        .find(|k| k.name == "kf")
        .expect("expected @keyframes kf");
    assert!(
        kf.stops.iter().all(|s| (0.0..=1.0).contains(&s.offset)),
        "out-of-range keyframe stops must be rejected: {:?}",
        kf.stops.iter().map(|s| s.offset).collect::<Vec<_>>()
    );
}

#[test]
fn round9_logical_rtl_alias_font_var_border_anim_reverts_and_border_width_inherit() {
    let css = r#"
        @layer base {
            .m1 { margin-inline-start: 10px; }
            .m2 { margin-left: 10px; }
            .rtl { border-right-width: 5px; border-right-style: solid; }
            .bwv { --bw: 6px; border: var(--bw) solid rgb(255, 0, 0); }
            .fn { font: calc(12px + 4px) / 1.5 Inter; }
            .an { animation: 1s -progress; }
        }
        @layer top {
            .m1 { margin: 20px; margin-inline: revert-layer; }
            .m2 { margin: 20px; margin-inline-start: revert-layer; }
            .rtl { direction: rtl; border: 2px solid rgb(0, 0, 255); border-inline-start: revert-layer; }
            .bwv { border: 2px solid rgb(0, 0, 255); border-left-width: revert-layer; }
            .fn { font: 30px / 2 Arial; font-size: revert-layer; }
            .an { animation: 2s other; animation-name: revert-layer; }
        }
        .bp { border: 4px none rgb(255, 0, 0); }
        .bc { border-top-width: inherit; border-top-style: solid; }
    "#;
    let (mut eng, _root, body) = mount_with_sheet(css, StyleSheetOrigin::Author);
    let m1 = append_el(&mut eng, body, "div", "m1");
    let m2 = append_el(&mut eng, body, "div", "m2");
    let rtl = append_el(&mut eng, body, "div", "rtl");
    let bwv = append_el(&mut eng, body, "div", "bwv");
    let fn_el = append_el(&mut eng, body, "div", "fn");
    let an = append_el(&mut eng, body, "div", "an");
    let bp = append_el(&mut eng, body, "div", "bp");
    let bc = append_el(&mut eng, bp, "div", "bc");
    drop(eng.restyle());

    assert_eq!(eng.layout_style(m1).expect("m1").margin.left, 10.0);
    assert_eq!(eng.layout_style(m2).expect("m2").margin.left, 10.0);
    assert_eq!(
        eng.layout_style(rtl)
            .expect("rtl")
            .border_edges
            .expect("edges")
            .right,
        5.0
    );
    assert_eq!(
        eng.layout_style(bwv)
            .expect("bwv")
            .border_edges
            .expect("edges")
            .left,
        6.0
    );
    assert_eq!(eng.text_style(fn_el).expect("fn").0.font_size, 16.0);
    assert_eq!(
        eng.paint_style(an)
            .expect("an")
            .animations
            .to_vec()
            .first()
            .map(|a| a.name.as_str()),
        Some("-progress")
    );
    assert_eq!(
        eng.layout_style(bc)
            .expect("bc")
            .border_edges
            .expect("edges")
            .top,
        0.0
    );
}

#[test]
fn round10_comments_hue_calc_reverts_and_anim() {
    let css = r#"
        @layer /* c */ base, top;
        @keyframes /* c */ fade { from /* c */, 50% { opacity: 0.2; } to { opacity: 1; } }
        @layer base {
            .bgc { background: rgb(255, 0, 0) calc(50% - 10px) top; }
            .fw { font: 550 16px / 24px Inter; }
        }
        @layer top {
            .bgc { background: rgb(0, 0, 255); background-color: revert-layer; }
            .fw { font: 700 20px Arial; font-size: revert-layer; }
        }
        .hue1 { color: hsl(calc(0.5turn), 100%, 50%); }
        .hue2 { color: oklch(0.7 0.15 calc(120deg + 60deg)); }
        .trf { transition: filter 200ms, fill 200ms; }
        .kf { animation: fade 1s; }
    "#;
    let (mut eng, _root, body) = mount_with_sheet(css, StyleSheetOrigin::Author);
    let bgc = append_el(&mut eng, body, "div", "bgc");
    let fw = append_el(&mut eng, body, "div", "fw");
    let hue1 = append_el(&mut eng, body, "div", "hue1");
    let hue2 = append_el(&mut eng, body, "div", "hue2");
    let trf = append_el(&mut eng, body, "div", "trf");
    let kf = append_el(&mut eng, body, "div", "kf");
    drop(eng.restyle());

    assert_eq!(
        eng.paint_style(bgc).expect("bgc").background_color,
        Color::rgb(255, 0, 0)
    );
    assert_eq!(eng.text_style(fw).expect("fw").0.font_size, 16.0);
    let h1 = eng.paint_style(hue1).expect("hue1").text_color;
    assert_eq!((h1.r, h1.g, h1.b), (0, 255, 255));
    let h2 = eng.paint_style(hue2).expect("hue2").text_color;
    assert!(
        h2.g > h2.r && h2.b > h2.r,
        "expected cyan-ish oklch, got {h2:?}"
    );
    assert_eq!(
        eng.paint_style(trf).expect("trf").transition.mask.0,
        krui_style::TransitionMask::FILTER
    );
    assert_eq!(
        eng.paint_style(kf)
            .expect("kf")
            .animations
            .to_vec()
            .first()
            .map(|a| a.name.as_str()),
        Some("fade")
    );
}

#[test]
fn round10_current_color_and_logical_borders() {
    let css = r#"
        .cur { border: 2px solid; border-color: currentColor rgb(255, 0, 0); color: rgb(0, 0, 255); }
        .lbp { direction: rtl; border-inline-start-width: 7px; border-inline-start-style: solid; border-inline-start-color: rgb(12, 34, 56); }
        .lbc { direction: rtl; border-inline-start-width: inherit; border-inline-start-style: inherit; border-inline-start-color: inherit; }
        .lbi { direction: rtl; border-inline-start-width: 7px; border-inline-start-style: solid; border-inline-start-width: initial; }
    "#;
    let (mut eng, _root, body) = mount_with_sheet(css, StyleSheetOrigin::Author);
    let cur = append_el(&mut eng, body, "div", "cur");
    let lbp = append_el(&mut eng, body, "div", "lbp");
    let lbc = append_el(&mut eng, lbp, "div", "lbc");
    let lbi = append_el(&mut eng, body, "div", "lbi");
    drop(eng.restyle());

    let sides = eng
        .paint_style(cur)
        .expect("cur")
        .border_side_colors
        .expect("sides");
    assert_eq!(sides[0], Color::rgb(0, 0, 255));
    assert_eq!(sides[1], Color::rgb(255, 0, 0));
    assert_eq!(
        eng.layout_style(lbc)
            .expect("lbc")
            .border_edges
            .expect("e")
            .right,
        7.0
    );
    assert_eq!(
        eng.layout_style(lbi)
            .expect("lbi")
            .border_edges
            .expect("e")
            .right,
        0.0
    );
}

#[test]
fn round11_css_wave_b_regressions() {
    let css = r#"
        .bp { color: rgb(1, 2, 3); border: 2px solid rgb(255, 0, 0); border: initial; }
        .bc { color: rgb(40, 50, 60); border-top-color: inherit; border-top-style: solid; border-top-width: 2px; }
        .wrap { @layer /* comment */ nested_l { opacity: 0.4; } }
        @layer base {
            .bgc { background: linear-gradient(red, blue), rgb(10, 20, 30); }
            .bgv { background: rgb(1, 2, 3) var(--x) / cover; }
            .bgvu { background: var(--x) / cover; }
        }
        @layer top {
            .bgc { background: rgb(0, 0, 255); background-color: revert-layer; }
            .bgv { background: rgb(9, 8, 7); background-color: revert-layer; }
            .bgvu { background: rgb(9, 8, 7); background-color: revert-layer; }
        }
        .card { > .header & { opacity: 0.25; } }
        .bgs { background-size: 50% 50%; background-size: none; }
        @supports (background-size: none) { .sup { opacity: 0.1; } }
        .cq { container-type: INLINE-SIZE; }
    "#;
    let (mut eng, _root, body) = mount_with_sheet(css, StyleSheetOrigin::Author);
    let bp = append_el(&mut eng, body, "div", "bp");
    let bc = append_el(&mut eng, bp, "div", "bc");
    let wrap = append_el(&mut eng, body, "div", "wrap");
    let bgc = append_el(&mut eng, body, "div", "bgc");
    let bgv = append_el(&mut eng, body, "div", "bgv");
    let bgvu = append_el(&mut eng, body, "div", "bgvu");
    let outside_hdr = append_el(&mut eng, body, "div", "header");
    let outside_card = append_el(&mut eng, outside_hdr, "div", "card");
    let card = append_el(&mut eng, body, "div", "card");
    let inner_hdr = append_el(&mut eng, card, "div", "header");
    let inner_card = append_el(&mut eng, inner_hdr, "div", "card");
    let bgs = append_el(&mut eng, body, "div", "bgs");
    let sup = append_el(&mut eng, body, "div", "sup");
    drop(eng.restyle());

    assert_eq!(
        eng.paint_style(bc)
            .expect("bc")
            .border_side_colors
            .expect("sides")[0],
        Color::rgb(1, 2, 3)
    );
    assert_eq!(eng.paint_style(wrap).expect("wrap").opacity, 0.4);
    assert_eq!(
        eng.paint_style(bgc).expect("bgc").background_color,
        Color::rgb(10, 20, 30)
    );
    assert_eq!(
        eng.paint_style(bgv).expect("bgv").background_color,
        Color::rgb(1, 2, 3)
    );
    assert_eq!(
        eng.paint_style(bgvu).expect("bgvu").background_color,
        Color::TRANSPARENT
    );
    assert_eq!(eng.paint_style(outside_card).expect("out").opacity, 1.0);
    assert_eq!(eng.paint_style(inner_card).expect("in").opacity, 0.25);
    assert_eq!(
        eng.paint_style(bgs).expect("bgs").bg_size_scale,
        Some((0.5, 0.5))
    );
    assert_eq!(eng.paint_style(sup).expect("sup").opacity, 1.0);
    assert!(eng.has_size_containers());
}

#[test]
fn round12_css_wave_b_regressions() {
    let css = r#"
        .dur { transition-duration: 250ms; transition-duration: 0; transition-delay: 100 ms; }
        .anim { animation: fade 300ms; animation-duration: 0; }
        .bp { color: rgb(2, 3, 4); border: 5px none rgb(200, 10, 20); }
        .bc { color: rgb(40, 50, 60); border: inherit; }
        .bwp { border: 6px none rgb(9, 9, 9); }
        .bwc { border-width: inherit; border-style: solid; }
        .bcp { color: rgb(12, 34, 56); border-style: none; }
        .bcc { color: rgb(90, 90, 90); border-color: inherit; border-style: solid; border-width: 2px; }
    "#;
    let (mut eng, _root, body) = mount_with_sheet(css, StyleSheetOrigin::Author);
    let dur = append_el(&mut eng, body, "div", "dur");
    let anim = append_el(&mut eng, body, "div", "anim");
    let bp = append_el(&mut eng, body, "div", "bp");
    let bc = append_el(&mut eng, bp, "div", "bc");
    let bwp = append_el(&mut eng, body, "div", "bwp");
    let bwc = append_el(&mut eng, bwp, "div", "bwc");
    let bcp = append_el(&mut eng, body, "div", "bcp");
    let bcc = append_el(&mut eng, bcp, "div", "bcc");
    drop(eng.restyle());

    assert_eq!(
        eng.paint_style(dur).expect("dur").transition.duration_ms,
        250
    );
    assert_eq!(eng.paint_style(dur).expect("dur").transition.delay_ms, 0);
    assert_eq!(
        eng.paint_style(anim)
            .expect("anim")
            .animations
            .to_vec()
            .first()
            .map(|a| a.duration_ms),
        Some(300)
    );
    assert_eq!(eng.layout_style(bc).expect("bc").border_width, 0.0);
    assert_eq!(eng.layout_style(bwc).expect("bwc").border_width, 0.0);
    assert_eq!(
        eng.paint_style(bcc)
            .expect("bcc")
            .border_side_colors
            .expect("sides")[0],
        Color::rgb(12, 34, 56)
    );
}

#[test]
fn round13_css_wave_b_regressions() {
    let css = r#"
        :root { --d: rtl; }
        @keyframes spin { from { opacity: 0.1; } to { opacity: 1; } }
        @layer base {
            .dir_rev { margin-left: 10px; margin-right: 20px; }
            .fn_calc { font: 16px / calc(20px + 4px) Inter; }
        }
        @layer top {
            .dir_rev { direction: var(--d); margin-right: 99px; margin-inline-start: revert-layer; }
            .fn_calc { font: 20px / 30px Arial; line-height: revert-layer; }
        }
        .grad { background-image: linear-gradient(To	right, red, blue); }
        .anim_stop { animation: spin 1s infinite; animation: 1s forwards none; }
    "#;
    let (mut eng, _root, body) = mount_with_sheet(css, StyleSheetOrigin::Author);
    let dir_rev = append_el(&mut eng, body, "div", "dir_rev");
    let fn_calc = append_el(&mut eng, body, "div", "fn_calc");
    let grad = append_el(&mut eng, body, "div", "grad");
    let anim_stop = append_el(&mut eng, body, "div", "anim_stop");
    drop(eng.restyle());

    assert_eq!(
        eng.layout_style(dir_rev).expect("dir_rev").margin.right,
        20.0
    );
    assert_eq!(
        eng.text_style(fn_calc).expect("fn_calc").0.line_height,
        krui_style::LineHeight::Px(24.0)
    );
    assert!(
        eng.paint_style(grad)
            .expect("grad")
            .background_gradient
            .is_some()
    );
    assert!(
        eng.paint_style(anim_stop)
            .expect("anim_stop")
            .animations
            .is_empty()
    );
}

#[test]
fn round14_css_wave_b_regressions() {
    let css = r#"
        .utf8_g { background-image: linear-gradient(가, red, blue); }
        .bad_sp { background-image: linear-gradient(to right in bogus-space, red, blue); }
        .conic_ws { background-image: conic-gradient(From	90deg, red, blue); }
        .bg_multi { background: linear-gradient(red, blue), rgb(10, 20, 30); }
        .bg_slash { background: center / cover rgb(18, 52, 86); }
        .anim_nf { animation: 1s none forwards; }
        .ip { animation: spin 300ms; transition: opacity 300ms; }
        .ic { animation-duration: inherit; animation-name: fade; transition-duration: inherit; transition-property: opacity; }
        @layer a/*c*/.b { .lay { color: rgb(255, 0, 0); } }
        @layer a { .lay { color: rgb(1, 2, 3); } }
        @layer base { .fmin { font: min(16px, 2vw) Inter; } }
        @layer top { .fmin { font: 20px Arial; font-size: revert-layer; } }
        [class="foo bar"] { background-color: rgb(7, 8, 9); }
        [style="color: red"] { opacity: 0.4; }
    "#;
    let (mut eng, _root, body) = mount_with_sheet(css, StyleSheetOrigin::Author);
    let _ = eng.set_viewport(1000.0, 800.0, 1.0);
    let utf8_g = append_el(&mut eng, body, "div", "utf8_g");
    let bad_sp = append_el(&mut eng, body, "div", "bad_sp");
    let conic_ws = append_el(&mut eng, body, "div", "conic_ws");
    let bg_multi = append_el(&mut eng, body, "div", "bg_multi");
    let bg_slash = append_el(&mut eng, body, "div", "bg_slash");
    let anim_nf = append_el(&mut eng, body, "div", "anim_nf");
    let ip = append_el(&mut eng, body, "div", "ip");
    let ic = append_el(&mut eng, ip, "div", "ic");
    let lay = append_el(&mut eng, body, "div", "lay");
    let fmin = append_el(&mut eng, body, "div", "fmin");
    let attr_cls = append_el(&mut eng, body, "div", "");
    eng.apply_mutation(CssDomMutation::SetAttributes {
        node: attr_cls,
        attrs: ["class", "style"]
            .into_iter()
            .zip(["foo bar", "color: red"])
            .map(|(k, v)| ElementAttr {
                name: k.into(),
                value: v.into(),
            })
            .collect(),
    });
    drop(eng.restyle());

    let p = |n| eng.paint_style(n).expect("p");
    assert!(p(utf8_g).background_gradient.is_none());
    assert!(p(bad_sp).background_gradient.is_none());
    assert_eq!(p(conic_ws).conic_gradient.expect("cg").from_angle_deg, 90.0);
    let bm = p(bg_multi);
    assert!(bm.background_gradient.is_some() && bm.background_color == Color::rgb(10, 20, 30));
    assert_eq!(p(bg_slash).background_color, Color::rgb(18, 52, 86));
    assert!(p(anim_nf).animations.is_empty());
    let icp = p(ic);
    let ic_anim = icp.animations.to_vec();
    assert_eq!(
        (
            ic_anim[0].name.as_str(),
            ic_anim[0].duration_ms,
            icp.transition.duration_ms
        ),
        ("fade", 300, 300)
    );
    assert_eq!(p(lay).text_color, Color::rgb(1, 2, 3));
    assert_eq!(eng.text_style(fmin).expect("fmin").0.font_size, 16.0);
    assert_eq!(p(attr_cls).background_color, Color::rgb(7, 8, 9));
    assert_eq!(p(attr_cls).text_color, Color::rgb(255, 0, 0));
    assert!((p(attr_cls).opacity - 0.4).abs() < 1e-4);
}
