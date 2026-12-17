//! Commercial Style, Donut/Radar, and BI Pivot dataset generators.

use super::chart_demo_data::next_unit;
use krui::charts::{
    AreaStyle, AxisId, ChartDataset, ChartSpec, ChartTheme, CurveKind, LineDash, LineStyle,
    MarkerFill, MarkerShape, MarkerVisibility, MinimapMode, PaneId, PieSlice, PieStyle, PivotCell,
    PivotTable, PointMarker, RadarData, RadarStyle, ReferenceLine, SeriesData, SeriesId,
    SeriesSpec, SeriesStyle, StrokeColor, TooltipMode, TooltipTrigger, VisibilityMode, XyColumns,
};

/// Builds Commercial Style showcase (`Threshold`, `Dashed`, `CurveKind`, `MarkerShape`, `TooltipMode`).
pub fn build_style_showcase_model(
    curve: CurveKind,
    marker_vis: MarkerVisibility,
    tooltip_mode: TooltipMode,
    baseline: f64,
    theme: &ChartTheme,
) -> (ChartSpec, ChartDataset) {
    let xs: Vec<f64> = (0..48).map(|i| i as f64).collect();
    let y_pnl: Vec<f64> = xs
        .iter()
        .map(|&x| (x * 0.28).sin() * 28.0 + (x * 0.11).cos() * 14.0 + 4.0)
        .collect();
    let y_target: Vec<f64> = xs
        .iter()
        .map(|&x| baseline + (x * 0.18).cos() * 6.0)
        .collect();
    let y_forecast: Vec<f64> = xs.iter().map(|&x| (x * 0.22).sin() * 18.0 - 6.0).collect();

    let mut ds = ChartDataset::new();
    let s0 = ds.push_series(SeriesData::Xy(XyColumns::new(xs.clone(), y_pnl)));
    let s1 = ds.push_series(SeriesData::Xy(XyColumns::new(xs.clone(), y_target)));
    let s2 = ds.push_series(SeriesData::Xy(XyColumns::new(xs, y_forecast)));
    let spec = ChartSpec {
        title: "Threshold Split · Dash · Curves · Adaptive Markers".to_string(),
        series: build_style_series((s0, s1, s2), curve, marker_vis, baseline, theme),
        reference_lines: vec![ReferenceLine {
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            value: baseline,
            label: format!("Threshold {baseline:.0}"),
            color: theme.financial.pivot,
            width: 1.3,
            dash: LineDash::Dotted,
        }],
        tooltip_trigger: TooltipTrigger::NearestPoint,
        tooltip_mode,
        minimap: MinimapMode::AutoWhenZoomed,
        ..ChartSpec::default()
    };
    (spec, ds)
}

fn build_style_series(
    (s0, s1, s2): (SeriesId, SeriesId, SeriesId),
    curve: CurveKind,
    marker_vis: MarkerVisibility,
    baseline: f64,
    theme: &ChartTheme,
) -> Vec<SeriesSpec> {
    vec![
        build_alpha_line_spec(s0, curve, marker_vis, baseline, theme),
        build_benchmark_line_spec(s1, curve, marker_vis),
        build_area_baseline_spec(s2, curve, marker_vis),
    ]
}

fn build_alpha_line_spec(
    id: SeriesId,
    curve: CurveKind,
    marker_vis: MarkerVisibility,
    baseline: f64,
    theme: &ChartTheme,
) -> SeriesSpec {
    SeriesSpec {
        id,
        name: "Net Alpha (Threshold)".to_string(),
        pane: PaneId::new(0),
        y_axis: AxisId::new(0),
        visibility: VisibilityMode::Visible,
        palette_index: 0,
        style: SeriesStyle::Line(LineStyle {
            color: StrokeColor::Threshold {
                baseline,
                above: theme.financial.bullish,
                below: theme.financial.bearish,
            },
            width: 2.6,
            curve,
            marker: PointMarker {
                shape: MarkerShape::Diamond,
                radius: 4.5,
                visibility: marker_vis,
                ..PointMarker::default()
            },
            ..LineStyle::default()
        }),
    }
}

fn build_benchmark_line_spec(
    id: SeriesId,
    curve: CurveKind,
    marker_vis: MarkerVisibility,
) -> SeriesSpec {
    SeriesSpec {
        id,
        name: "Target Benchmark (Dashed)".to_string(),
        pane: PaneId::new(0),
        y_axis: AxisId::new(0),
        visibility: VisibilityMode::Visible,
        palette_index: 2,
        style: SeriesStyle::Line(LineStyle {
            color: StrokeColor::ThemePalette(2),
            width: 1.8,
            dash: LineDash::Dashed,
            curve,
            marker: PointMarker {
                shape: MarkerShape::Ring,
                radius: 4.0,
                fill: MarkerFill::Hollow,
                visibility: marker_vis,
                ..PointMarker::default()
            },
            ..LineStyle::default()
        }),
    }
}

fn build_area_baseline_spec(
    id: SeriesId,
    curve: CurveKind,
    marker_vis: MarkerVisibility,
) -> SeriesSpec {
    SeriesSpec {
        id,
        name: "Area Baseline".to_string(),
        pane: PaneId::new(0),
        y_axis: AxisId::new(0),
        visibility: VisibilityMode::Visible,
        palette_index: 4,
        style: SeriesStyle::Area(AreaStyle {
            color: StrokeColor::ThemePalette(4),
            fill_alpha: 0.22,
            curve,
            baseline: -40.0,
            marker: PointMarker {
                shape: MarkerShape::TriangleUp,
                radius: 4.0,
                visibility: marker_vis,
                ..PointMarker::default()
            },
            ..AreaStyle::default()
        }),
    }
}

