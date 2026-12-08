#![forbid(unsafe_code)]

use krui_style::{Color, ColorScheme};
use krui_stylo_bridge::{
    DeviceConfig, DomElementState, ElementAttr, PointerKind, StyleSheetOrigin, StyloDamage,
    StyloDomMutation, StyloNodeId, StyloStyleEngine,
};

const CURATED_PACKS: &[(&str, [u8; 3], [u8; 3])] = &[
    ("ocean", [0x25, 0x63, 0xeb], [0x60, 0xa5, 0xfa]),
    ("emerald", [0x04, 0x78, 0x57], [0x34, 0xd3, 0x99]),
    ("rose", [0xbe, 0x12, 0x3c], [0xfb, 0x71, 0x85]),
    ("amber", [0xb4, 0x53, 0x09], [0xfb, 0xbf, 0x24]),
    ("violet", [0x6d, 0x28, 0xd9], [0xa7, 0x8b, 0xfa]),
    ("cyan", [0x0e, 0x74, 0x90], [0x22, 0xd3, 0xee]),
    ("slate", [0x18, 0x18, 0x1b], [0xf4, 0xf4, 0xf5]),
];

fn new_engine() -> StyloStyleEngine {
    StyloStyleEngine::new(DeviceConfig {
        viewport_width: 1280.0,
        viewport_height: 840.0,
        dpr: 1.0,
        color_scheme: ColorScheme::Light,
        pointer: PointerKind::FineHover,
        unstyled: true,
    })
}

fn load_full_theme_stack(engine: &mut StyloStyleEngine, colors_first: bool) {
    engine.add_stylesheet(
        StyleSheetOrigin::Author,
        "@layer tokens, base, components, utilities;",
    );
    let actions_base = include_str!("../../../crates/ui/components/actions_base.css");
    engine.add_stylesheet(
        StyleSheetOrigin::Author,
        &format!("@layer components {{\n{actions_base}\n}}"),
    );
    if colors_first {
        engine.add_stylesheet(
            StyleSheetOrigin::Author,
            include_str!("../../../crates/ui/themes/colors.css"),
        );
    }
    engine.add_stylesheet(
        StyleSheetOrigin::Author,
        include_str!("../../../crates/ui/themes/material.css"),
    );
    engine.add_stylesheet(
        StyleSheetOrigin::Author,
        include_str!("../../../crates/ui/themes/tailwind.css"),
    );
    engine.add_stylesheet(
        StyleSheetOrigin::Author,
        include_str!("../../../crates/ui/themes/micl.css"),
    );
    if !colors_first {
        engine.add_stylesheet(
            StyleSheetOrigin::Author,
            include_str!("../../../crates/ui/themes/colors.css"),
        );
    }
    engine.add_stylesheet(
        StyleSheetOrigin::Author,
        r#"
        .probe-surface {
            background-color: var(--krui-bg);
            color: var(--krui-text);
            border: 1px solid var(--krui-border);
        }
        "#,
    );
}

struct ProbeDom {
    root: StyloNodeId,
    nested_surface: StyloNodeId,
    nested_btn: StyloNodeId,
    micl_card: StyloNodeId,
    micl_check: StyloNodeId,
}

fn build_probe_dom(engine: &mut StyloStyleEngine) -> ProbeDom {
    let html = engine.alloc_element("html");
    let body = engine.alloc_element("body");
    let root = engine.alloc_element("div");
    let page = engine.alloc_element("section");
    let nested_surface = engine.alloc_element("div");
    let nested_btn = engine.alloc_element("button");
    let micl_card = engine.alloc_element("label");
    let micl_check = engine.alloc_element("input");

    engine.set_root_element(html);
    for (parent, child) in [
        (html, body),
        (body, root),
        (root, page),
        (page, nested_surface),
        (nested_surface, nested_btn),
        (nested_surface, micl_card),
        (micl_card, micl_check),
    ] {
        engine.apply_mutation(StyloDomMutation::AppendChild { parent, child });
    }
    engine.apply_mutation(StyloDomMutation::SetClasses {
        node: nested_surface,
        classes: vec!["probe-surface".into()],
    });
    engine.apply_mutation(StyloDomMutation::SetClasses {
        node: nested_btn,
        classes: vec!["krui-ui-btn".into(), "krui-ui-btn-filled".into()],
    });
    engine.apply_mutation(StyloDomMutation::SetClasses {
        node: micl_card,
        classes: vec!["micl-select-card".into()],
    });
    engine.apply_mutation(StyloDomMutation::SetState {
        node: micl_check,
        state: DomElementState::CHECKED,
    });
    engine.apply_mutation(StyloDomMutation::SetAttributes {
        node: root,
        attrs: vec![
            ElementAttr {
                name: "data-theme".into(),
                value: "material".into(),
            },
            ElementAttr {
                name: "data-color".into(),
                value: "default".into(),
            },
        ],
    });

    ProbeDom {
        root,
        nested_surface,
        nested_btn,
        micl_card,
        micl_check,
    }
}

