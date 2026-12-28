//! Wave 4 regression tests for `krui-charts` audit blockers.

#![forbid(unsafe_code)]

use krui_charts::{
    AggFn, AxisId, BandColumns, BarMode, BarStyle, ChartController, ChartDataset, ChartOrientation,
    ChartPaneSpec, ChartSpec, ChartTheme, Domain, LineStyle, NormalizeMode, OhlcColumns, PaneId,
    PivotCell, PivotChartController, PivotSpec, PivotTable, PixelRange, PointMarker, RadarData,
    RadarStyle, Scale, ScaleKind, SeriesData, SeriesSpec, SeriesStyle, StrokeColor, VisibilityMode,
    XyColumns, YAxisSpec, compute_chart_layout,
};
use krui_style::Color;
use krui_ui_types::{CanvasCommand, CanvasGradient, CanvasStrokePaint, Size};

#[test]
fn normalized_pivot_percent_uses_linear_scale_with_percent_suffix() {
    let mut table = PivotTable::new(&["Region", "Category", "Revenue"]);
    for (r, c, v) in [("APAC", "SaaS", 25.0), ("APAC", "HW", 75.0)] {
        table.push_row(vec![
            PivotCell::Text(r.to_string()),
            PivotCell::Text(c.to_string()),
            PivotCell::Number(v),
        ]);
    }
    let spec = PivotSpec {
        row_dims: vec!["Region".to_string()],
        col_dim: Some("Category".to_string()),
        value_field: "Revenue".to_string(),
        agg: AggFn::Sum,
        normalize: NormalizeMode::PercentOfRow,
        ..PivotSpec::default()
    };
    let pivot = PivotChartController::new(table, spec, ChartTheme::dark());
    let chart_spec = pivot.chart.spec.get_untracked();
    let ax = &chart_spec.panes[0].y_axes[0];
    assert_eq!(ax.scale_kind, ScaleKind::Linear);
    assert_eq!(ax.value_suffix, "%");
    let px = Scale::from_kind(
        ax.scale_kind,
        Domain::normalized(0.0, 100.0),
        ax.percent_anchor,
    )
    .to_px(
        25.0,
        PixelRange {
            start: 0.0,
            end: 100.0,
        },
    );
    assert!((px - 25.0).abs() < 1e-3, "expected 25.0px, got {px}");
}

#[test]
fn empty_second_radar_series_does_not_panic() {
    let mut ds = ChartDataset::new();
    let r1 = ds.push_series(SeriesData::Radar(RadarData::new(
        vec!["A".into(), "B".into(), "C".into()],
        vec![10.0, 20.0, 30.0],
        Some(40.0),
    )));
    let r2 = ds.push_series(SeriesData::Radar(RadarData::new(
        Vec::new(),
        Vec::new(),
        None,
    )));
    let make_spec = |id, idx| SeriesSpec {
        id,
        name: format!("R{idx}"),
        pane: PaneId::new(0),
        y_axis: AxisId::new(0),
        visibility: VisibilityMode::Visible,
        palette_index: idx,
        style: SeriesStyle::Radar(RadarStyle {
            color: StrokeColor::ThemePalette(idx),
            width: 2.0,
            fill_alpha: 0.25,
            marker: PointMarker::default(),
        }),
    };
    let spec = ChartSpec {
        series: vec![make_spec(r1, 0), make_spec(r2, 1)],
        ..ChartSpec::default()
    };
    let ctrl = ChartController::new(spec, ds, ChartTheme::dark());
    let cmds = ctrl
        .render_data_for_test(Size::new(400.0, 400.0))
        .into_commands();
    assert!(!cmds.is_empty());
}

