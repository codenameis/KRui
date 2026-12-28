//! Wave 3B regression tests for `ChartOrientation::Horizontal` multi-pane charts and SoA column invariants.

#![forbid(unsafe_code)]

use krui_charts::{
    AxisId, BandColumns, BandStyle, CandleStyleConfig, ChartController, ChartDataset,
    ChartOrientation, ChartPaneSpec, ChartSpec, ChartTheme, Domain, EventMarker, LineDash,
    LineStyle, MarkerShape, MarkerVisibility, OhlcColumns, PaneId, PointMarker, ReferenceLine,
    SeriesData, SeriesSpec, SeriesStyle, VisibilityMode, XyColumns, YAxisSpec,
    compute_chart_layout,
};
use krui_style::Color;
use krui_ui_types::{CanvasCommand, Size};

#[test]
fn column_constructors_enforce_equal_length_slices() {
    let xy = XyColumns::new(vec![1.0, 2.0, 3.0], vec![10.0]);
    assert_eq!(xy.len(), 1);
    assert_eq!(xy.x().len(), 1);
    assert_eq!(xy.y().len(), 1);

    let ohlc = OhlcColumns::new(
        vec![0.0, 1.0, 2.0],
        vec![1.0, 2.0],
        vec![2.0, 3.0, 4.0],
        vec![0.5, 1.5, 2.5],
        vec![1.5, 2.5, 3.5],
        vec![100.0, 200.0, 300.0],
    );
    assert_eq!(ohlc.len(), 2);
    assert_eq!(ohlc.time().len(), 2);
    assert_eq!(ohlc.close().len(), 2);

    let band = BandColumns::new(vec![0.0, 1.0, 2.0], vec![5.0, 6.0], vec![1.0]);
    assert_eq!(band.len(), 1);
    assert_eq!(band.x().len(), 1);
    assert_eq!(band.upper().len(), 1);
    assert_eq!(band.lower().len(), 1);
}

fn horizontal_series_specs(
    ohlc_id: krui_charts::SeriesId,
    band_id: krui_charts::SeriesId,
    line_id: krui_charts::SeriesId,
) -> Vec<SeriesSpec> {
    vec![
        SeriesSpec {
            id: ohlc_id,
            name: "C".into(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Candle(CandleStyleConfig::default()),
        },
        SeriesSpec {
            id: band_id,
            name: "B".into(),
            pane: PaneId::new(1),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 1,
            style: SeriesStyle::Band(BandStyle {
                fill: Color::rgba(0, 120, 255, 60),
                stroke: None,
                stroke_width: 0.0,
            }),
        },
        SeriesSpec {
            id: line_id,
            name: "L".into(),
            pane: PaneId::new(1),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 2,
            style: SeriesStyle::Line(LineStyle {
                marker: PointMarker {
                    shape: MarkerShape::Circle,
                    visibility: MarkerVisibility::ExtremaOnly,
                    ..PointMarker::default()
                },
                ..LineStyle::default()
            }),
        },
    ]
}

fn build_horizontal_fixture() -> (ChartSpec, ChartDataset) {
    let mut ds = ChartDataset::new();
    let ohlc_id = ds.push_series(SeriesData::Ohlc(OhlcColumns::new(
        vec![0.0, 1.0, 2.0],
        vec![10.0, 12.0, 11.0],
        vec![15.0, 18.0, 16.0],
        vec![8.0, 10.0, 9.0],
        vec![14.0, 11.0, 15.0],
        vec![100.0, 150.0, 120.0],
    )));
    let band_id = ds.push_series(SeriesData::Band(BandColumns::new(
        vec![0.0, 1.0, 2.0],
        vec![20.0, 25.0, 22.0],
        vec![5.0, 8.0, 6.0],
    )));
    let line_id = ds.push_series(SeriesData::Xy(XyColumns::new(
        vec![0.0, 1.0, 2.0, 3.0, 4.0],
        vec![10.0, 40.0, 15.0, 5.0, 20.0],
    )));
    let spec = ChartSpec {
        title: "Horiz".into(),
        orientation: ChartOrientation::Horizontal,
        panes: vec![
            ChartPaneSpec {
                id: PaneId::new(0),
                title: "P0".into(),
                weight: 1.0,
                y_axes: vec![YAxisSpec::default()],
            },
            ChartPaneSpec {
                id: PaneId::new(1),
                title: "P1".into(),
                weight: 1.0,
                y_axes: vec![YAxisSpec::default()],
            },
        ],
        series: horizontal_series_specs(ohlc_id, band_id, line_id),
        reference_lines: vec![ReferenceLine {
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            value: 12.0,
            label: "Ref".into(),
            color: Color::rgb(255, 160, 0),
            width: 1.0,
            dash: LineDash::Solid,
        }],
        event_markers: vec![EventMarker {
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            x: 1.0,
            y: 12.0,
            label: "EV".into(),
            shape: MarkerShape::Diamond,
            color: Color::rgb(0, 220, 120),
        }],
        ..ChartSpec::default()
    };
    (spec, ds)
}

#[test]
fn horizontal_multi_pane_chart_maps_candles_bands_extrema_ref_lines_and_zoom() {
    let (spec, ds) = build_horizontal_fixture();
    let theme = ChartTheme::dark();
    let layout = compute_chart_layout(
        &spec,
        &ds,
        Domain::normalized(0.0, 4.0),
        Size::new(640.0, 480.0),
        &theme,
    );
    let p1 = &layout.panes[1].plot;
    let frac = layout.domain_frac_at([p1.x + p1.width * 0.5, p1.y + p1.height * 0.5]);
    assert!(
        (frac - 0.5).abs() < 0.05,
        "pane 1 center domain frac must be ~0.5, got {frac}"
    );

    let ctrl = ChartController::new(spec, ds, theme);
    let cmds = ctrl
        .render_data_for_test(Size::new(640.0, 480.0))
        .into_commands();
    let has_horiz_wick = cmds.iter().any(|c| match c {
        CanvasCommand::StrokeSegmentsBatch { segments, .. } => segments
            .iter()
            .any(|s| (s.y1 - s.y2).abs() < 1e-3 && (s.x1 - s.x2).abs() > 5.0),
        _ => false,
    });
    assert!(has_horiz_wick, "expected horizontal candle wicks");

    let has_vert_ref = cmds.iter().any(|c| match c {
        CanvasCommand::StrokePolyline { points, .. } if points.len() == 2 => {
            (points[0][0] - points[1][0]).abs() < 1e-3 && (points[0][1] - points[1][1]).abs() > 20.0
        }
        _ => false,
    });
    assert!(has_vert_ref, "expected vertical reference line");

    let extrema_count: usize = cmds
        .iter()
        .filter_map(|c| match c {
            CanvasCommand::DrawMarkersBatch { markers, .. } => Some(markers.len()),
            _ => None,
        })
        .sum();
    assert!(
        extrema_count >= 2,
        "expected extrema + event markers in horizontal chart, got {extrema_count}"
    );
}
