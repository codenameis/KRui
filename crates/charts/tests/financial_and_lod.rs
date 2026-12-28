//! Phase 2 tests: indicator exactness, 4 MarketPivot methods, 100k-bar LOD merging, & 3-layer reuse.

#![forbid(unsafe_code)]

use krui_charts::{
    AxisId, AxisSide, Bar3dData, CandleKind, CandleStyleConfig, Chart3dController, Chart3dDataset,
    Chart3dKind, Chart3dSpec, ChartController, ChartDataset, ChartPaneSpec, ChartSpec, ChartTheme,
    ColorMap3d, Domain, LineStyle, MarketPivotMethod, MergedOhlc, MinimapMode, OhlcColumns, PaneId,
    PixelRange, Scale, ScaleKind, Scatter3dData, SeriesData, SeriesSpec, SeriesStyle, StrokeColor,
    Surface3dData, SwingKind, VisibilityMode, XyColumns, YAxisSpec, bollinger_bands,
    compute_chart_layout, compute_market_pivots, compute_tooltip_position, decimate_ohlc_buckets,
    detect_swing_pivots, ema, format_tick_value, macd, normalize_anchor_return, rsi, sma,
    visible_index_range,
};
use krui_style::Color;
use krui_ui_types::{
    CanvasCommand, CanvasStrokePaint, Mods, PointerButton, PointerEvent, Size, WheelEvent,
};

#[test]
fn technical_indicators_math_matches_reference() {
    let vals = [10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0];
    let s = sma(&vals, 3);
    assert!(s[0].is_nan() && s[1].is_nan());
    assert!((s[2] - 12.0).abs() < 1e-9);
    assert!((s[6] - 20.0).abs() < 1e-9);

    let e = ema(&vals, 3);
    assert!((e[2] - 12.0).abs() < 1e-9);
    assert!((e[3] - 14.0).abs() < 1e-9);

    let bb = bollinger_bands(&vals, 3, 2.0);
    // window [10, 12, 14] mean = 12, std = sqrt((4+0+4)/3) = sqrt(8/3)
    let expected_sd = (8.0_f64 / 3.0).sqrt();
    assert!((bb.middle[2] - 12.0).abs() < 1e-9);
    assert!((bb.upper[2] - (12.0 + 2.0 * expected_sd)).abs() < 1e-9);
    assert!((bb.lower[2] - (12.0 - 2.0 * expected_sd)).abs() < 1e-9);

    // Monotonically rising prices -> RSI = 100.0
    let r = rsi(&vals, 3);
    assert!((r[3] - 100.0).abs() < 1e-9);

    // Safe on zero period / short slice
    assert!(sma(&vals, 0).iter().all(|v| v.is_nan()));
    let m = macd(&vals, 2, 4, 2);
    assert_eq!(m.macd.len(), vals.len());
    assert!(m.macd[3].is_finite());
}

#[test]
fn market_pivots_all_four_methods_and_swings_exact() {
    let (h, l, c, o) = (120.0, 100.0, 112.0, 105.0);
    let classic = compute_market_pivots(h, l, c, o, MarketPivotMethod::Classic);
    assert!((classic.pp - (120.0 + 100.0 + 112.0) / 3.0).abs() < 1e-9);
    assert!((classic.r1 - (2.0 * classic.pp - l)).abs() < 1e-9);
    assert!((classic.s1 - (2.0 * classic.pp - h)).abs() < 1e-9);
    assert!((classic.r2 - (classic.pp + 20.0)).abs() < 1e-9);

    let fib = compute_market_pivots(h, l, c, o, MarketPivotMethod::Fibonacci);
    assert!((fib.r1 - (fib.pp + 0.382 * 20.0)).abs() < 1e-9);
    assert!((fib.s2 - (fib.pp - 0.618 * 20.0)).abs() < 1e-9);

    let cam = compute_market_pivots(h, l, c, o, MarketPivotMethod::Camarilla);
    assert!((cam.r3 - (c + 20.0 * (1.1 / 4.0))).abs() < 1e-9);
    assert!((cam.s1 - (c - 20.0 * (1.1 / 12.0))).abs() < 1e-9);

    let woodie = compute_market_pivots(h, l, c, o, MarketPivotMethod::Woodie);
    assert!((woodie.pp - (h + l + 2.0 * o) / 4.0).abs() < 1e-9);

    let ohlc = OhlcColumns::new(
        vec![0.0, 1.0, 2.0, 3.0, 4.0],
        vec![10.0, 11.0, 15.0, 11.0, 12.0],
        vec![11.0, 12.0, 20.0, 12.0, 13.0],
        vec![9.0, 8.0, 12.0, 10.0, 11.0],
        vec![10.5, 9.0, 18.0, 11.0, 12.5],
        vec![100.0; 5],
    );
    let swings = detect_swing_pivots(&ohlc, 1, 1);
    assert!(
        swings
            .iter()
            .any(|s| s.kind == SwingKind::High && s.index == 2 && (s.y - 20.0).abs() < 1e-9)
    );
    assert!(
        swings
            .iter()
            .any(|s| s.kind == SwingKind::Low && s.index == 1 && (s.y - 8.0).abs() < 1e-9)
    );

    let ret = normalize_anchor_return(&[100.0, 110.0, 95.0], 0);
    assert!((ret[0] - 0.0).abs() < 1e-9);
    assert!((ret[1] - 10.0).abs() < 1e-9);
    assert!((ret[2] - (-5.0)).abs() < 1e-9);
}

