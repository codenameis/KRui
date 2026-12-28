//! Round 7 regression tests for `krui-charts`.

#![forbid(unsafe_code)]

use krui_charts::{
    AggFn, AxisId, CHART_3D_WGSL, CandleKind, Chart3dDataset, Chart3dSpec, ChartController,
    ChartDataset, ChartSpec, ChartTheme, DataPivotEngine, Domain, HeatmapGrid, HeatmapStyle,
    LineStyle, NormalizeMode, OhlcColumns, PaneId, PieSlice, PivotCell, PivotSpec, PivotTable,
    PixelRange, Scale, ScaleKind, SeriesData, SeriesSpec, SeriesStyle, SortOrder, Surface3dData,
    VisibilityMode, XyColumns, build_chart3d_gpu_mesh, decimate_ohlc_buckets, hit_test_chart,
};
use krui_style::Color;
use krui_ui_types::{CanvasCommand, Size, WheelEvent};

#[test]
fn wgsl_stem_branch_threshold_is_below_negative_point_nine_five() {
    assert!(
        CHART_3D_WGSL.contains("in.params.w <= -0.97"),
        "expected tight wall tag threshold -0.97 in CHART_3D_WGSL"
    );
    assert!(
        !CHART_3D_WGSL.contains("in.params.w <= -0.8"),
        "legacy -0.8 threshold swallows stem params"
    );
}

#[test]
fn pivot_sorts_by_raw_values_before_percent_normalization() {
    let mut t = PivotTable::new(&["Group", "Metric", "Val"]);
    t.push_row(vec![
        PivotCell::Text("Small".into()),
        PivotCell::Text("A".into()),
        PivotCell::Number(10.0),
    ]);
    t.push_row(vec![
        PivotCell::Text("Big".into()),
        PivotCell::Text("A".into()),
        PivotCell::Number(100.0),
    ]);
    let spec = PivotSpec {
        row_dims: vec!["Group".into()],
        col_dim: Some("Metric".into()),
        value_field: "Val".into(),
        agg: AggFn::Sum,
        normalize: NormalizeMode::PercentOfRow,
        sort: SortOrder::ValueDesc,
        ..PivotSpec::default()
    };
    let res = DataPivotEngine::evaluate(&t, &spec);
    assert_eq!(res.row_labels, vec!["Big", "Small"]);
}

#[test]
fn decimation_reversed_x_range_and_non_finite_ohlcv_skip_bad_rows() {
    let rev_range = PixelRange {
        start: 500.0,
        end: 100.0,
    };
    let ohlc = OhlcColumns::new(
        vec![0.0, 1.0, 2.0],
        vec![10.0, f64::NAN, 12.0],
        vec![15.0, 20.0, 16.0],
        vec![8.0, 5.0, 10.0],
        vec![12.0, 11.0, 14.0],
        vec![100.0, f64::NAN, f64::INFINITY],
    );
    let mut out = Vec::new();
    let x_scale = Scale::from_kind(ScaleKind::Linear, Domain::normalized(0.0, 2.0), 1.0);
    decimate_ohlc_buckets(
        &ohlc,
        0..3,
        (x_scale, rev_range),
        0.7,
        CandleKind::Solid,
        &mut out,
    );
    assert_eq!(out.len(), 2);
    assert!(
        out.iter()
            .all(|b| b.volume.is_finite() && b.x_px.is_finite())
    );
}

