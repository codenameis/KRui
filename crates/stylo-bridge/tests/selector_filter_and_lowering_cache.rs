//! Task 4 tests: Stylo `SelectorDepIndex` pre-filter and epoch-scoped `ComputedValues` lowering cache.

#![forbid(unsafe_code)]

use krui_style::Color;
use krui_stylo_bridge::{
    DeviceConfig, DomElementState, StyleSheetOrigin, StyloDomMutation, StyloNodeId,
    StyloStyleEngine,
};

fn make_engine_with_root(css: &str) -> (StyloStyleEngine, StyloNodeId) {
    let mut engine = StyloStyleEngine::new(DeviceConfig::default());
    let root = engine.alloc_element("div");
    engine.set_root_element(root);
    engine.add_stylesheet(StyleSheetOrigin::Author, css);
    let _ = engine.restyle();
    (engine, root)
}

#[test]
fn unreferenced_class_toggle_skips_restyle_until_stylesheet_references_it() {
    let (mut engine, root) =
        make_engine_with_root(".btn { color: #111111; } .btn:hover { color: #222222; }");
    let btn = engine.alloc_element("button");
    engine.apply_mutation(StyloDomMutation::AppendChild {
        parent: root,
        child: btn,
    });
    engine.apply_mutation(StyloDomMutation::SetClasses {
        node: btn,
        classes: vec!["btn".to_string()],
    });
    let _ = engine.restyle();

    engine.reset_perf_counters();
    engine.apply_mutation(StyloDomMutation::SetClasses {
        node: btn,
        classes: vec!["btn".to_string(), "active-row".to_string()],
    });
    let r1 = engine.restyle();
    assert!(
        r1.nodes.is_empty(),
        "unreferenced class toggle must not restyle"
    );
    assert!(engine.perf_counters().restyle_skipped_by_filter >= 1);

    engine.add_stylesheet(StyleSheetOrigin::Author, ".active-row { color: #e11d48; }");
    let _ = engine.restyle();

    engine.reset_perf_counters();
    engine.apply_mutation(StyloDomMutation::SetClasses {
        node: btn,
        classes: vec!["btn".to_string()],
    });
    let r2 = engine.restyle();
    assert!(
        r2.nodes.contains_key(&btn),
        "newly added stylesheet rule for `.active-row` must disable skipping for it"
    );
}

#[test]
fn unreferenced_pseudo_state_bit_skips_while_referenced_state_restyles() {
    let (mut engine, root) =
        make_engine_with_root(".btn { color: #111111; } .btn:hover { color: #38bdf8; }");
    let btn = engine.alloc_element("button");
    engine.apply_mutation(StyloDomMutation::AppendChild {
        parent: root,
        child: btn,
    });
    engine.apply_mutation(StyloDomMutation::SetClasses {
        node: btn,
        classes: vec!["btn".to_string()],
    });
    let _ = engine.restyle();

    engine.reset_perf_counters();
    engine.apply_mutation(StyloDomMutation::SetState {
        node: btn,
        state: DomElementState::ACTIVE,
    });
    let r_active = engine.restyle();
    assert!(r_active.nodes.is_empty());
    assert!(engine.perf_counters().restyle_skipped_by_filter >= 1);

    engine.apply_mutation(StyloDomMutation::SetState {
        node: btn,
        state: DomElementState::ACTIVE.union(DomElementState::HOVER),
    });
    let r_hover = engine.restyle();
    assert!(r_hover.nodes.contains_key(&btn));
}

#[test]
fn has_and_attribute_selectors_never_get_skipped() {
    let (mut engine, root) = make_engine_with_root(
        ".card { color: #111111; } .card:has(.flag) { color: #ef4444; } [data-custom=\"on\"] { color: #22c55e; }",
    );
    let card = engine.alloc_element("div");
    let child = engine.alloc_element("span");
    engine.apply_mutation(StyloDomMutation::AppendChild {
        parent: root,
        child: card,
    });
    engine.apply_mutation(StyloDomMutation::AppendChild {
        parent: card,
        child,
    });
    engine.apply_mutation(StyloDomMutation::SetClasses {
        node: card,
        classes: vec!["card".to_string()],
    });
    let _ = engine.restyle();

    engine.apply_mutation(StyloDomMutation::SetClasses {
        node: child,
        classes: vec!["flag".to_string()],
    });
    let r1 = engine.restyle();
    assert!(
        r1.nodes.contains_key(&card),
        ":has(.flag) must restyle parent card"
    );

    engine.apply_mutation(StyloDomMutation::SetSingleAttribute {
        node: child,
        name: "data-custom".to_string(),
        value: Some("on".to_string()),
    });
    let r2 = engine.restyle();
    assert!(
        r2.nodes.contains_key(&child),
        "[data-custom] mutation must restyle"
    );
}

