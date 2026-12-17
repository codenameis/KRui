//! Isolation and lifecycle tests for `Chart2dControl`, `PivotChartControl`, and `Chart3dControl`.

#![forbid(unsafe_code)]

use krui_charts::{
    AggFn, AxisId, CameraPreset3d, Chart3dController, Chart3dDataset, Chart3dKind, Chart3dSpec,
    ChartDataset, ChartSpec, ChartTheme, ColorMap3d, LineStyle, PaneId, PivotCell, PivotChartView,
    PivotSpec, PivotTable, SeriesData, SeriesSpec, SeriesStyle, Surface3dData, VisibilityMode,
    XyColumns,
};
use krui_signals::{Callback, Signal};
use krui_ui::{
    Chart2dControl, Chart3dControl, ChartLiveTickBatch, PivotChartControl, PivotSummarySnapshot,
};

#[test]
fn chart_2d_pivot_and_3d_user_controls_sync_and_cleanup() {
    krui::reset_reactive_runtime();

    let (sp, ds, table, p_spec) = sample_2d_and_pivot();
    let spec_sig = Signal::new(sp);
    let ds_sig = Signal::new(ds);
    let theme_sig = Signal::new(ChartTheme::light());
    let live_sig: Signal<Option<ChartLiveTickBatch>> = Signal::new(None);
    let zoom_sig = Signal::new(0_u64);

    let p_spec_sig = Signal::new(p_spec);
    let summary_sig = Signal::new(PivotSummarySnapshot::default());

    let (sp3, ds3) = sample_3d_surface();
    let sp3_sig = Signal::new(sp3);
    let ds3_sig = Signal::new(ds3);
    let cam_sig = Signal::new((0_u64, CameraPreset3d::Isometric));
    let orbit_sig = Signal::new(false);
    let wave_sig = Signal::new(false);
    let mounted_3d: Signal<Option<Chart3dController>> = Signal::new(None);
    let show_3d = Signal::new(true);

    let mut tree = krui::ViewTree::new();
    tree.mount_with(move || {
        let on_sum = Callback::new(move |snap: PivotSummarySnapshot| summary_sig.set(snap));
        let on_3d = Callback::new(move |opt: Option<Chart3dController>| mounted_3d.set(opt));
        let zoom_opt = Some(zoom_sig.read_only());
        let live_opt = Some(live_sig.read_only());
        krui::krui! {
            <div style="display: flex; flex-direction: column; width: 640px; height: 1400px;">
                <Chart2dControl spec={spec_sig} dataset={ds_sig} theme={theme_sig} reset_zoom_seq={zoom_opt} live_append={live_opt} />
                <PivotChartControl table={table} spec={p_spec_sig} theme={theme_sig} on_summary={on_sum} />
                <if test={show_3d}>
                    <Chart3dControl spec={sp3_sig} dataset={ds3_sig} theme={theme_sig} camera_snap={cam_sig} auto_orbit={orbit_sig} live_wave={wave_sig} on_controller_mount={on_3d} />
                </if>
            </div>
        }
    });
    let _ = tree.build_paint_scene(640, 1400);

    assert!(summary_sig.with_untracked(|s| s.summary_label.contains("1×1")));
    p_spec_sig.update(|p| p.orientation = p.orientation.toggled());
    assert!(summary_sig.with_untracked(|s| s.axis_flipped));

    assert!(mounted_3d.with_untracked(Option::is_some));
    let ctrl_3d = mounted_3d
        .get_untracked()
        .expect("mounted Chart3dController");
    assert_eq!(ctrl_3d.y_bounds(), (1.0, 4.0));
    ds3_sig.set(Chart3dDataset::Surface(Surface3dData {
        nx: 2,
        nz: 2,
        x_labels: vec!["0".into(), "1".into()],
        z_labels: vec!["0".into(), "1".into()],
        y_values: vec![10.0, 20.0, 30.0, 40.0],
    }));
    assert_eq!(ctrl_3d.y_bounds(), (10.0, 40.0));

    show_3d.set(false);
    let _ = tree.build_paint_scene(640, 1400);
    assert!(mounted_3d.with_untracked(Option::is_none));
}

fn sample_2d_and_pivot() -> (ChartSpec, ChartDataset, PivotTable, PivotSpec) {
    let mut ds = ChartDataset::new();
    let sid = ds.push_series(SeriesData::Xy(XyColumns::new(
        vec![0.0, 1.0, 2.0],
        vec![10.0, 20.0, 15.0],
    )));
    let sp = ChartSpec {
        title: "Demo 2D".to_string(),
        series: vec![SeriesSpec {
            id: sid,
            name: "Alpha".to_string(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Line(LineStyle::default()),
        }],
        ..ChartSpec::default()
    };
    let mut table = PivotTable::new(&["Region", "Quarter", "Revenue"]);
    table.push_row(vec![
        PivotCell::Text("APAC".into()),
        PivotCell::Text("Q1".into()),
        PivotCell::Number(100.0),
    ]);
    let p_spec = PivotSpec {
        row_dims: vec!["Region".into()],
        col_dim: Some("Quarter".into()),
        value_field: "Revenue".into(),
        agg: AggFn::Sum,
        view: PivotChartView::GroupedBar,
        ..PivotSpec::default()
    };
    (sp, ds, table, p_spec)
}

fn sample_3d_surface() -> (Chart3dSpec, Chart3dDataset) {
    let spec = Chart3dSpec {
        title: "Surface".into(),
        kind: Chart3dKind::Surface,
        color_map: ColorMap3d::SciChart,
        wireframe: VisibilityMode::Hidden,
        contours: VisibilityMode::Visible,
        floor_projection: VisibilityMode::Visible,
        y_domain: None,
        x_title: "X".into(),
        y_title: "Y".into(),
        z_title: "Z".into(),
    };
    let ds = Chart3dDataset::Surface(Surface3dData {
        nx: 2,
        nz: 2,
        x_labels: vec!["0".into(), "1".into()],
        z_labels: vec!["0".into(), "1".into()],
        y_values: vec![1.0, 2.0, 3.0, 4.0],
    });
    (spec, ds)
}