/// Builds a Donut allocation chart + Radar benchmark chart pair for Style tab.
pub fn build_donut_and_radar_models() -> ((ChartSpec, ChartDataset), (ChartSpec, ChartDataset)) {
    let mut ds_pie = ChartDataset::new();
    let p_id = ds_pie.push_series(SeriesData::Pie(vec![
        PieSlice {
            label: "Equities".into(),
            value: 42.0,
            color: None,
        },
        PieSlice {
            label: "Fixed Income".into(),
            value: 24.0,
            color: None,
        },
        PieSlice {
            label: "Cloud SaaS".into(),
            value: 19.0,
            color: None,
        },
        PieSlice {
            label: "Cash & FX".into(),
            value: 15.0,
            color: None,
        },
    ]));
    let pie_spec = ChartSpec {
        title: "Portfolio Donut Allocation".to_string(),
        series: vec![SeriesSpec {
            id: p_id,
            name: "Allocation".to_string(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Pie(PieStyle::default()),
        }],
        ..ChartSpec::default()
    };

    let mut ds_rad = ChartDataset::new();
    let axes: Vec<String> = ["Speed", "IME", "Memory", "CSS", "HotReload", "ChartFPS"]
        .into_iter()
        .map(String::from)
        .collect();
    let r0 = ds_rad.push_series(SeriesData::Radar(RadarData {
        axes: axes.clone(),
        values: vec![96.0, 98.0, 92.0, 99.0, 94.0, 97.0],
        max_value: Some(100.0),
    }));
    let r1 = ds_rad.push_series(SeriesData::Radar(RadarData {
        axes,
        values: vec![78.0, 72.0, 70.0, 84.0, 76.0, 75.0],
        max_value: Some(100.0),
    }));
    let rad_spec = build_radar_spec(r0, r1);
    ((pie_spec, ds_pie), (rad_spec, ds_rad))
}

fn build_radar_spec(r0: SeriesId, r1: SeriesId) -> ChartSpec {
    ChartSpec {
        title: "Framework Radar Score".to_string(),
        series: vec![
            SeriesSpec {
                id: r0,
                name: "KRui Engine".to_string(),
                pane: PaneId::new(0),
                y_axis: AxisId::new(0),
                visibility: VisibilityMode::Visible,
                palette_index: 0,
                style: SeriesStyle::Radar(RadarStyle {
                    color: StrokeColor::ThemePalette(0),
                    width: 2.2,
                    fill_alpha: 0.25,
                    marker: PointMarker {
                        shape: MarkerShape::Circle,
                        radius: 4.0,
                        visibility: MarkerVisibility::Always,
                        ..PointMarker::default()
                    },
                }),
            },
            SeriesSpec {
                id: r1,
                name: "Baseline".to_string(),
                pane: PaneId::new(0),
                y_axis: AxisId::new(0),
                visibility: VisibilityMode::Visible,
                palette_index: 1,
                style: SeriesStyle::Radar(RadarStyle {
                    color: StrokeColor::ThemePalette(1),
                    width: 1.8,
                    fill_alpha: 0.16,
                    marker: PointMarker {
                        shape: MarkerShape::Diamond,
                        radius: 3.5,
                        visibility: MarkerVisibility::Always,
                        ..PointMarker::default()
                    },
                }),
            },
        ],
        ..ChartSpec::default()
    }
}

/// Builds a 128-row multi-dimensional BI sales [`PivotTable`].
pub fn build_bi_pivot_table() -> PivotTable {
    let mut table = PivotTable::new(&[
        "Region", "Quarter", "Category", "Channel", "Revenue", "Units",
    ]);
    let regions = ["APAC", "NA", "EMEA", "LATAM"];
    let quarters = ["Q1", "Q2", "Q3", "Q4"];
    let cats = ["Cloud", "Enterprise", "Edge AI", "Services"];
    let channels = ["Direct", "Partner"];
    let mut seed: u64 = 0x517C_C1B7_2722_0A95;
    for (ri, r) in regions.iter().enumerate() {
        for (qi, q) in quarters.iter().enumerate() {
            for (ci, c) in cats.iter().enumerate() {
                for (chi, ch) in channels.iter().enumerate() {
                    let jitter = 0.78 + next_unit(&mut seed) * 0.52;
                    let base = (400.0 + (ri as f64) * 95.0) * (1.0 + (qi as f64) * 0.12)
                        + (3 - ci) as f64 * 110.0
                        + if chi == 0 { 130.0 } else { 40.0 };
                    let rev = (base * jitter).round();
                    let units = (rev / 18.0).round().max(5.0);
                    table.push_row(vec![
                        PivotCell::Text((*r).to_string()),
                        PivotCell::Text((*q).to_string()),
                        PivotCell::Text((*c).to_string()),
                        PivotCell::Text((*ch).to_string()),
                        PivotCell::Number(rev),
                        PivotCell::Number(units),
                    ]);
                }
            }
        }
    }
    table
}