#[test]
fn identical_sibling_restyle_hits_lowering_cache_with_zero_aba_stale_hits() {
    let mut engine = StyloStyleEngine::new(DeviceConfig::default());
    let root = engine.alloc_element("div");
    engine.set_root_element(root);
    let sheet = engine.add_stylesheet(
        StyleSheetOrigin::Author,
        ".row { background-color: #1e293b; color: #f8fafc; font-size: 14px; padding: 6px; }",
    );
    let mut rows = Vec::with_capacity(500);
    for _ in 0..500 {
        let r = engine.alloc_element("div");
        engine.apply_mutation(StyloDomMutation::AppendChild {
            parent: root,
            child: r,
        });
        engine.apply_mutation(StyloDomMutation::SetClasses {
            node: r,
            classes: vec!["row".to_string()],
        });
        rows.push(r);
    }
    let _ = engine.restyle();

    engine.reset_perf_counters();
    let expected_paint = engine.paint_style(rows[0]).expect("paint0");
    let expected_text = engine.text_style(rows[0]).expect("text0");
    let expected_meta = engine.box_meta(rows[0]).expect("meta0");
    for &r in &rows[1..] {
        assert_eq!(engine.paint_style(r).expect("paint"), expected_paint);
        assert_eq!(engine.text_style(r).expect("text"), expected_text);
        assert_eq!(engine.box_meta(r).expect("meta"), expected_meta);
    }
    let counters = engine.perf_counters();
    assert!(
        counters.lowering_cache_hits >= 490,
        "expected >= 490 lowering cache hits across 500 identical `.row` siblings, got {:?}",
        counters
    );

    assert!(engine.replace_stylesheet(
        sheet,
        ".row { background-color: #ef4444; color: #000000; font-size: 14px; padding: 6px; }",
    ));
    let _ = engine.restyle();
    let updated_paint = engine.paint_style(rows[499]).expect("updated paint");
    assert_eq!(updated_paint.background_color, Color::rgb(239, 68, 68));
    assert_eq!(updated_paint.text_color, Color::rgb(0, 0, 0));
}

#[test]
fn set_viewport_without_media_or_viewport_units_skips_restyle() {
    let (mut engine, root) =
        make_engine_with_root(".card { width: 140px; padding: 8px; background: #1e293b; }");
    let card = engine.alloc_element("div");
    engine.apply_mutation(StyloDomMutation::AppendChild {
        parent: root,
        child: card,
    });
    engine.apply_mutation(StyloDomMutation::SetClasses {
        node: card,
        classes: vec!["card".to_string()],
    });
    let _ = engine.restyle();

    engine.reset_perf_counters();
    assert!(!engine.set_viewport(960.0, 800.0, 1.0));
    let r = engine.restyle();
    assert!(r.nodes.is_empty());
    assert_eq!(engine.perf_counters().restyle_passes, 0);
}

#[test]
fn set_viewport_crossing_media_breakpoint_restyles_and_updates_style() {
    let (mut engine, root) = make_engine_with_root(
        ".box { color: #112233; } @media (max-width: 600px) { .box { color: #ef4444; } }",
    );
    let el = engine.alloc_element("div");
    engine.apply_mutation(StyloDomMutation::AppendChild {
        parent: root,
        child: el,
    });
    engine.apply_mutation(StyloDomMutation::SetClasses {
        node: el,
        classes: vec!["box".to_string()],
    });
    let _ = engine.restyle();
    assert_eq!(
        engine.paint_style(el).expect("wide").text_color,
        Color::rgb(0x11, 0x22, 0x33)
    );

    assert!(!engine.set_viewport(900.0, 800.0, 1.0));
    assert!(engine.set_viewport(500.0, 800.0, 1.0));
    let r = engine.restyle();
    assert!(r.nodes.contains_key(&el));
    assert_eq!(
        engine.paint_style(el).expect("narrow").text_color,
        Color::rgb(0xef, 0x44, 0x44)
    );
}

#[test]
fn set_viewport_with_viewport_units_restyles_even_across_consecutive_resizes() {
    let (mut engine, root) = make_engine_with_root(".hero { width: 50vw; height: 50dvh; }");
    let el = engine.alloc_element("div");
    engine.apply_mutation(StyloDomMutation::AppendChild {
        parent: root,
        child: el,
    });
    engine.apply_mutation(StyloDomMutation::SetClasses {
        node: el,
        classes: vec!["hero".to_string()],
    });
    let _ = engine.restyle();

    assert!(engine.set_viewport(1000.0, 600.0, 1.0));
    assert!(
        engine.set_viewport(640.0, 400.0, 1.0),
        "consecutive set_viewport before restyle must preserve pending viewport-unit invalidation"
    );
    let r = engine.restyle();
    assert!(r.nodes.contains_key(&el));
    let layout = engine.layout_style(el).expect("hero layout");
    assert_eq!(layout.width, krui_style::Dimension::Px(320.0));
    assert_eq!(layout.height, krui_style::Dimension::Px(200.0));
}

#[test]
fn set_classes_with_space_separated_string_does_not_skip_referenced_class() {
    let (mut engine, root) =
        make_engine_with_root(".btn { color: #112233; } .btn.active { color: #ef4444; }");
    let el = engine.alloc_element("button");
    engine.apply_mutation(StyloDomMutation::AppendChild {
        parent: root,
        child: el,
    });
    engine.apply_mutation(StyloDomMutation::SetClasses {
        node: el,
        classes: vec!["btn".to_string()],
    });
    let _ = engine.restyle();

    engine.reset_perf_counters();
    engine.apply_mutation(StyloDomMutation::SetClasses {
        node: el,
        classes: vec!["foo active".to_string()],
    });
    assert_eq!(
        engine.perf_counters().restyle_skipped_by_filter,
        0,
        "space-separated `.active` token must invalidate Stylo"
    );
    let r = engine.restyle();
    assert!(r.nodes.contains_key(&el));
}