#[test]
fn ohlc_100k_culling_bucket_merge_and_streaming_ticks() {
    let n = 100_000_usize;
    let mut time = Vec::with_capacity(n);
    let mut open = Vec::with_capacity(n);
    let mut high = Vec::with_capacity(n);
    let mut low = Vec::with_capacity(n);
    let mut close = Vec::with_capacity(n);
    let mut volume = Vec::with_capacity(n);
    for i in 0..n {
        let base = 100.0 + (i as f64 * 0.01).sin() * 20.0;
        time.push(i as f64);
        open.push(base);
        high.push(base + 3.0);
        low.push(base - 2.0);
        close.push(base + 1.0);
        volume.push(10.0);
    }
    let mut ohlc = OhlcColumns::new(time, open, high, low, close, volume);
    let rev0 = ohlc.revision();
    ohlc.update_last(155.0, 25.0);
    assert!(ohlc.revision() > rev0);
    assert!((ohlc.close()[n - 1] - 155.0).abs() < 1e-9);
    assert!((ohlc.volume()[n - 1] - 35.0).abs() < 1e-9);

    let vis = visible_index_range(ohlc.time(), 0.0, (n - 1) as f64);
    assert_eq!(vis, 0..n);

    let x_scale = Scale::Linear(Domain::normalized(0.0, (n - 1) as f64));
    let x_range = PixelRange {
        start: 50.0,
        end: 850.0,
    };
    let mut buckets: Vec<MergedOhlc> = Vec::new();
    decimate_ohlc_buckets(
        &ohlc,
        vis,
        (x_scale, x_range),
        0.7,
        CandleKind::Solid,
        &mut buckets,
    );
    assert!(
        buckets.len() <= 300,
        "100k candles decimated cleanly to {} pixel buckets",
        buckets.len()
    );
    // Verify exact bucket open=first, high=max, low=min, close=last, volume=sum
    let b0 = buckets[0];
    let slice_hi = ohlc.high()[b0.first_index..=b0.last_index]
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    let slice_lo = ohlc.low()[b0.first_index..=b0.last_index]
        .iter()
        .copied()
        .fold(f64::INFINITY, f64::min);
    let slice_vol: f64 = ohlc.volume()[b0.first_index..=b0.last_index].iter().sum();
    assert!((b0.open - ohlc.open()[b0.first_index]).abs() < 1e-9);
    assert!((b0.close - ohlc.close()[b0.last_index]).abs() < 1e-9);
    assert!((b0.high - slice_hi).abs() < 1e-9);
    assert!((b0.low - slice_lo).abs() < 1e-9);
    assert!((b0.volume - slice_vol).abs() < 1e-9);

    let mut ha_buckets = Vec::new();
    decimate_ohlc_buckets(
        &ohlc,
        0..20,
        (x_scale, x_range),
        0.7,
        CandleKind::HeikinAshi,
        &mut ha_buckets,
    );
    assert_eq!(ha_buckets.len(), 20);
}

