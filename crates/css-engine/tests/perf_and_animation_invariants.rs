//! Regression tests for scoped CSS invalidation, pointer-var preservation,
//! ghost pseudo-element skip, `0ms` transition filtering, `animation-*` longhands,
//! and `@keyframes` variable/gradient semantics.

#![cfg(test)]
#![forbid(unsafe_code)]

use krui_css_engine::{
    CssDomMutation, CssEngine, CssNodeId, DeviceConfig, DomElementState, PseudoElementKind,
    StyleDamage, StyleSheetOrigin,
};
use krui_style::{Color, PaintPatchOp, RadialCoord, TransitionMask, TransitionSpec};
use std::fmt::Write as _;

fn mount_test_doc(css: &str) -> (CssEngine, CssNodeId, CssNodeId) {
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

fn spawn_child(eng: &mut CssEngine, parent: CssNodeId, tag: &str, cls: &str) -> CssNodeId {
    let node = eng.alloc_element(tag);
    if !cls.is_empty() {
        eng.apply_mutation(CssDomMutation::SetClasses {
            node,
            classes: vec![cls.into()],
        });
    }
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent,
        child: node,
    });
    node
}

fn build_scoped_stress_fixture() -> (CssEngine, Vec<CssNodeId>, [CssNodeId; 5]) {
    let mut css = String::from(":root { --brand: #1188ff; ");
    for i in 0..150 {
        write!(css, "--tok-{i}: {}px; ", i + 1).expect("write token");
    }
    css.push_str(
        r#"
        }
        *, *::before, *::after { box-sizing: border-box; }
        .micl-select-card:has(input:checked) { border-color: #22aa44; }
        .btn:hover { background-color: #334455; }
        .hover-card {
            background-image: radial-gradient(circle at var(--krui-hover-x, 50%) var(--krui-hover-y, 50%), #ffffff40 0%, transparent 100%);
            background-size: 1000% 1000%;
        }
        .rip::after {
            content: "";
            background-image: radial-gradient(circle at var(--krui-pointer-x, 50%) var(--krui-pointer-y, 50%), #00000033 0%, transparent 100%);
            background-size: 1000% 1000%;
        }
        "#,
    );
    let (mut eng, _root, body) = mount_test_doc(&css);
    let items = (0..100)
        .map(|_| spawn_child(&mut eng, body, "div", "item"))
        .collect();
    let btn = spawn_child(&mut eng, body, "button", "btn");
    let hover_card = spawn_child(&mut eng, body, "div", "hover-card");
    let rip = spawn_child(&mut eng, body, "button", "rip");
    let card = spawn_child(&mut eng, body, "div", "micl-select-card");
    let input = spawn_child(&mut eng, card, "input", "");
    drop(eng.restyle());
    (eng, items, [btn, hover_card, rip, card, input])
}

#[test]
fn scoped_has_and_shared_vars_prevent_sibling_or_ghost_damage() {
    let (mut eng, items, [btn, hover_card, rip, card, input]) = build_scoped_stress_fixture();

    // Ghost `::before`/`::after` without `content` must not materialize from `*, *::before, *::after`.
    assert!(
        eng.pseudo_paint_style(items[0], PseudoElementKind::Before)
            .is_none()
    );
    assert!(
        eng.pseudo_paint_style(items[0], PseudoElementKind::After)
            .is_none()
    );

    // `bg_size_scale` (`1000%`) syncs onto `radial_gradient.size_scale_x`.
    let hc_rg = eng
        .paint_style(hover_card)
        .and_then(|p| p.radial_gradient)
        .expect("hover-card radial gradient");
    assert!((hc_rg.size_scale_x - 10.0).abs() < 1e-3);
    assert_eq!(
        hc_rg.center_x,
        RadialCoord::PointerHover { fallback_pct: 50.0 }
    );

    assert_pointer_vars_preserved(&mut eng, hover_card, rip);
    assert_scoped_invalidation(&mut eng, &items, btn, card, input);
}

fn assert_pointer_vars_preserved(eng: &mut CssEngine, hover_card: CssNodeId, rip: CssNodeId) {
    eng.apply_mutation(CssDomMutation::SetInlineStyle {
        node: hover_card,
        css: "--krui-hover-x: 42px; --krui-hover-y: 18px;".into(),
    });
    let hover_report = eng.restyle();
    assert!(
        hover_report.nodes.is_empty(),
        "expected empty damage report for dynamic pointer var inline style, got {:?}",
        hover_report.nodes
    );
    let hc_rg_after = eng
        .paint_style(hover_card)
        .and_then(|p| p.radial_gradient)
        .expect("hover-card radial gradient after inline");
    assert_eq!(
        hc_rg_after.center_x,
        RadialCoord::PointerHover { fallback_pct: 50.0 }
    );

    eng.apply_mutation(CssDomMutation::SetInlineStyle {
        node: rip,
        css: "--krui-pointer-x: 42px; --krui-pointer-y: 18px;".into(),
    });
    let rip_report = eng.restyle();
    assert!(!rip_report.nodes.contains_key(&rip));
    let rip_after_rg = eng
        .pseudo_paint_style(rip, PseudoElementKind::After)
        .and_then(|p| p.radial_gradient)
        .expect("rip ::after radial gradient");
    assert_eq!(
        rip_after_rg.center_x,
        RadialCoord::PointerLatched { fallback_pct: 50.0 }
    );
}

fn assert_scoped_invalidation(
    eng: &mut CssEngine,
    items: &[CssNodeId],
    btn: CssNodeId,
    card: CssNodeId,
    input: CssNodeId,
) {
    eng.apply_mutation(CssDomMutation::SetState {
        node: input,
        state: DomElementState::CHECKED,
    });
    let check_report = eng.restyle();
    assert!(check_report.nodes.contains_key(&card));
    assert!(items.iter().all(|id| !check_report.nodes.contains_key(id)));

    eng.apply_mutation(CssDomMutation::SetState {
        node: btn,
        state: DomElementState::HOVER,
    });
    let btn_report = eng.restyle();
    assert_eq!(btn_report.nodes.get(&btn), Some(&StyleDamage::Repaint));
    assert!(items.iter().all(|id| !btn_report.nodes.contains_key(id)));

    let skips_before = eng.perf_counters().restyle_skipped_by_filter;
    eng.apply_mutation(CssDomMutation::SetState {
        node: items[0],
        state: DomElementState::FOCUS_VISIBLE,
    });
    let skip_report = eng.restyle();
    assert!(skip_report.nodes.is_empty());
    assert!(eng.perf_counters().restyle_skipped_by_filter > skips_before);
}

#[test]
fn zero_ms_transition_does_not_emit_active_transition() {
    let css = r#"
        .chip { transition: 0s; }
        .partial { transition: opacity 250ms ease, background-color 0s; }
    "#;
    let (mut eng, _root, body) = mount_test_doc(css);
    let chip = spawn_child(&mut eng, body, "div", "chip");
    let partial = spawn_child(&mut eng, body, "div", "partial");
    drop(eng.restyle());

    let chip_tr = eng.paint_style(chip).expect("chip paint").transition;
    assert_eq!(chip_tr.duration_ms, 0);
    assert!(!chip_tr.is_active());
    assert_eq!(chip_tr.mask, TransitionMask::NONE);
    assert_eq!(chip_tr.clause_count, 0);
    assert_eq!(chip_tr.clauses, TransitionSpec::NONE.clauses);

    let part_tr = eng.paint_style(partial).expect("partial paint").transition;
    assert!(part_tr.is_active());
    assert!(part_tr.mask.contains(TransitionMask::OPACITY));
    assert!(!part_tr.mask.contains(TransitionMask::BG_COLOR));
}

#[test]
fn animation_longhands_order_independent_and_hover_play_state_override() {
    let css = r#"
        .orb {
            animation-duration: 600ms;
            animation-delay: 50ms;
            animation-iteration-count: infinite;
            animation-name: float-y;
        }
        .orb:hover { animation-play-state: paused; }
    "#;
    let (mut eng, _root, body) = mount_test_doc(css);
    let orb = spawn_child(&mut eng, body, "div", "orb");
    drop(eng.restyle());

    let anims = eng.paint_style(orb).expect("orb paint").animations.to_vec();
    assert_eq!(anims.len(), 1);
    assert_eq!(anims[0].name, "float-y");
    assert_eq!(anims[0].duration_ms, 600);
    assert_eq!(anims[0].delay_ms, 50);
    assert_eq!(anims[0].iterations, None);
    assert!(!anims[0].paused);

    eng.apply_mutation(CssDomMutation::SetState {
        node: orb,
        state: DomElementState::HOVER,
    });
    drop(eng.restyle());
    let hovered_anims = eng
        .paint_style(orb)
        .expect("hovered orb paint")
        .animations
        .to_vec();
    assert_eq!(hovered_anims.len(), 1);
    assert!(hovered_anims[0].paused);
}

#[test]
fn keyframes_resolves_var_color_and_preserves_gradients() {
    let css = r#"
        :root { --brand: #112233; }
        @keyframes glow {
            0% { color: var(--brand); background: #ff00aa; }
            50% { box-shadow: 0 2px 8px #00000044; border-top-color: #00ff00; }
            100% { background-image: none; }
        }
    "#;
    let (mut eng, _root, _body) = mount_test_doc(css);
    drop(eng.restyle());
    let defs = eng.keyframes_defs();
    let glow = defs
        .iter()
        .find(|d| d.name == "glow")
        .expect("glow keyframes");
    assert_eq!(glow.stops.len(), 3);

    let s0 = &glow.stops[0].paint_ops;
    assert!(
        s0.iter().any(
            |op| matches!(op, PaintPatchOp::TextColor(c) if *c == Color::rgb(0x11, 0x22, 0x33))
        )
    );
    assert!(s0.iter().any(|op| matches!(
        op,
        PaintPatchOp::BackgroundColor(c) if *c == Color::rgb(0xff, 0x00, 0xaa)
    )));
    assert!(!s0.iter().any(|op| matches!(
        op,
        PaintPatchOp::BackgroundGradient(None) | PaintPatchOp::RadialGradient(None)
    )));

    let s1 = &glow.stops[1].paint_ops;
    assert!(
        s1.iter()
            .any(|op| matches!(op, PaintPatchOp::ShadowStack(_)))
    );
    assert!(
        s1.iter()
            .any(|op| matches!(op, PaintPatchOp::BorderSideColors(Some(_))))
    );

    let s2 = &glow.stops[2].paint_ops;
    assert!(
        s2.iter()
            .any(|op| matches!(op, PaintPatchOp::BackgroundGradient(None)))
    );
    assert!(
        s2.iter()
            .any(|op| matches!(op, PaintPatchOp::RadialGradient(None)))
    );
}
