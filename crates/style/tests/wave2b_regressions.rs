//! Wave 2B regression tests for `krui-style`: spacing dim interpolation, easing safety,
//! canonical float `Eq` reflexivity, and bounded interners.

#![forbid(unsafe_code)]

use krui_style::{
    Color, Dimension, FontContainerFormat, GradientStop, GradientStopsRef, GridTrack,
    GridTrackList, InsetEdges, KeyframeStop, KeyframesDef, LayoutLerpEndpoint, LayoutPatchOp,
    LayoutStyle, LayoutTransitionMask, LinearCurveRef, LinearStop, StepPosition, TransformLength,
    TransformListRef, TransformOp, TransitionClause, TransitionCurve, TransitionExtraClauses,
    apply_layout_masked_lerp, sample_keyframes,
};

#[test]
fn margin_and_padding_dims_interpolate_smoothly_in_transitions_and_keyframes() {
    let mut from = LayoutStyle::default();
    from.set_margin_all(InsetEdges {
        top: Dimension::Px(0.0),
        right: Dimension::Auto,
        bottom: Dimension::Px(0.0),
        left: Dimension::Auto,
    });
    from.set_padding_all(InsetEdges {
        top: Dimension::Px(0.0),
        right: Dimension::Percent(10.0),
        bottom: Dimension::Px(0.0),
        left: Dimension::Percent(10.0),
    });
    let mut to = LayoutStyle::default();
    to.set_margin_all(InsetEdges {
        top: Dimension::Px(40.0),
        right: Dimension::Auto,
        bottom: Dimension::Px(40.0),
        left: Dimension::Auto,
    });
    to.set_padding_all(InsetEdges {
        top: Dimension::Px(32.0),
        right: Dimension::Percent(10.0),
        bottom: Dimension::Px(32.0),
        left: Dimension::Percent(10.0),
    });

    let mut out = from;
    let mut out_fs = 16.0_f32;
    apply_layout_masked_lerp(
        LayoutLerpEndpoint {
            style: &from,
            font_size: 16.0,
        },
        LayoutLerpEndpoint {
            style: &to,
            font_size: 16.0,
        },
        LayoutTransitionMask(LayoutTransitionMask::MARGIN | LayoutTransitionMask::PADDING),
        0.25,
        &mut out,
        &mut out_fs,
    );
    assert_eq!(out.effective_margin_dims().top, Dimension::Px(10.0));
    assert_eq!(out.effective_margin_dims().right, Dimension::Auto);
    assert_eq!(out.effective_padding_dims().top, Dimension::Px(8.0));
    assert_eq!(out.effective_padding_dims().right, Dimension::Percent(10.0));

    let def = KeyframesDef {
        name: "pad".into(),
        touches_layout: true,
        stops: vec![
            KeyframeStop {
                offset: 0.0,
                paint_ops: Vec::new(),
                layout_ops: vec![LayoutPatchOp::MarginDims(from.margin_dims)],
                easing: None,
            },
            KeyframeStop {
                offset: 1.0,
                paint_ops: Vec::new(),
                layout_ops: vec![LayoutPatchOp::MarginDims(to.margin_dims)],
                easing: None,
            },
        ],
    };
    let (_, kf_layout) = sample_keyframes(&def, &krui_style::PaintStyle::default(), &from, 0.75);
    assert_eq!(kf_layout.effective_margin_dims().top, Dimension::Px(30.0));
    assert_eq!(kf_layout.effective_margin_dims().right, Dimension::Auto);
}

#[test]
fn steps_easing_infinity_nan_never_panics_and_float_eq_is_reflexive() {
    let steps = TransitionCurve::Steps {
        count: 1,
        pos: StepPosition::JumpStart,
    };
    assert_eq!(steps.sample(f32::INFINITY), 1.0);
    assert_eq!(steps.sample(f32::NEG_INFINITY), 0.0);
    assert_eq!(steps.sample(f32::NAN), 0.0);

    static NAN_STOPS: &[LinearStop] = &[
        LinearStop {
            t: f32::NAN,
            y: f32::NAN,
        },
        LinearStop { t: 1.0, y: 1.0 },
    ];
    let lin_a = TransitionCurve::LinearStops(LinearCurveRef::static_stops(NAN_STOPS));
    let lin_b = TransitionCurve::LinearStops(LinearCurveRef::static_stops(NAN_STOPS));
    assert_eq!(lin_a, lin_b);
    assert_eq!(lin_a.sample(f32::NAN), 0.0);

    let g_stop = GradientStop {
        color: Color::rgb(1, 2, 3),
        position: f32::NAN,
        is_px: false,
    };
    let g_a = GradientStopsRef::from_stops(&[g_stop]);
    let g_b = GradientStopsRef::from_stops(&[g_stop]);
    assert_eq!(g_a, g_b);

    let t_op = TransformOp::Translate3d(
        TransformLength::px(f32::NAN),
        TransformLength::px(0.0),
        f32::NAN,
    );
    let t_a = TransformListRef::from_ops(&[t_op]);
    let t_b = TransformListRef::from_ops(&[t_op]);
    assert_eq!(t_a, t_b);

    let clause = TransitionClause {
        curve: TransitionCurve::CubicBezier {
            x1: f32::NAN,
            y1: 0.0,
            x2: 1.0,
            y2: 1.0,
        },
        ..TransitionClause::EMPTY
    };
    let extra_a = TransitionExtraClauses::from_vec(vec![clause]);
    let extra_b = TransitionExtraClauses::from_vec(vec![clause]);
    assert_eq!(extra_a, extra_b);
    let _ = FontContainerFormat::Sfnt;
}

#[test]
fn grid_track_list_handles_5000_unique_inserts_without_panicking() {
    let first = GridTrackList::from_slice(&[GridTrack::Px(10.0)]);
    for i in 0..5_000_u32 {
        let list = GridTrackList::from_slice(&[GridTrack::Px(i as f32)]);
        list.with_tracks(|t| assert_eq!(t, &[GridTrack::Px(i as f32)]));
    }
    first.with_tracks(|t| assert_eq!(t, &[GridTrack::Px(10.0)]));
    let nan_a = GridTrackList::from_slice(&[GridTrack::Px(f32::NAN)]);
    let nan_b = GridTrackList::from_slice(&[GridTrack::Px(f32::NAN)]);
    assert_eq!(nan_a, nan_b);
}
