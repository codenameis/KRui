//! Wave 2B regression tests for `krui-css-engine`: `@font-face` data URIs,
//! `all` cascade ordering, inline `style` sync, `@supports`/`@property` honesty, and exact math.

#![cfg(test)]
#![forbid(unsafe_code)]

use krui_css_engine::{CssDomMutation, CssEngine, DeviceConfig, StyleSheetOrigin};
use krui_style::{Color, Dimension, FontContainerFormat};

fn setup_parent_child(
    parent_tag: &str,
    child_tag: &str,
) -> (CssEngine, krui_css_engine::CssNodeId) {
    let mut eng = CssEngine::new(DeviceConfig::default());
    let root = eng.alloc_element(parent_tag);
    let child = eng.alloc_element(child_tag);
    eng.set_root_element(root);
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent: root,
        child,
    });
    (eng, child)
}

#[test]
fn font_face_data_uri_comma_and_fallback_format_are_preserved() {
    let mut eng = CssEngine::new(DeviceConfig::default());
    // Valid SFNT header `[0, 1, 0, 0]` base64-encoded is `AAEAAA==`.
    eng.add_stylesheet(
        StyleSheetOrigin::Author,
        r#"@font-face {
            font-family: "TestData";
            src: url("missing.woff2") format("woff2"), url("data:font/ttf;base64,AAEAAA==") format("truetype");
        }"#,
    );
    let rules = eng.font_face_rules();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].family, "TestData");
    assert_eq!(rules[0].container_format, FontContainerFormat::Sfnt);
    assert_eq!(rules[0].sources.len(), 1);
}

#[test]
fn all_shorthand_applies_once_and_initial_width_resets_without_deferred() {
    let (mut eng, btn) = setup_parent_child("div", "button");
    eng.add_stylesheet(
        StyleSheetOrigin::Author,
        "div { width: 220px; } \
         button { all: unset; color: #ffffff; font-size: 20px; } \
         button.inh { all: inherit; width: initial; }",
    );
    drop(eng.restyle());
    let paint = eng.paint_style(btn).expect("button paint");
    let (text, _) = eng.text_style(btn).expect("button text");
    assert_eq!(paint.text_color, Color::rgb(255, 255, 255));
    assert_eq!(text.font_size, 20.0);

    eng.apply_mutation(CssDomMutation::SetClasses {
        node: btn,
        classes: vec!["inh".into()],
    });
    drop(eng.restyle());
    let layout = eng.layout_style(btn).expect("button layout");
    assert_eq!(layout.width, Dimension::Auto);
}

#[test]
fn set_single_attribute_style_syncs_inline_css() {
    let (mut eng, child) = setup_parent_child("div", "div");
    eng.apply_mutation(CssDomMutation::SetSingleAttribute {
        node: child,
        name: "style".into(),
        value: Some("opacity: 0.25;".into()),
    });
    drop(eng.restyle());
    let paint = eng.paint_style(child).expect("child paint");
    assert!((paint.opacity - 0.25).abs() < 1e-4);

    eng.apply_mutation(CssDomMutation::SetSingleAttribute {
        node: child,
        name: "style".into(),
        value: None,
    });
    drop(eng.restyle());
    let cleared = eng.paint_style(child).expect("cleared paint");
    assert!((cleared.opacity - 1.0).abs() < 1e-4);
}

#[test]
fn supports_and_property_syntax_reject_stubs_and_malformed_var() {
    let (mut eng, child) = setup_parent_child("div", "div");
    eng.add_stylesheet(
        StyleSheetOrigin::Author,
        r#"
        @property --mode { syntax: "light | dark"; inherits: false; initial-value: light; }
        @property --accent { syntax: "<color>"; inherits: false; initial-value: #112233; }
        div { --mode: 999px; --accent: 999px; color: var(--accent); opacity: 0.5; }
        @supports (mix-blend-mode: 999px ???) { div { opacity: 0.1; } }
        @supports (width: var(--x) ((( ) { div { opacity: 0.2; } }
        @supports (order: 1) { div { opacity: 0.3; } }
        @supports (background-repeat: repeat) { div { opacity: 0.4; } }
        "#,
    );
    drop(eng.restyle());
    let paint = eng.paint_style(child).expect("child paint");
    assert!((paint.opacity - 0.5).abs() < 1e-4);
    assert_eq!(
        paint.text_color,
        krui_style::Color::rgb(0x11, 0x22, 0x33),
        "@property invalid write must fall back to initial-value on the consumer property"
    );
}

#[test]
fn percent_border_radius_px_gradient_and_nonlinear_transform_calc() {
    let (mut eng, child) = setup_parent_child("div", "div");
    eng.add_stylesheet(
        StyleSheetOrigin::Author,
        "div { \
            border-radius: 10%; \
            background-image: linear-gradient(90deg, #ff0000 0px, #0000ff 50px); \
            transform: translateX(min(50%, 40px)); \
         }",
    );
    drop(eng.restyle());
    let paint = eng.paint_style(child).expect("child paint");
    let radii = paint.resolve_corner_radii(40.0, 40.0);
    assert!(
        radii.iter().all(|&r| (r - 4.0).abs() < 1e-4),
        "expected radii near 4.0, got {radii:?}"
    );
    let lg = paint.background_gradient.expect("linear gradient");
    assert!(!lg.extra_stops.is_empty());
    let (resolved, pos3) = lg.extra_stops.resolve_for_span(200.0);
    assert_eq!(pos3.expect("px stops resolved")[2], 0.25);
    resolved.with_stops(|s| assert!((s[1].position - 0.25).abs() < 1e-4));

    let aff_wide = paint.effective_affine_for_rect(0.0, 0.0, 200.0, 40.0);
    let aff_narrow = paint.effective_affine_for_rect(0.0, 0.0, 60.0, 40.0);
    assert!((aff_wide.tx - 40.0).abs() < 1e-4);
    assert!((aff_narrow.tx - 30.0).abs() < 1e-4);
}