#[test]
fn stacked_bar_domain_covers_bucket_sums() {
    let mut ds = ChartDataset::new();
    let s1 = ds.push_series(SeriesData::Xy(XyColumns::new(
        vec![0.0, 1.0],
        vec![40.0, 20.0],
    )));
    let s2 = ds.push_series(SeriesData::Xy(XyColumns::new(
        vec![-0.0, 1.0],
        vec![50.0, 30.0],
    )));
    let bar_spec = |id, idx| SeriesSpec {
        id,
        name: format!("S{idx}"),
        pane: PaneId::new(0),
        y_axis: AxisId::new(0),
        visibility: VisibilityMode::Visible,
        palette_index: idx,
        style: SeriesStyle::Bar(BarStyle {
            mode: BarMode::Stacked,
            stack_group: 0,
            ..BarStyle::default()
        }),
    };
    let spec = ChartSpec {
        panes: vec![ChartPaneSpec {
            id: PaneId::new(0),
            title: String::new(),
            weight: 1.0,
            y_axes: vec![YAxisSpec::default()],
        }],
        series: vec![bar_spec(s1, 0), bar_spec(s2, 1)],
        ..ChartSpec::default()
    };
    let layout = compute_chart_layout(
        &spec,
        &ds,
        Domain::normalized(0.0, 1.0),
        Size::new(400.0, 300.0),
        &ChartTheme::dark(),
    );
    let y_max = layout.panes[0].axes[0].domain.max();
    assert!(
        y_max >= 90.0,
        "expected stacked domain max >= 90.0 (40 + 50), got {y_max}"
    );
}