fn build_threshold_candle_fixture() -> ChartController {
    let mut ds = ChartDataset::new();
    let line_id = ds.push_series(SeriesData::Xy(XyColumns::new(
        vec![0.0, 1.0, 2.0, 3.0],
        vec![-10.0, 15.0, -5.0, 25.0],
    )));
    let candle_id = ds.push_series(SeriesData::Ohlc(OhlcColumns::new(
        vec![0.0, 1.0, 2.0, 3.0],
        vec![100.0, 102.0, 101.0, 104.0],
        vec![103.0, 105.0, 104.0, 107.0],
        vec![98.0, 100.0, 99.0, 102.0],
        vec![102.0, 101.0, 104.0, 106.0],
        vec![500.0; 4],
    )));
    let spec = ChartSpec {
        title: "Test Threshold".to_string(),
        panes: vec![ChartPaneSpec {
            id: PaneId::new(0),
            title: "Main".to_string(),
            weight: 1.0,
            y_axes: vec![YAxisSpec {
                id: AxisId::new(0),
                side: AxisSide::Right,
                scale_kind: ScaleKind::Linear,
                fixed_domain: None,
                height_ratio: [0.0, 1.0],
                title: "Price".to_string(),
                percent_anchor: 1.0,
                value_suffix: "",
            }],
        }],
        series: vec![
            SeriesSpec {
                id: line_id,
                name: "Threshold".to_string(),
                pane: PaneId::new(0),
                y_axis: AxisId::new(0),
                visibility: krui_charts::VisibilityMode::Visible,
                palette_index: 0,
                style: SeriesStyle::Line(LineStyle {
                    color: StrokeColor::Threshold {
                        baseline: 0.0,
                        above: Color {
                            r: 22,
                            g: 163,
                            b: 74,
                            a: 255,
                        },
                        below: Color {
                            r: 220,
                            g: 38,
                            b: 38,
                            a: 255,
                        },
                    },
                    ..LineStyle::default()
                }),
            },
            SeriesSpec {
                id: candle_id,
                name: "Hollow".to_string(),
                pane: PaneId::new(0),
                y_axis: AxisId::new(0),
                visibility: krui_charts::VisibilityMode::Visible,
                palette_index: 1,
                style: SeriesStyle::Candle(CandleStyleConfig::standard(CandleKind::Hollow)),
            },
        ],
        ..ChartSpec::default()
    };
    ChartController::new(spec, ds, ChartTheme::trading_dark_kr())
}

#[test]
fn threshold_gradient_and_scratch_reuse_and_edge_flip() {
    let ctrl = build_threshold_candle_fixture();
    let ctx1 = ctrl.render_data_for_test(Size::new(600.0, 320.0));
    let has_threshold_grad = ctx1.commands().iter().any(|c| {
        matches!(
            c,
            CanvasCommand::StrokePolyline {
                paint: CanvasStrokePaint::Gradient(_),
                ..
            }
        )
    });
    assert!(
        has_threshold_grad,
        "Threshold color must emit single-pass Gradient StrokePolyline"
    );
    let has_push_clip = ctx1
        .commands()
        .iter()
        .any(|c| matches!(c, CanvasCommand::PushClip { .. }));
    assert!(
        !has_push_clip,
        "Data Layer must stay off software PushClip fast-path"
    );

    let cap1 = ctrl.scratch_capacity_total();
    assert!(cap1 > 0);
    let _ctx2 = ctrl.render_data_for_test(Size::new(600.0, 320.0));
    let cap2 = ctrl.scratch_capacity_total();
    assert_eq!(
        cap1, cap2,
        "RenderScratch capacity must be reused without growing on identical render"
    );

    // Hovering updates Overlay & Chrome without dirtying ViewportState revision
    let vp_rev_before = ctrl.viewport.get_untracked().revision;
    ctrl.on_pointer_move.call(PointerEvent {
        local_x: 300.0,
        local_y: 160.0,
        ..PointerEvent::default()
    });
    assert_eq!(ctrl.viewport.get_untracked().revision, vp_rev_before);
    assert!(ctrl.tooltip_visible.get_untracked());
    let ov = ctrl.render_overlay_for_test(Size::new(600.0, 320.0));
    assert!(!ov.commands().is_empty());

    // Edge-flip check near bottom-right corner
    let flipped = compute_tooltip_position([580.0, 300.0], Size::new(600.0, 320.0), 190.0, 120.0);
    assert!(flipped[0] < 580.0 && flipped[1] < 300.0);
}

#[test]
fn tick_formatting_distinguishes_zoomed_in_large_indices() {
    assert_eq!(
        format_tick_value(49_900.0, 20.0, ScaleKind::Linear),
        "49900"
    );
    assert_eq!(
        format_tick_value(49_950.0, 20.0, ScaleKind::Linear),
        "49950"
    );
    assert_eq!(
        format_tick_value(49_900.0, 5_000.0, ScaleKind::Linear),
        "49.9K"
    );
}