fn srgb_channel_to_linear(c: u8) -> f64 {
    let v = f64::from(c) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(c: Color) -> f64 {
    0.2126 * srgb_channel_to_linear(c.r)
        + 0.7152 * srgb_channel_to_linear(c.g)
        + 0.0722 * srgb_channel_to_linear(c.b)
}

fn contrast_ratio(a: Color, b: Color) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn set_root_theme_and_color(
    engine: &mut StyloStyleEngine,
    root: StyloNodeId,
    theme: &str,
    color: &str,
    inline_style: Option<&str>,
) {
    engine.apply_mutation(StyloDomMutation::SetAttributes {
        node: root,
        attrs: vec![
            ElementAttr {
                name: "data-theme".into(),
                value: theme.into(),
            },
            ElementAttr {
                name: "data-color".into(),
                value: color.into(),
            },
        ],
    });
    if let Some(css) = inline_style {
        engine.apply_mutation(StyloDomMutation::SetInlineStyle {
            node: root,
            css: css.into(),
        });
    } else {
        engine.apply_mutation(StyloDomMutation::SetInlineStyle {
            node: root,
            css: String::new(),
        });
    }
}

#[test]
fn curated_packs_override_both_themes_with_zero_relayout_zero_diags_and_wcag_aa() {
    for colors_first in [false, true] {
        let mut engine = new_engine();
        load_full_theme_stack(&mut engine, colors_first);
        let dom = build_probe_dom(&mut engine);

        let _ = engine.restyle();
        let init_diags = engine.take_diagnostics();
        assert!(
            init_diags.is_empty(),
            "colors_first={colors_first}: unexpected CSS diagnostics: {init_diags:?}"
        );

        let default_btn = engine.paint_style(dom.nested_btn).expect("default btn");
        assert_eq!(
            (
                default_btn.background_color.r,
                default_btn.background_color.g,
                default_btn.background_color.b
            ),
            (0x67, 0x50, 0xa4),
            "data-color=\"default\" must preserve Material default purple"
        );

        for &(slug, expected_light, expected_dark) in CURATED_PACKS {
            let mat_btn =
                assert_curated_pack_material_light(&mut engine, &dom, slug, expected_light);
            assert_curated_pack_tailwind_and_dark(&mut engine, &dom, slug, mat_btn, expected_dark);
        }
        let _ = dom.micl_check;
    }
}

fn assert_curated_pack_material_light(
    engine: &mut StyloStyleEngine,
    dom: &ProbeDom,
    slug: &str,
    expected_light: [u8; 3],
) -> krui_style::PaintStyle {
    engine.set_color_scheme(ColorScheme::Light);
    set_root_theme_and_color(engine, dom.root, "material", slug, None);
    let mat_report = engine.restyle();
    let diags = engine.take_diagnostics();
    assert!(diags.is_empty(), "{slug} material diags: {diags:?}");
    assert!(
        !mat_report
            .nodes
            .values()
            .any(|d| *d == StyloDamage::Relayout),
        "{slug} material switch caused Relayout: {:?}",
        mat_report.nodes
    );

    let mat_btn = engine.paint_style(dom.nested_btn).expect("mat btn");
    let mat_surf = engine.paint_style(dom.nested_surface).expect("mat surf");
    let mat_micl = engine.paint_style(dom.micl_card).expect("mat micl");
    assert_eq!(
        (
            mat_btn.background_color.r,
            mat_btn.background_color.g,
            mat_btn.background_color.b
        ),
        (expected_light[0], expected_light[1], expected_light[2]),
        "pack={slug} light material accent mismatch"
    );
    assert!((mat_btn.border_radius - 999.0).abs() < 0.01);
    assert!(
        contrast_ratio(mat_btn.background_color, mat_btn.text_color) >= 4.5,
        "pack={slug} light button contrast < 4.5"
    );
    assert!(
        contrast_ratio(mat_surf.background_color, mat_surf.text_color) >= 4.5,
        "pack={slug} light surface contrast < 4.5"
    );
    assert_eq!(
        (
            mat_micl.border_color.r,
            mat_micl.border_color.g,
            mat_micl.border_color.b
        ),
        (expected_light[0], expected_light[1], expected_light[2]),
        "pack={slug} micl checked border must follow color pack"
    );
    mat_btn
}

fn assert_curated_pack_tailwind_and_dark(
    engine: &mut StyloStyleEngine,
    dom: &ProbeDom,
    slug: &str,
    mat_btn: krui_style::PaintStyle,
    expected_dark: [u8; 3],
) {
    set_root_theme_and_color(engine, dom.root, "tailwind", slug, None);
    let tw_report = engine.restyle();
    assert!(
        !tw_report
            .nodes
            .values()
            .any(|d| *d == StyloDamage::Relayout),
        "{slug} tailwind switch caused Relayout: {:?}",
        tw_report.nodes
    );
    let tw_btn = engine.paint_style(dom.nested_btn).expect("tw btn");
    assert_eq!(
        tw_btn.background_color, mat_btn.background_color,
        "pack={slug} Tailwind & Material must share identical color overrides"
    );
    assert_eq!(tw_btn.text_color, mat_btn.text_color);
    assert!((tw_btn.border_radius - 6.0).abs() < 0.01);

    engine.set_color_scheme(ColorScheme::Dark);
    let dark_report = engine.restyle();
    assert!(
        !dark_report
            .nodes
            .values()
            .any(|d| *d == StyloDamage::Relayout),
        "{slug} dark switch caused Relayout"
    );
    let dark_btn = engine.paint_style(dom.nested_btn).expect("dark btn");
    let dark_surf = engine.paint_style(dom.nested_surface).expect("dark surf");
    assert_eq!(
        (
            dark_btn.background_color.r,
            dark_btn.background_color.g,
            dark_btn.background_color.b
        ),
        (expected_dark[0], expected_dark[1], expected_dark[2]),
        "pack={slug} dark accent mismatch"
    );
    assert!(
        contrast_ratio(dark_btn.background_color, dark_btn.text_color) >= 4.5,
        "pack={slug} dark button contrast < 4.5"
    );
    assert!(
        contrast_ratio(dark_surf.background_color, dark_surf.text_color) >= 4.5,
        "pack={slug} dark surface contrast < 4.5"
    );
}

#[test]
fn custom_oklch_seed_derives_distinct_light_and_dark_colors_with_zero_relayout() {
    let mut engine = new_engine();
    load_full_theme_stack(&mut engine, false);
    let dom = build_probe_dom(&mut engine);
    let _ = engine.restyle();
    let _ = engine.take_diagnostics();

    set_root_theme_and_color(
        &mut engine,
        dom.root,
        "material",
        "custom",
        Some("--krui-seed-hue: 145; --krui-seed-chroma: 0.18;"),
    );
    let r1 = engine.restyle();
    let d1 = engine.take_diagnostics();
    assert!(d1.is_empty(), "custom hue 145 diagnostics: {d1:?}");
    assert!(!r1.nodes.values().any(|d| *d == StyloDamage::Relayout));
    let green_btn = engine.paint_style(dom.nested_btn).expect("green custom");
    assert!(
        green_btn.background_color.g > green_btn.background_color.r
            && green_btn.background_color.g > green_btn.background_color.b,
        "hue=145 must produce green-dominant accent, got {:?}",
        green_btn.background_color
    );

    set_root_theme_and_color(
        &mut engine,
        dom.root,
        "tailwind",
        "custom",
        Some("--krui-seed-hue: 25; --krui-seed-chroma: 0.20;"),
    );
    let r2 = engine.restyle();
    let d2 = engine.take_diagnostics();
    assert!(d2.is_empty(), "custom hue 25 diagnostics: {d2:?}");
    assert!(!r2.nodes.values().any(|d| *d == StyloDamage::Relayout));
    let coral_btn = engine.paint_style(dom.nested_btn).expect("coral custom");
    assert!(
        coral_btn.background_color.r > coral_btn.background_color.b,
        "hue=25 must produce warm red/orange accent, got {:?}",
        coral_btn.background_color
    );
    assert_ne!(green_btn.background_color, coral_btn.background_color);

    engine.set_color_scheme(ColorScheme::Dark);
    let _ = engine.restyle();
    let coral_dark = engine.paint_style(dom.nested_btn).expect("coral dark");
    assert_ne!(coral_dark.background_color, coral_btn.background_color);
}