#[test]
fn horizontal_threshold_stroke_uses_horizontal_gradient() {
    let mut ds = ChartDataset::new();
    let sid = ds.push_series(SeriesData::Xy(XyColumns::new(
        vec![0.0, 1.0, 2.0],
        vec![10.0, 50.0, 20.0],
    )));
    let spec = ChartSpec {
        orientation: ChartOrientation::Horizontal,
        series: vec![SeriesSpec {
            id: sid,
            name: "T".into(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Line(LineStyle {
                color: StrokeColor::Threshold {
                    baseline: 30.0,
                    above: Color::rgb(0, 200, 100),
                    below: Color::rgb(220, 60, 60),
                },
                ..LineStyle::default()
            }),
        }],
        ..ChartSpec::default()
    };
    let ctrl = ChartController::new(spec, ds, ChartTheme::dark());
    let cmds = ctrl
        .render_data_for_test(Size::new(400.0, 300.0))
        .into_commands();
    let has_horiz_grad = cmds.iter().any(|c| match c {
        CanvasCommand::StrokePolyline {
            paint: CanvasStrokePaint::Gradient(CanvasGradient::Linear { x0, y0, x1, y1, .. }),
            ..
        } => (y1 - y0).abs() < 1e-3 && (x1 - x0).abs() > 10.0,
        _ => false,
    });
    assert!(
        has_horiz_grad,
        "expected horizontal linear gradient for Threshold stroke"
    );
}

#[test]
fn column_sorted_finite_flags_update_across_mutations() {
    let mut xy = XyColumns::new(vec![1.0, 2.0], vec![10.0, 20.0]);
    assert!(xy.is_x_sorted_finite());
    xy.append(0.5, 5.0);
    assert!(!xy.is_x_sorted_finite());
    xy.retain_latest(1);
    assert!(xy.is_x_sorted_finite());
    xy.append(f64::NAN, 1.0);
    assert!(!xy.is_x_sorted_finite());

    let mut ohlc = OhlcColumns::new(
        vec![1.0, 2.0],
        vec![1.0, 2.0],
        vec![2.0, 3.0],
        vec![0.5, 1.5],
        vec![1.5, 2.5],
        vec![10.0, 20.0],
    );
    assert!(ohlc.is_time_sorted_finite());
    ohlc.append(1.5, [1.0, 2.0, 0.5, 1.5], 5.0);
    assert!(!ohlc.is_time_sorted_finite());
    ohlc.retain_latest(1);
    assert!(ohlc.is_time_sorted_finite());

    let mut band = BandColumns::new(vec![1.0, 2.0], vec![5.0, 6.0], vec![2.0, 3.0]);
    assert!(band.is_x_sorted_finite());
    band.append(0.0, 4.0, 1.0);
    assert!(!band.is_x_sorted_finite());
    band.retain_latest(1);
    assert!(band.is_x_sorted_finite());
}

#[test]
fn charts_data_constructors_validate_and_sanitize_invariants() {
    use krui_charts::{Bar3dData, HeatmapGrid, Scatter3dData, Surface3dData};

    assert!(HeatmapGrid::try_new(2, 3, vec![], vec![], vec![1.0; 5]).is_err());
    let hm = HeatmapGrid::new(2, 3, vec![], vec![], vec![1.0; 5]);
    assert_eq!((hm.rows(), hm.cols(), hm.values().len()), (1, 3, 3));
    assert_eq!(hm.get(0, 2), Some(1.0));
    assert_eq!(hm.get(1, 0), None);

    assert!(RadarData::try_new(vec!["A".into()], vec![1.0, 2.0], None).is_err());
    assert!(RadarData::try_new(vec!["A".into()], vec![1.0], Some(f64::NAN)).is_err());
    let rd = RadarData::new(vec!["A".into()], vec![1.0, 2.0], Some(-5.0));
    assert_eq!((rd.len(), rd.max_value()), (1, None));

    assert!(Surface3dData::try_new(2, 2, vec![], vec![], vec![1.0; 3]).is_err());
    let s3 = Surface3dData::new(2, 3, vec![], vec![], vec![1.0; 5]);
    assert_eq!((s3.nx(), s3.nz(), s3.y_values().len()), (2, 2, 4));

    assert!(Bar3dData::try_new(2, 2, vec![], vec![], vec![1.0; 5]).is_err());
    let b3 = Bar3dData::new(2, 2, vec![], vec![], vec![1.0; 5]);
    assert_eq!((b3.rows(), b3.cols(), b3.values().len()), (2, 2, 4));

    assert!(Scatter3dData::try_new(vec![1.0], vec![1.0, 2.0], vec![1.0], vec![]).is_err());
    let sc = Scatter3dData::new(vec![1.0, 2.0], vec![3.0], vec![4.0, 5.0], vec![]);
    assert_eq!(sc.len(), 1);
}

#[test]
fn default_columns_stay_sorted_finite_when_appending() {
    let mut xy = XyColumns::default();
    xy.append(1.0, 10.0);
    xy.append(2.0, 20.0);
    assert!(xy.is_x_sorted_finite());

    let mut ohlc = OhlcColumns::default();
    ohlc.append(1.0, [1.0, 2.0, 0.5, 1.5], 50.0);
    ohlc.append(2.0, [1.5, 2.5, 1.0, 2.0], 60.0);
    assert!(ohlc.is_time_sorted_finite());

    let mut band = BandColumns::default();
    band.append(1.0, 5.0, 2.0);
    band.append(2.0, 6.0, 3.0);
    assert!(band.is_x_sorted_finite());
}

#[test]
fn non_finite_ohlc_scale_domain_and_viewport_are_guarded() {
    use krui_charts::ViewportState;

    let mut ohlc = OhlcColumns::new(
        vec![0.0],
        vec![10.0],
        vec![12.0],
        vec![9.0],
        vec![11.0],
        vec![100.0],
    );
    ohlc.update_last(15.0, f64::NAN);
    assert_eq!(ohlc.volume(), &[100.0]);
    ohlc.update_last(f64::NAN, 25.0);
    assert_eq!(ohlc.close(), &[15.0]);
    assert_eq!(ohlc.volume(), &[100.0]);

    let log = Scale::from_kind(ScaleKind::Log, Domain::normalized(1.0, 100.0), 1.0);
    let rng = PixelRange {
        start: 0.0,
        end: 100.0,
    };
    assert!(log.to_px(f64::NAN, rng).is_nan());
    assert!(Domain::normalized(-1e308, 1e308).span().is_finite());

    let mut vp = ViewportState::default();
    vp.sync_full_domain(Domain::normalized(0.0, 100.0));
    let saved = vp.x_domain;
    vp.zoom_at_anchor(f32::NAN, 0.5);
    vp.zoom_at_anchor(0.5, f64::NAN);
    vp.pan_by_data(f64::NAN);
    vp.set_window_edges(f64::NAN, 50.0);
    assert_eq!(vp.x_domain, saved);
}

#[test]
fn percent_scale_auto_domain_and_crosshair_badge_convert_from_anchor() {
    use krui_charts::{HoverHit, InteractionState};

    let mut ds = ChartDataset::new();
    let sid = ds.push_series(SeriesData::Xy(XyColumns::new(
        vec![0.0, 1.0, 2.0],
        vec![95.0, 100.0, 110.0],
    )));
    let spec = ChartSpec {
        panes: vec![ChartPaneSpec {
            id: PaneId::new(0),
            title: String::new(),
            weight: 1.0,
            y_axes: vec![YAxisSpec {
                scale_kind: ScaleKind::Percent,
                percent_anchor: 100.0,
                ..YAxisSpec::default()
            }],
        }],
        series: vec![SeriesSpec {
            id: sid,
            name: "Pct".into(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Line(LineStyle::default()),
        }],
        ..ChartSpec::default()
    };
    let layout = compute_chart_layout(
        &spec,
        &ds,
        Domain::normalized(0.0, 2.0),
        Size::new(400.0, 300.0),
        &ChartTheme::dark(),
    );
    let ax = &layout.panes[0].axes[0];
    let p_top = ax.scale.to_px(110.0, ax.y_range);
    let p_bot = ax.scale.to_px(95.0, ax.y_range);
    assert!(
        p_top >= layout.panes[0].plot.y
            && p_bot <= layout.panes[0].plot.y + layout.panes[0].plot.height
    );

    let mut ds_b = ChartDataset::new();
    let sb = ds_b.push_series(SeriesData::Xy(XyColumns::new(
        vec![0.0, 1.0],
        vec![70_000.0, 71_400.0],
    )));
    let mut sp_b = spec;
    sp_b.panes[0].y_axes[0].percent_anchor = 70_000.0;
    sp_b.series[0].id = sb;
    let ctrl = ChartController::new(sp_b, ds_b, ChartTheme::dark());
    let l2 = compute_chart_layout(
        &ctrl.spec.get_untracked(),
        &ctrl.dataset.get_untracked(),
        Domain::normalized(0.0, 1.0),
        Size::new(400.0, 300.0),
        &ChartTheme::dark(),
    );
    let cur_y = l2.panes[0].axes[0]
        .scale
        .to_px(71_400.0, l2.panes[0].axes[0].y_range);
    ctrl.interaction.set(InteractionState {
        cursor_px: Some([l2.panes[0].plot.x + 20.0, cur_y]),
        active_hit: Some(HoverHit {
            pane: PaneId::new(0),
            series: sb,
            index: 1,
            x_value: 1.0,
            y_value: 71_400.0,
            anchor_px: [l2.panes[0].plot.x + 20.0, cur_y],
        }),
    });
    let cmds = ctrl
        .render_overlay_for_test(Size::new(400.0, 300.0))
        .into_commands();
    let has_plus_2 = cmds
        .iter()
        .any(|c| matches!(c, CanvasCommand::DrawText { text, .. } if text == "+2.0%"));
    assert!(has_plus_2, "expected +2.0% badge, got {cmds:?}");
}

#[test]
fn stacked_100_handles_negatives_and_separates_y_axes() {
    use krui_charts::{PivotChartView, PivotResult};

    let mut ds = ChartDataset::new();
    let s1 = ds.push_series(SeriesData::Xy(XyColumns::new(vec![0.0], vec![-50.0])));
    let s2 = ds.push_series(SeriesData::Xy(XyColumns::new(vec![0.0], vec![50.0])));
    let bar = |id, y_axis, idx| SeriesSpec {
        id,
        name: format!("B{idx}"),
        pane: PaneId::new(0),
        y_axis: AxisId::new(y_axis),
        visibility: VisibilityMode::Visible,
        palette_index: idx,
        style: SeriesStyle::Bar(BarStyle {
            mode: BarMode::Stacked100Pct,
            stack_group: 0,
            ..BarStyle::default()
        }),
    };
    let spec = ChartSpec {
        panes: vec![ChartPaneSpec {
            id: PaneId::new(0),
            title: String::new(),
            weight: 1.0,
            y_axes: vec![YAxisSpec::default()],
        }],
        series: vec![bar(s1, 0, 0), bar(s2, 0, 1)],
        ..ChartSpec::default()
    };
    let l = compute_chart_layout(
        &spec,
        &ds,
        Domain::normalized(0.0, 0.0),
        Size::new(400.0, 300.0),
        &ChartTheme::dark(),
    );
    let d = l.panes[0].axes[0].domain;
    assert!(
        d.min() <= -49.0 && d.max() >= 49.0,
        "got [{}, {}]",
        d.min(),
        d.max()
    );
    let pv = PivotResult {
        row_labels: vec!["R".into()],
        col_labels: vec!["C".into()],
        cells: vec![vec![10.0]],
        grand_total: 10.0,
    };
    let (ps, _) = pv.to_chart_model(PivotChartView::Stacked100Bar, "S100", false);
    assert_eq!(ps.panes[0].y_axes[0].value_suffix, "%");
}

#[test]
fn stacked_bars_on_different_y_axes_do_not_collide() {
    let bar = |id, y_axis, idx| SeriesSpec {
        id,
        name: format!("B{idx}"),
        pane: PaneId::new(0),
        y_axis: AxisId::new(y_axis),
        visibility: VisibilityMode::Visible,
        palette_index: idx,
        style: SeriesStyle::Bar(BarStyle {
            mode: BarMode::Stacked,
            stack_group: 0,
            ..BarStyle::default()
        }),
    };
    let mut ds2 = ChartDataset::new();
    let a = ds2.push_series(SeriesData::Xy(XyColumns::new(vec![0.0], vec![20.0])));
    let b = ds2.push_series(SeriesData::Xy(XyColumns::new(vec![0.0], vec![40.0])));
    let sp2 = ChartSpec {
        panes: vec![ChartPaneSpec {
            id: PaneId::new(0),
            title: String::new(),
            weight: 1.0,
            y_axes: vec![
                YAxisSpec {
                    id: AxisId::new(0),
                    ..YAxisSpec::default()
                },
                YAxisSpec {
                    id: AxisId::new(1),
                    ..YAxisSpec::default()
                },
            ],
        }],
        series: vec![bar(a, 0, 0), bar(b, 1, 1)],
        ..ChartSpec::default()
    };
    let ctrl = ChartController::new(sp2, ds2, ChartTheme::dark());
    let cmds = ctrl
        .render_data_for_test(Size::new(400.0, 300.0))
        .into_commands();
    let rect_ys: Vec<f32> = cmds
        .iter()
        .filter_map(|c| match c {
            CanvasCommand::FillRectsBatch { rects } => Some(rects.clone()),
            _ => None,
        })
        .flatten()
        .filter(|r| r.w < 100.0 && r.h > 5.0)
        .map(|r| r.y)
        .collect();
    assert!(
        rect_ys.len() == 2 && (rect_ys[0] - rect_ys[1]).abs() < 2.0,
        "separate y_axis bars collided: {rect_ys:?}"
    );
}

#[test]
fn hollow_candle_outlines_render_after_opaque_body_fill() {
    use krui_charts::{CandleKind, CandleStyleConfig};

    let mut ds = ChartDataset::new();
    let sid = ds.push_series(SeriesData::Ohlc(OhlcColumns::new(
        vec![0.0, 1.0],
        vec![10.0, 12.0],
        vec![16.0, 18.0],
        vec![9.0, 11.0],
        vec![15.0, 17.0],
        vec![100.0, 120.0],
    )));
    let spec = ChartSpec {
        series: vec![SeriesSpec {
            id: sid,
            name: "C".into(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Candle(CandleStyleConfig {
                kind: CandleKind::Hollow,
                ..CandleStyleConfig::default()
            }),
        }],
        ..ChartSpec::default()
    };
    let ctrl = ChartController::new(spec, ds, ChartTheme::dark());
    let cmds = ctrl
        .render_data_for_test(Size::new(400.0, 300.0))
        .into_commands();
    let fill_pos = cmds
        .iter()
        .rposition(|c| matches!(c, CanvasCommand::FillRectsBatch { rects } if !rects.is_empty()))
        .expect("candle body fill");
    let stroke_after = cmds[fill_pos + 1..].iter().any(
        |c| matches!(c, CanvasCommand::StrokeSegmentsBatch { segments, .. } if segments.len() >= 8),
    );
    assert!(
        stroke_after,
        "hollow candle outline strokes must follow opaque body fills"
    );
}

#[test]
fn monotone_cubic_avoids_overshoot_and_hit_test_handles_unsorted_and_dup_x() {
    use krui_charts::CurveKind;

    let mut ds = ChartDataset::new();
    let sid = ds.push_series(SeriesData::Xy(XyColumns::new(
        vec![0.0, 1.0, 2.0, 3.0],
        vec![0.0, 0.01, 100.0, 100.0],
    )));
    let spec = ChartSpec {
        series: vec![SeriesSpec {
            id: sid,
            name: "M".into(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Line(LineStyle {
                curve: CurveKind::MonotoneCubic,
                ..LineStyle::default()
            }),
        }],
        ..ChartSpec::default()
    };
    let layout = compute_chart_layout(
        &spec,
        &ds,
        Domain::normalized(0.0, 3.0),
        Size::new(400.0, 300.0),
        &ChartTheme::dark(),
    );
    let y0 = layout.panes[0].axes[0]
        .scale
        .to_px(0.0, layout.panes[0].axes[0].y_range);
    let ctrl = ChartController::new(spec, ds, ChartTheme::dark());
    let cmds = ctrl
        .render_data_for_test(Size::new(400.0, 300.0))
        .into_commands();
    let poly = cmds
        .iter()
        .find_map(|c| match c {
            CanvasCommand::StrokePolyline { points, .. } if points.len() > 4 => Some(points),
            _ => None,
        })
        .expect("monotone polyline");
    assert!(
        poly.iter().all(|p| p[1] <= y0 + 0.5),
        "monotone cubic overshot below y=0 (max_y={}, y0={y0})",
        poly.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max)
    );
}

#[test]
fn hit_test_handles_unsorted_nan_and_duplicate_x_points() {
    use krui_charts::{TooltipTrigger, hit_test_chart, nearest_sorted_index};

    assert_eq!(
        nearest_sorted_index(&[10.0, f64::NAN, 2.0, 5.0], 2.1),
        Some(2)
    );
    assert_eq!(nearest_sorted_index(&[1.0, 2.0], f64::NAN), None);

    let mut dup_ds = ChartDataset::new();
    let ds_id = dup_ds.push_series(SeriesData::Xy(XyColumns::new(
        vec![5.0, 5.0],
        vec![10.0, 90.0],
    )));
    let dup_spec = ChartSpec {
        tooltip_trigger: TooltipTrigger::NearestPoint,
        series: vec![SeriesSpec {
            id: ds_id,
            name: "S".into(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Line(LineStyle::default()),
        }],
        ..ChartSpec::default()
    };
    let dl = compute_chart_layout(
        &dup_spec,
        &dup_ds,
        Domain::normalized(0.0, 10.0),
        Size::new(400.0, 300.0),
        &ChartTheme::dark(),
    );
    let px = dl.x_scale.to_px(5.0, dl.x_range);
    let py_top = dl.panes[0].axes[0]
        .scale
        .to_px(90.0, dl.panes[0].axes[0].y_range);
    let hit =
        hit_test_chart(&dup_spec, &dup_ds, &dl, [px, py_top], &ChartTheme::dark()).expect("2d hit");
    assert_eq!(hit.index, 1);
}

#[test]
fn horizontal_curve_negative_area_dashed_grid_and_3d_nan_safety() {
    use krui_charts::{
        AreaStyle, Chart3dController, Chart3dDataset, Chart3dKind, Chart3dSpec, CurveKind,
        Surface3dData,
    };

    let mut ds = ChartDataset::new();
    let sid = ds.push_series(SeriesData::Xy(XyColumns::new(
        vec![0.0, 1.0, 2.0],
        vec![-10.0, -40.0, -20.0],
    )));
    let spec = ChartSpec {
        orientation: ChartOrientation::Horizontal,
        series: vec![SeriesSpec {
            id: sid,
            name: "H".into(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Area(AreaStyle {
                curve: CurveKind::StepAfter,
                ..AreaStyle::default()
            }),
        }],
        ..ChartSpec::default()
    };
    let ctrl = ChartController::new(spec, ds, ChartTheme::dark());
    let cmds = ctrl
        .render_data_for_test(Size::new(400.0, 300.0))
        .into_commands();
    let has_stepped = cmds
        .iter()
        .any(|c| matches!(c, CanvasCommand::StrokePolyline { points, .. } if points.len() == 5));
    let has_neg_grad = cmds.iter().any(|c| matches!(c, CanvasCommand::FillGradient { gradient: CanvasGradient::Linear { x0, x1, .. }, .. } if (x1 - x0).abs() > 20.0));
    let has_dashed_grid = cmds
        .iter()
        .any(|c| matches!(c, CanvasCommand::StrokePolyline { dash, .. } if !dash.is_empty()));
    assert!(has_stepped && has_neg_grad && has_dashed_grid);

    let s3 = Surface3dData::new(
        3,
        3,
        vec!["0".into(); 3],
        vec!["0".into(); 3],
        vec![1.0, 2.0, 3.0, 2.0, f64::NAN, 4.0, 1.0, 3.0, 2.0],
    );
    let c3 = Chart3dController::new(
        Chart3dSpec {
            kind: Chart3dKind::Surface,
            ..Chart3dSpec::default()
        },
        Chart3dDataset::Surface(s3),
        ChartTheme::dark(),
    );
    assert!(
        !c3.render_data_for_test(Size::new(20.0, 20.0))
            .into_commands()
            .is_empty()
    );
    assert!(!c3.tick_orbit(f32::NAN));
    assert!(c3.camera.get_untracked().yaw_deg.is_finite());
}