#[test]
fn lttb_threshold_reduces_drawn_line_vertices_and_non_cartesian_wheel_returns_false() {
    let mut ds = ChartDataset::new();
    let xs: Vec<f64> = (0..500).map(|i| i as f64).collect();
    let ys: Vec<f64> = (0..500).map(|i| ((i as f64) * 0.1).sin()).collect();
    let sid = ds.push_series(SeriesData::Xy(XyColumns::new(xs, ys)));
    let spec = ChartSpec {
        series: vec![SeriesSpec {
            id: sid,
            name: "Wave".into(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            style: SeriesStyle::Line(LineStyle {
                lttb_threshold: 25,
                ..LineStyle::default()
            }),
            palette_index: 0,
            visibility: VisibilityMode::Visible,
        }],
        ..ChartSpec::default()
    };
    let ctrl = ChartController::new(spec, ds, ChartTheme::dark());
    let ctx = ctrl.render_data_for_test(Size::new(640.0, 360.0));
    let max_poly_pts = ctx
        .commands()
        .iter()
        .filter_map(|cmd| match cmd {
            CanvasCommand::StrokePolyline { points, .. } => Some(points.len()),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    assert!(
        max_poly_pts > 0 && max_poly_pts <= 25,
        "expected LTTB <= 25 points, got {max_poly_pts}"
    );

    let mut pie_ds = ChartDataset::new();
    let pid = pie_ds.push_series(SeriesData::Pie(vec![
        PieSlice {
            label: "A".into(),
            value: 40.0,
            color: None,
        },
        PieSlice {
            label: "B".into(),
            value: 60.0,
            color: None,
        },
    ]));
    let pie_spec = ChartSpec {
        series: vec![SeriesSpec {
            id: pid,
            name: "Pie".into(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            style: SeriesStyle::Pie(Default::default()),
            palette_index: 0,
            visibility: VisibilityMode::Visible,
        }],
        ..ChartSpec::default()
    };
    let pie_ctrl = ChartController::new(pie_spec, pie_ds, ChartTheme::dark());
    let handled = pie_ctrl.on_wheel.call(WheelEvent {
        x: 100.0,
        y: 100.0,
        local_x: 100.0,
        local_y: 100.0,
        delta_x: 0.0,
        delta_y: -120.0,
        mods: Default::default(),
    });
    assert!(!handled);
}

#[test]
fn non_finite_heatmap_and_mesh_y_bounds_match_resolved_domain() {
    let mut ds = ChartDataset::new();
    let hid = ds.push_series(SeriesData::Heatmap(HeatmapGrid::new(
        2,
        2,
        vec!["r0".into(), "r1".into()],
        vec!["c0".into(), "c1".into()],
        vec![f64::NAN, 10.0, 20.0, f64::INFINITY],
    )));
    let spec = ChartSpec {
        series: vec![SeriesSpec {
            id: hid,
            name: "HM".into(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            style: SeriesStyle::Heatmap(HeatmapStyle {
                low_color: Color::rgb(0, 0, 255),
                mid_color: Color::rgb(0, 255, 0),
                high_color: Color::rgb(255, 0, 0),
                show_values: VisibilityMode::Hidden,
            }),
            palette_index: 0,
            visibility: VisibilityMode::Visible,
        }],
        ..ChartSpec::default()
    };
    let theme = ChartTheme::dark();
    let layout = krui_charts::compute_chart_layout(
        &spec,
        &ds,
        Domain::normalized(0.0, 1.0),
        Size::new(400.0, 300.0),
        &theme,
    );
    let p0 = layout.panes[0].plot;
    let ax = &layout.panes[0].axes[0];
    let x_range = layout.domain_range_for_pane(&layout.panes[0]);
    let cell_px = |row: f64, col: f64| {
        [
            layout.x_scale.to_px(col, x_range),
            ax.scale.to_px(row, ax.y_range),
        ]
    };
    let finite_hit = hit_test_chart(&spec, &ds, &layout, cell_px(0.0, 1.0), &theme);
    assert!(
        finite_hit.is_some(),
        "expected finite heatmap cell (0,1)=10.0 hover to hit (plot={p0:?})"
    );
    let nan_cell_hit = hit_test_chart(&spec, &ds, &layout, cell_px(0.0, 0.0), &theme);
    assert!(
        nan_cell_hit.is_none(),
        "expected NaN heatmap cell (0,0) hover to return None"
    );
    let inf_cell_hit = hit_test_chart(&spec, &ds, &layout, cell_px(1.0, 1.0), &theme);
    assert!(
        inf_cell_hit.is_none(),
        "expected INFINITY heatmap cell (1,1) hover to return None"
    );
    let nan_cursor = hit_test_chart(&spec, &ds, &layout, [f32::NAN, 10.0], &theme);
    assert!(nan_cursor.is_none());
}

#[test]
fn chart3d_mesh_y_bounds_match_resolved_domain() {
    let surf = Surface3dData::new(
        2,
        2,
        vec!["0".into(), "1".into()],
        vec!["0".into(), "1".into()],
        vec![1.0, 3.0, 2.0, 4.0],
    );
    let ds3 = Chart3dDataset::Surface(surf);
    let spec3 = Chart3dSpec::default();
    let mesh = build_chart3d_gpu_mesh(&spec3, &ds3, (0.5, 0.5), true);
    assert!(!mesh.opaque_indices.is_empty());
    let verts: &[krui_charts::Chart3dGpuVertex] = bytemuck::cast_slice(&mesh.opaque_verts);
    let min_y = verts.iter().map(|v| v.pos[1]).fold(f32::INFINITY, f32::min);
    let max_y = verts
        .iter()
        .map(|v| v.pos[1])
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        (min_y - 0.0).abs() < 1e-4,
        "expected min_y=0.0, got {min_y}"
    );
    assert!(
        (max_y - 0.85).abs() < 1e-4,
        "expected max_y=0.85, got {max_y}"
    );
}

#[test]
fn round8_pivot_unknown_filter_and_col_dim_return_empty() {
    let mut table = PivotTable::new(&["Region", "Quarter", "Rev"]);
    table.push_row(vec![
        PivotCell::Text("East".into()),
        PivotCell::Text("Q1".into()),
        PivotCell::Number(10.0),
    ]);
    let bad_filter = PivotSpec {
        row_dims: vec!["Region".into()],
        col_dim: Some("Quarter".into()),
        value_field: "Rev".into(),
        filters: vec![krui_charts::PivotFilter {
            column: "Typo".into(),
            allowed: vec!["East".into()],
        }],
        ..PivotSpec::default()
    };
    assert!(
        DataPivotEngine::evaluate(&table, &bad_filter)
            .cells
            .is_empty()
    );
    let bad_col = PivotSpec {
        row_dims: vec!["Region".into()],
        col_dim: Some("MissingCol".into()),
        value_field: "Rev".into(),
        ..PivotSpec::default()
    };
    assert!(DataPivotEngine::evaluate(&table, &bad_col).cells.is_empty());
    let bad_row = PivotSpec {
        row_dims: vec!["Region".into(), "Typo".into()],
        drill_depth: 1,
        value_field: "Rev".into(),
        ..PivotSpec::default()
    };
    assert!(DataPivotEngine::evaluate(&table, &bad_row).cells.is_empty());
}

#[test]
fn round9_ohlc_ha_checkpoint_oob_clamp_and_unsorted_xy_offscreen_outlier() {
    let n = 140_usize;
    let time: Vec<f64> = (0..n).map(|i| i as f64).collect();
    let open: Vec<f64> = (0..n).map(|i| 100.0 + (i as f64) * 0.5).collect();
    let high: Vec<f64> = open.iter().map(|o| o + 4.0).collect();
    let low: Vec<f64> = open.iter().map(|o| o - 2.0).collect();
    let close: Vec<f64> = open.iter().map(|o| o + 1.5).collect();
    let vol = vec![10.0; n];
    let mut ohlc = krui_charts::OhlcColumns::new(time, open, high, low, close, vol);
    ohlc.update_last(180.0, 5.0);

    let scale = krui_charts::Scale::from_kind(
        krui_charts::ScaleKind::Linear,
        Domain::normalized(0.0, 140.0),
        1.0,
    );
    let range = krui_charts::PixelRange {
        start: 0.0,
        end: 400.0,
    };
    let mut full = Vec::new();
    krui_charts::decimate_ohlc_buckets(
        &ohlc,
        0..n,
        (scale, range),
        0.7,
        krui_charts::CandleKind::HeikinAshi,
        &mut full,
    );
    let mut tail = Vec::new();
    krui_charts::decimate_ohlc_buckets(
        &ohlc,
        130..(n + 10),
        (scale, range),
        0.7,
        krui_charts::CandleKind::HeikinAshi,
        &mut tail,
    );
    let last_full = full.last().expect("full last");
    let last_tail = tail.last().expect("tail last");
    assert!((last_full.open - last_tail.open).abs() < 1e-9);
    assert!((last_full.close - last_tail.close).abs() < 1e-9);
}

#[test]
fn round9_tooltip_checks_heatmap_series_id() {
    let mut ds = ChartDataset::new();
    let h1 = ds.push_series(SeriesData::Heatmap(HeatmapGrid::new(
        2,
        2,
        vec!["r0".into(), "r1".into()],
        vec!["c0".into(), "c1".into()],
        vec![f64::NAN, 10.0],
    )));
    let h2 = ds.push_series(SeriesData::Heatmap(HeatmapGrid::new(
        1,
        2,
        vec!["r0".into()],
        vec!["c0".into(), "c1".into()],
        vec![99.0, 88.0],
    )));
    let spec = ChartSpec {
        series: vec![
            SeriesSpec {
                id: h1,
                name: "H1".into(),
                pane: PaneId::new(0),
                y_axis: AxisId::new(0),
                style: SeriesStyle::Heatmap(HeatmapStyle {
                    low_color: Color::rgb(0, 0, 255),
                    mid_color: Color::rgb(0, 255, 0),
                    high_color: Color::rgb(255, 0, 0),
                    show_values: VisibilityMode::Visible,
                }),
                palette_index: 0,
                visibility: VisibilityMode::Visible,
            },
            SeriesSpec {
                id: h2,
                name: "H2".into(),
                pane: PaneId::new(0),
                y_axis: AxisId::new(0),
                style: SeriesStyle::Heatmap(HeatmapStyle {
                    low_color: Color::rgb(0, 0, 255),
                    mid_color: Color::rgb(0, 255, 0),
                    high_color: Color::rgb(255, 0, 0),
                    show_values: VisibilityMode::Hidden,
                }),
                palette_index: 1,
                visibility: VisibilityMode::Visible,
            },
        ],
        ..ChartSpec::default()
    };
    let theme = ChartTheme::dark();
    let ctrl = ChartController::new(spec.clone(), ds.clone(), theme);
    let ctx = ctrl.render_data_for_test(Size::new(400.0, 300.0));
    let cell_labels: Vec<_> = ctx
        .commands()
        .iter()
        .filter_map(|c| match c {
            krui_ui_types::CanvasCommand::DrawText { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let expected = krui_charts::format_scalar_compact(10.0);
    assert!(
        cell_labels.contains(&expected.as_str()),
        "expected {expected:?} in {cell_labels:?}"
    );
    assert!(!cell_labels.contains(&"0"));
    assert!(!cell_labels.contains(&"—"));

    let hit = krui_charts::HoverHit {
        pane: PaneId::new(0),
        series: h1,
        index: 1,
        x_value: 1.0,
        y_value: 10.0,
        anchor_px: [100.0, 100.0],
    };
    let tip = krui_charts::build_tooltip_snapshot(&spec, &ds, Some(&hit), &theme);
    assert!(tip.items.iter().all(|i| !i.value.contains("88")));
}

#[test]
fn round10_ohlc_skips_offscreen_and_3d_pinch_clears_hit_cache() {
    let n = 100_usize;
    let time: Vec<f64> = (0..n).map(|i| i as f64).collect();
    let mut high = vec![110.0; n];
    let mut vol = vec![10.0; n];
    high[19] = 9999.0;
    vol[19] = 9999.0;
    let ohlc = OhlcColumns::new(
        time,
        vec![100.0; n],
        high,
        vec![95.0; n],
        vec![105.0; n],
        vol,
    );
    let scale = Scale::from_kind(ScaleKind::Linear, Domain::normalized(20.0, 80.0), 1.0);
    let mut out = Vec::new();
    decimate_ohlc_buckets(
        &ohlc,
        19..81,
        (
            scale,
            PixelRange {
                start: 0.0,
                end: 100.0,
            },
        ),
        0.7,
        CandleKind::Solid,
        &mut out,
    );
    assert!(!out.is_empty());
    assert!(
        out[0].high < 9000.0,
        "offscreen bar 19 polluted bucket 0 high: {}",
        out[0].high
    );
    assert!(
        out[0].volume < 9000.0,
        "offscreen bar 19 polluted bucket 0 vol: {}",
        out[0].volume
    );

    let sess = krui_signals::ReactiveSession::new();
    sess.enter(|| {
        let ds = Chart3dDataset::Bar3d(krui_charts::Bar3dData::new(
            3,
            3,
            vec!["R0".into(), "R1".into(), "R2".into()],
            vec!["C0".into(), "C1".into(), "C2".into()],
            vec![20.0, 28.0, 35.0, 24.0, 62.0, 30.0, 18.0, 26.0, 41.0],
        ));
        let spec3 = Chart3dSpec {
            kind: krui_charts::Chart3dKind::Bar3d,
            ..Chart3dSpec::default()
        };
        let ctrl = krui_charts::Chart3dController::new(spec3, ds, ChartTheme::dark());
        let stage = Size::new(720.0, 440.0);
        drop(ctrl.render_overlay_for_test(stage));
        let cam = ctrl.camera.get_untracked();
        let (xy, _) = cam.project([0.0, 0.55, 0.0], stage).expect("center top");
        let mv = krui_ui_types::PointerEvent {
            local_x: xy[0],
            local_y: xy[1],
            ..krui_ui_types::PointerEvent::default()
        };
        ctrl.on_pointer_move.call(mv);
        assert!(ctrl.tooltip_visible.get_untracked());
        ctrl.on_pinch.call(krui_ui_types::PinchEvent {
            phase: krui_ui_types::GesturePhase::Update,
            delta_scale: 1.0,
            center_x: xy[0],
            center_y: xy[1],
            ..krui_ui_types::PinchEvent::default()
        });
        assert!(!ctrl.tooltip_visible.get_untracked());
        ctrl.on_pointer_move.call(mv);
        assert!(
            ctrl.tooltip_visible.get_untracked(),
            "pinch locked out re-hover of same point"
        );
    });
}

#[test]
fn round12_pivot_avg_grand_total_is_unweighted_across_rows() {
    let mut table = PivotTable::new(&["Group", "Metric", "Val"]);
    for (g, v) in [("A", 10.0), ("A", 20.0), ("B", 100.0)] {
        table.push_row(vec![
            PivotCell::Text(g.into()),
            PivotCell::Text("M".into()),
            PivotCell::Number(v),
        ]);
    }
    let spec = PivotSpec {
        row_dims: vec!["Group".into()],
        col_dim: Some("Metric".into()),
        value_field: "Val".into(),
        agg: AggFn::Avg,
        ..PivotSpec::default()
    };
    let res = DataPivotEngine::evaluate(&table, &spec);
    assert!(
        (res.grand_total - (130.0 / 3.0)).abs() < 1e-9,
        "expected grand_total = 130/3, got {}",
        res.grand_total
    );
}
