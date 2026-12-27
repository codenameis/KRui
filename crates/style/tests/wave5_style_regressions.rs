//! Wave 5A regression tests for `krui-style` easing, transitions, `padding_explicit`, and radii lerp.

#![forbid(unsafe_code)]

use krui_style::{
    apply_layout_masked_lerp, interpolate_paint_with_size, solve_cubic_bezier, CornerRadii, Edges,
    InsetEdges, LayoutLerpEndpoint, LayoutStyle, LayoutTransitionMask, PaintStyle, TransitionCurve,
    TransitionMask, TransitionSpec,
};

#[test]
fn linear_and_bezier_easing_sanitize_non_finite_inputs() {
    assert_eq!(TransitionCurve::Linear.sample(f32::NAN), 0.0);
    assert_eq!(TransitionCurve::Linear.sample(f32::NEG_INFINITY), 0.0);
    assert_eq!(TransitionCurve::Linear.sample(f32::INFINITY), 1.0);
    assert_eq!(solve_cubic_bezier(0.25, 0.1, 0.25, 1.0, f32::NAN), 0.0);
    assert_eq!(
        solve_cubic_bezier(0.25, 0.1, 0.25, 1.0, f32::NEG_INFINITY),
        0.0
    );
    assert_eq!(solve_cubic_bezier(0.25, 0.1, 0.25, 1.0, f32::INFINITY), 1.0);
}

#[test]
fn padding_explicit_bit_is_preserved_across_default_interpolation() {
    let from = LayoutStyle::default();
    let to = LayoutStyle::default();
    let mut out = LayoutStyle::default();
    let mut fs = 16.0_f32;
    apply_layout_masked_lerp(
        LayoutLerpEndpoint {
            style: &from,
            font_size: 16.0,
        },
        LayoutLerpEndpoint {
            style: &to,
            font_size: 16.0,
        },
        LayoutTransitionMask(LayoutTransitionMask::PADDING),
        0.5,
        &mut out,
        &mut fs,
    );
    assert!(!out.explicit_flags.padding_explicit());

    let mut explicit_to = LayoutStyle::default();
    explicit_to.set_padding_all(InsetEdges::from_px_edges(Edges::all(12.0)));
    apply_layout_masked_lerp(
        LayoutLerpEndpoint {
            style: &from,
            font_size: 16.0,
        },
        LayoutLerpEndpoint {
            style: &explicit_to,
            font_size: 16.0,
        },
        LayoutTransitionMask(LayoutTransitionMask::PADDING),
        0.5,
        &mut out,
        &mut fs,
    );
    assert!(out.explicit_flags.padding_explicit());
}

#[test]
fn has_layout_transition_ignores_zero_duration_layout_clauses() {
    let spec = TransitionSpec::parse_css("opacity 300ms, width 0ms")
        .expect("parse multi-clause transition");
    assert!(spec.is_active());
    assert!(!spec.has_layout_transition());

    let active_layout = TransitionSpec::parse_css("opacity 300ms, width 150ms")
        .expect("parse active layout transition");
    assert!(active_layout.has_layout_transition());
}

#[test]
fn border_radius_lerp_resolves_mixed_percent_and_px_using_real_box_size() {
    let from = PaintStyle {
        corner_radii: CornerRadii::all(10.0),
        corner_radii_pct_mask: 0,
        ..PaintStyle::default()
    };
    let to = PaintStyle {
        corner_radii: CornerRadii::all(50.0),
        corner_radii_pct_mask: 0b1111,
        ..PaintStyle::default()
    };
    let mid = interpolate_paint_with_size(
        &from,
        &to,
        TransitionMask(TransitionMask::BORDER_RADIUS),
        0.5,
        (200.0, 100.0),
    );
    assert_eq!(mid.corner_radii_pct_mask, 0);
    // 50% of min(200, 100) = 50px; midpoint with 10px = 30px
    assert!((mid.corner_radii.top_left - 30.0).abs() < 1e-3);
}