#[test]
fn click_shows_tooltip_and_wheel_zoom_resyncs_hover() {
    let ctrl = build_threshold_candle_fixture();
    drop(ctrl.render_data_for_test(Size::new(600.0, 320.0)));
    ctrl.on_pointer_down.call(PointerEvent {
        local_x: 240.0,
        local_y: 160.0,
        button: PointerButton::Primary,
        click_count: 1,
        ..PointerEvent::default()
    });
    assert!(ctrl.tooltip_visible.get_untracked());
    ctrl.on_pointer_up.call(PointerEvent {
        local_x: 240.0,
        local_y: 160.0,
        button: PointerButton::Primary,
        click_count: 1,
        ..PointerEvent::default()
    });
    let dom_before = ctrl.viewport.get_untracked().x_domain;
    let consumed = ctrl.on_wheel.call(WheelEvent {
        local_x: 240.0,
        local_y: 160.0,
        delta_y: 120.0,
        ..WheelEvent::default()
    });
    assert!(consumed);
    let dom_after = ctrl.viewport.get_untracked().x_domain;
    assert!(dom_after.span() < dom_before.span());
    assert!(ctrl.tooltip_visible.get_untracked());
    assert!(
        !ctrl
            .render_overlay_for_test(Size::new(600.0, 320.0))
            .commands()
            .is_empty()
    );
}

#[test]
fn commercial_3d_charts_render_orbit_and_pick_samples() {
    let surf = Chart3dDataset::Surface(Surface3dData::new(
        4,
        4,
        vec!["A".into(), "B".into(), "C".into(), "D".into()],
        vec!["1".into(), "2".into(), "3".into(), "4".into()],
        (0..16).map(|i| (i as f64) * 3.0 + 10.0).collect(),
    ));
    let ctrl = Chart3dController::new(Chart3dSpec::default(), surf, ChartTheme::trading_dark_kr());
    assert!(
        !ctrl
            .render_data_for_test(Size::new(600.0, 380.0))
            .commands()
            .is_empty()
    );
    ctrl.on_pointer_move.call(PointerEvent {
        local_x: 290.0,
        local_y: 205.0,
        ..PointerEvent::default()
    });
    assert!(ctrl.tooltip_visible.get_untracked());
    assert!(
        !ctrl
            .render_overlay_for_test(Size::new(600.0, 380.0))
            .commands()
            .is_empty()
    );

    let yaw0 = ctrl.camera.get_untracked().yaw_deg;
    ctrl.toggle_auto_orbit();
    assert!(ctrl.tick_orbit(0.05));
    assert!(ctrl.camera.get_untracked().yaw_deg > yaw0);

    let bar_ds = Chart3dDataset::Bar3d(Bar3dData::new(
        2,
        2,
        vec!["R0".into(), "R1".into()],
        vec!["C0".into(), "C1".into()],
        vec![10.0, 20.0, 30.0, 40.0],
    ));
    ctrl.set_model(
        Chart3dSpec {
            kind: Chart3dKind::Bar3d,
            color_map: ColorMap3d::Viridis,
            wireframe: VisibilityMode::Hidden,
            ..Chart3dSpec::default()
        },
        bar_ds,
    );
    assert!(
        !ctrl
            .render_data_for_test(Size::new(600.0, 380.0))
            .commands()
            .is_empty()
    );

    let sc_ds = Chart3dDataset::Scatter3d(Scatter3dData::new(
        vec![-0.2, 0.2, 0.0],
        vec![20.0, 50.0, 80.0],
        vec![0.1, -0.1, 0.2],
        vec!["P1".into(), "P2".into(), "P3".into()],
    ));
    ctrl.set_model(
        Chart3dSpec {
            kind: Chart3dKind::Scatter3d,
            ..Chart3dSpec::default()
        },
        sc_ds,
    );
    assert!(
        !ctrl
            .render_data_for_test(Size::new(600.0, 380.0))
            .commands()
            .is_empty()
    );
}

#[test]
fn shift_wheel_and_horizontal_wheel_pan_zoomed_2d_chart_cleanly() {
    let ctrl = build_threshold_candle_fixture();
    let stage = Size::new(640.0, 340.0);
    drop(ctrl.render_data_for_test(stage));
    ctrl.zoom_center(0.4);
    let zoomed = ctrl.viewport.get_untracked().x_domain;
    assert!(ctrl.viewport.get_untracked().is_zoomed());

    let shift = Mods::SHIFT;
    assert!(ctrl.on_wheel.call(WheelEvent {
        local_x: 300.0,
        local_y: 160.0,
        delta_y: -120.0,
        mods: shift,
        ..WheelEvent::default()
    }));
    let shifted = ctrl.viewport.get_untracked().x_domain;
    assert!(shifted.min() > zoomed.min() && (shifted.span() - zoomed.span()).abs() < 1e-6);

    assert!(ctrl.on_wheel.call(WheelEvent {
        local_x: 300.0,
        local_y: 160.0,
        delta_x: -60.0,
        ..WheelEvent::default()
    }));
    let panned_left = ctrl.viewport.get_untracked().x_domain;
    assert!(panned_left.min() < shifted.min());
}

#[test]
fn minimap_auto_mode_and_pointer_drag_resize_jump_control_viewport() {
    let ctrl = build_threshold_candle_fixture();
    let stage = Size::new(640.0, 360.0);
    ctrl.set_minimap_mode(MinimapMode::AutoWhenZoomed);
    let sp = ctrl.spec.get_untracked();
    let ds = ctrl.dataset.get_untracked();
    let th = ctrl.theme.get_untracked();
    assert!(
        compute_chart_layout(&sp, &ds, ctrl.viewport.get_untracked().x_domain, stage, &th)
            .minimap_rect
            .is_none()
    );

    ctrl.set_minimap_mode(MinimapMode::Always);
    let sp_a = ctrl.spec.get_untracked();
    assert!(
        compute_chart_layout(
            &sp_a,
            &ds,
            ctrl.viewport.get_untracked().x_domain,
            stage,
            &th
        )
        .minimap_rect
        .is_some()
    );

    ctrl.set_minimap_mode(MinimapMode::AutoWhenZoomed);
    ctrl.zoom_center(0.35);
    let sp_z = ctrl.spec.get_untracked();
    let mrect = compute_chart_layout(
        &sp_z,
        &ds,
        ctrl.viewport.get_untracked().x_domain,
        stage,
        &th,
    )
    .minimap_rect
    .expect("AutoWhenZoomed shows minimap when zoomed");
    assert!(!ctrl.render_data_for_test(stage).commands().is_empty());

    let mid_y = mrect.y + mrect.height * 0.5;
    ctrl.on_pointer_down.call(PointerEvent {
        local_x: mrect.x + mrect.width * 0.5,
        local_y: mid_y,
        button: PointerButton::Primary,
        click_count: 1,
        ..PointerEvent::default()
    });
    let dom0 = ctrl.viewport.get_untracked().x_domain;
    ctrl.on_pointer_move.call(PointerEvent {
        local_x: mrect.x + mrect.width * 0.65,
        local_y: mid_y,
        button: PointerButton::Primary,
        buttons: 1,
        ..PointerEvent::default()
    });
    assert!(ctrl.viewport.get_untracked().x_domain.min() > dom0.min());
    ctrl.on_pointer_up.call(PointerEvent {
        local_x: mrect.x + mrect.width * 0.65,
        local_y: mid_y,
        ..PointerEvent::default()
    });

    let right_x = mrect.x + mrect.width * 0.90;
    ctrl.on_pointer_down.call(PointerEvent {
        local_x: right_x,
        local_y: mid_y,
        button: PointerButton::Primary,
        click_count: 1,
        ..PointerEvent::default()
    });
    assert!(ctrl.viewport.get_untracked().x_domain.max() > dom0.max());
    ctrl.on_pointer_down.call(PointerEvent {
        local_x: mrect.x + 20.0,
        local_y: mid_y,
        button: PointerButton::Primary,
        click_count: 2,
        ..PointerEvent::default()
    });
    assert!(!ctrl.viewport.get_untracked().is_zoomed());
}

#[test]
fn indicators_resist_catastrophic_cancellation_and_tiny_rsi() {
    let cancel_vals = [1e17, 1.0, 1.0, 1.0];
    let s = sma(&cancel_vals, 2);
    assert!((s[2] - 1.0).abs() < 1e-9, "got {}", s[2]);
    assert!((s[3] - 1.0).abs() < 1e-9, "got {}", s[3]);

    let bb = bollinger_bands(&cancel_vals, 2, 2.0);
    assert!(bb.lower[2] <= bb.middle[2] && bb.middle[2] <= bb.upper[2]);
    assert!((bb.middle[2] - 1.0).abs() < 1e-9);

    let tiny_rise = [1.0, 1.0 + 1e-14, 1.0 + 2e-14, 1.0 + 3e-14, 1.0 + 4e-14];
    let r = rsi(&tiny_rise, 2);
    assert!((r[4] - 100.0).abs() < 1e-9, "got {}", r[4]);
}
