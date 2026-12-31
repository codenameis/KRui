//! Reusable 2D, BI Pivot, and 3D chart dataset builders and tooltip/legend view models.

use krui::apply_color_alpha;
use krui::charts::{
    AggFn, AreaStyle, AxisId, AxisSide, BandColumns, BandStyle, Bar3dData, BarMode, BarStyle,
    CandleStyleConfig, Chart3dController, Chart3dDataset, Chart3dKind, Chart3dSpec,
    ChartController, ChartDataset, ChartPaneSpec, ChartSpec, ChartTheme, ColorMap3d, CurveKind,
    HeatmapGrid, HeatmapStyle, LineDash, LineStyle, NormalizeMode, OhlcColumns, PaneId, PieSlice,
    PieStyle, PivotCell, PivotChartView, PivotSpec, PivotTable, PointMarker, RadarData, RadarStyle,
    ScaleKind, Scatter3dData, SeriesData, SeriesId, SeriesSpec, SeriesStyle, StrokeColor,
    Surface3dData, TooltipMode, TooltipTrigger, VisibilityMode, XyColumns, YAxisSpec,
    bollinger_bands, sma,
};

#[derive(Clone, Copy, Debug)]
pub(super) struct OverlayToggles {
    pub(super) wireframe: bool,
    pub(super) contours: bool,
}

impl Default for OverlayToggles {
    fn default() -> Self {
        Self {
            wireframe: false,
            contours: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct MotionToggles {
    pub(super) auto_orbit: bool,
    pub(super) live_wave: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct LegendSlot {
    pub(super) present: bool,
    pub(super) visible: bool,
    pub(super) name: String,
}

#[derive(Clone, Debug, Default)]
pub(super) struct LegendChips {
    pub(super) s0: LegendSlot,
    pub(super) s1: LegendSlot,
    pub(super) s2: LegendSlot,
    pub(super) s3: LegendSlot,
}

impl LegendChips {
    pub(super) fn from_chart(chart: &ChartController) -> Self {
        let items = chart.legend_items.get_untracked();
        let slot = |idx: usize| -> LegendSlot {
            items
                .get(idx)
                .map_or_else(LegendSlot::default, |it| LegendSlot {
                    present: true,
                    visible: it.visible,
                    name: it.name.clone(),
                })
        };
        Self {
            s0: slot(0),
            s1: slot(1),
            s2: slot(2),
            s3: slot(3),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct TooltipRowSlot {
    pub(super) present: bool,
    pub(super) label: String,
    pub(super) value: String,
    pub(super) color_css: String,
}

#[derive(Clone, Debug)]
pub(super) struct FloatingTooltipState {
    pub(super) visible: bool,
    pub(super) x_css: String,
    pub(super) y_css: String,
    pub(super) title: String,
    pub(super) r0: TooltipRowSlot,
    pub(super) r1: TooltipRowSlot,
    pub(super) r2: TooltipRowSlot,
    pub(super) r3: TooltipRowSlot,
    pub(super) r4: TooltipRowSlot,
}

impl Default for FloatingTooltipState {
    fn default() -> Self {
        Self {
            visible: false,
            x_css: "0px".to_string(),
            y_css: "0px".to_string(),
            title: String::new(),
            r0: TooltipRowSlot::default(),
            r1: TooltipRowSlot::default(),
            r2: TooltipRowSlot::default(),
            r3: TooltipRowSlot::default(),
            r4: TooltipRowSlot::default(),
        }
    }
}

impl FloatingTooltipState {
    pub(super) fn from_chart(chart: &ChartController) -> Self {
        let visible = chart.tooltip_visible.get_untracked();
        if !visible {
            return Self::default();
        }
        let items = chart.tooltip_items.get_untracked();
        let row = |idx: usize| -> TooltipRowSlot {
            items
                .get(idx)
                .map_or_else(TooltipRowSlot::default, |it| TooltipRowSlot {
                    present: true,
                    label: it.label.clone(),
                    value: it.value.clone(),
                    color_css: it.color_css.clone(),
                })
        };
        Self {
            visible,
            x_css: format!("{:.1}px", chart.tooltip_x.get_untracked().max(0.0)),
            y_css: format!("{:.1}px", chart.tooltip_y.get_untracked().max(0.0)),
            title: chart.tooltip_title.get_untracked(),
            r0: row(0),
            r1: row(1),
            r2: row(2),
            r3: row(3),
            r4: row(4),
        }
    }

    pub(super) fn from_chart3d(ctrl: &Chart3dController) -> Self {
        let visible = ctrl.tooltip_visible.get_untracked();
        if !visible {
            return Self::default();
        }
        let items = ctrl.tooltip_items.get_untracked();
        let row = |idx: usize| -> TooltipRowSlot {
            items
                .get(idx)
                .map_or_else(TooltipRowSlot::default, |it| TooltipRowSlot {
                    present: true,
                    label: it.label.clone(),
                    value: it.value.clone(),
                    color_css: it.color_css.clone(),
                })
        };
        Self {
            visible,
            x_css: format!("{:.1}px", ctrl.tooltip_x.get_untracked().max(0.0)),
            y_css: format!("{:.1}px", ctrl.tooltip_y.get_untracked().max(0.0)),
            title: ctrl.tooltip_title.get_untracked(),
            r0: row(0),
            r1: row(1),
            r2: row(2),
            r3: row(3),
            r4: row(4),
        }
    }
}

pub(super) fn build_ohlc_model(theme: &ChartTheme) -> (ChartSpec, ChartDataset) {
    const N: usize = 120;
    let mut xs = Vec::with_capacity(N);
    let mut open = Vec::with_capacity(N);
    let mut high = Vec::with_capacity(N);
    let mut low = Vec::with_capacity(N);
    let mut close = Vec::with_capacity(N);
    let mut volume = Vec::with_capacity(N);
    let mut price = 72_000.0_f64;
    for i in 0..N {
        let t = i as f64;
        let delta = (t * 0.19).sin() * 480.0 + (t * 0.07).cos() * 260.0;
        let o = price;
        let c = (o + delta).max(58_000.0);
        let spread = 190.0 + ((t * 0.37).sin().abs() * 420.0);
        let h = o.max(c) + spread;
        let l = (o.min(c) - spread * 0.9).max(56_000.0);
        let vol = 1_200.0 + ((t * 0.29).sin().abs() * 2_400.0) + delta.abs() * 1.4;
        xs.push(t);
        open.push(o);
        high.push(h);
        low.push(l);
        close.push(c);
        volume.push(vol);
        price = c;
    }
    let sma20 = sma(&close, 20);
    let bb = bollinger_bands(&close, 20, 2.0);
    let mut ds = ChartDataset::new();
    let ohlc_id = ds.push_series(SeriesData::Ohlc(OhlcColumns::new(
        xs.clone(),
        open,
        high,
        low,
        close,
        volume.clone(),
    )));
    let bb_id = ds.push_series(SeriesData::Band(BandColumns::new(
        xs.clone(),
        bb.upper,
        bb.lower,
    )));
    let sma_id = ds.push_series(SeriesData::Xy(XyColumns::new(xs.clone(), sma20)));
    let vol_id = ds.push_series(SeriesData::Xy(XyColumns::new(xs, volume)));

    let spec = build_ohlc_spec(theme, [ohlc_id, bb_id, sma_id, vol_id], N);
    (spec, ds)
}

fn build_ohlc_spec(theme: &ChartTheme, ids: [SeriesId; 4], count: usize) -> ChartSpec {
    let [ohlc_id, bb_id, sma_id, vol_id] = ids;
    let price_pane = PaneId::new(0);
    let vol_pane = PaneId::new(1);
    let axis = AxisId::new(0);
    let bb_accent = theme.series_color(0);
    ChartSpec {
        title: "KRX Synthetic OHLC + Bollinger + Volume".to_string(),
        panes: vec![
            ChartPaneSpec {
                id: price_pane,
                title: "Price · SMA(20) · BB(20, 2)".to_string(),
                weight: 0.72,
                y_axes: vec![YAxisSpec {
                    id: axis,
                    side: AxisSide::Right,
                    scale_kind: ScaleKind::Linear,
                    title: "KRW".to_string(),
                    ..YAxisSpec::default()
                }],
            },
            ChartPaneSpec {
                id: vol_pane,
                title: "Volume".to_string(),
                weight: 0.28,
                y_axes: vec![YAxisSpec {
                    id: axis,
                    side: AxisSide::Right,
                    scale_kind: ScaleKind::Linear,
                    title: "Vol".to_string(),
                    ..YAxisSpec::default()
                }],
            },
        ],
        series: vec![
            SeriesSpec {
                id: ohlc_id,
                name: "OHLC".to_string(),
                pane: price_pane,
                y_axis: axis,
                visibility: VisibilityMode::Visible,
                palette_index: 0,
                style: SeriesStyle::Candle(CandleStyleConfig::standard(Default::default())),
            },
            SeriesSpec {
                id: bb_id,
                name: "BB(20,2)".to_string(),
                pane: price_pane,
                y_axis: axis,
                visibility: VisibilityMode::Visible,
                palette_index: 0,
                style: SeriesStyle::Band(BandStyle {
                    fill: apply_color_alpha(bb_accent, 0.14),
                    stroke: Some(apply_color_alpha(bb_accent, 0.55)),
                    stroke_width: 1.0,
                }),
            },
            SeriesSpec {
                id: sma_id,
                name: "SMA 20".to_string(),
                pane: price_pane,
                y_axis: axis,
                visibility: VisibilityMode::Visible,
                palette_index: 3,
                style: SeriesStyle::Line(LineStyle {
                    color: StrokeColor::ThemePalette(3),
                    width: 2.0,
                    dash: LineDash::Solid,
                    curve: CurveKind::MonotoneCubic,
                    ..LineStyle::default()
                }),
            },
            SeriesSpec {
                id: vol_id,
                name: "Volume".to_string(),
                pane: vol_pane,
                y_axis: axis,
                visibility: VisibilityMode::Visible,
                palette_index: 2,
                style: SeriesStyle::Bar(BarStyle {
                    color: StrokeColor::ThemePalette(2),
                    width_ratio: 0.72,
                    mode: BarMode::Single,
                    stack_group: 0,
                    volume_linked_ohlc: Some(ohlc_id),
                }),
            },
        ],
        x_categories: (0..count).map(|i| format!("D{:03}", i + 1)).collect(),
        tooltip_trigger: TooltipTrigger::AxisX,
        tooltip_mode: TooltipMode::Both,
        ..ChartSpec::default()
    }
}

pub(super) fn build_line_area_model() -> (ChartSpec, ChartDataset) {
    let n = 48_usize;
    let xs: Vec<f64> = (0..n).map(|i| i as f64).collect();
    let y0: Vec<f64> = (0..n)
        .map(|i| 50.0 + (i as f64 * 0.22).sin() * 24.0 + i as f64 * 0.45)
        .collect();
    let y1: Vec<f64> = (0..n)
        .map(|i| 42.0 + (i as f64 * 0.17).cos() * 18.0 + i as f64 * 0.30)
        .collect();
    let y2: Vec<f64> = (0..n)
        .map(|i| 28.0 + (i as f64 * 0.31).sin() * 12.0 + i as f64 * 0.15)
        .collect();
    let mut ds = ChartDataset::new();
    let s0 = ds.push_series(SeriesData::Xy(XyColumns::new(xs.clone(), y0)));
    let s1 = ds.push_series(SeriesData::Xy(XyColumns::new(xs.clone(), y1)));
    let s2 = ds.push_series(SeriesData::Xy(XyColumns::new(xs, y2)));
    let pane = PaneId::new(0);
    let axis = AxisId::new(0);
    let spec = ChartSpec {
        title: "Multi-Line & Area Telemetry".to_string(),
        series: vec![
            SeriesSpec {
                id: s0,
                name: "Throughput".to_string(),
                pane,
                y_axis: axis,
                visibility: VisibilityMode::Visible,
                palette_index: 0,
                style: SeriesStyle::Area(AreaStyle {
                    color: StrokeColor::ThemePalette(0),
                    stroke_width: 2.2,
                    curve: CurveKind::MonotoneCubic,
                    fill_alpha: 0.24,
                    ..AreaStyle::default()
                }),
            },
            SeriesSpec {
                id: s1,
                name: "Target".to_string(),
                pane,
                y_axis: axis,
                visibility: VisibilityMode::Visible,
                palette_index: 1,
                style: SeriesStyle::Line(LineStyle {
                    color: StrokeColor::ThemePalette(1),
                    width: 2.0,
                    dash: LineDash::Dashed,
                    curve: CurveKind::Linear,
                    ..LineStyle::default()
                }),
            },
            SeriesSpec {
                id: s2,
                name: "Baseline".to_string(),
                pane,
                y_axis: axis,
                visibility: VisibilityMode::Visible,
                palette_index: 2,
                style: SeriesStyle::Line(LineStyle {
                    color: StrokeColor::ThemePalette(2),
                    width: 1.8,
                    dash: LineDash::Solid,
                    curve: CurveKind::StepAfter,
                    ..LineStyle::default()
                }),
            },
        ],
        tooltip_mode: TooltipMode::Both,
        ..ChartSpec::default()
    };
    (spec, ds)
}

pub(super) fn build_grouped_bar_model() -> (ChartSpec, ChartDataset) {
    let cats = ["Q1", "Q2", "Q3", "Q4", "Q5", "Q6"];
    let xs: Vec<f64> = (0..cats.len()).map(|i| i as f64).collect();
    let mut ds = ChartDataset::new();
    let s0 = ds.push_series(SeriesData::Xy(XyColumns::new(
        xs.clone(),
        vec![42.0, 56.0, 49.0, 68.0, 74.0, 81.0],
    )));
    let s1 = ds.push_series(SeriesData::Xy(XyColumns::new(
        xs.clone(),
        vec![35.0, 44.0, 51.0, 53.0, 62.0, 69.0],
    )));
    let s2 = ds.push_series(SeriesData::Xy(XyColumns::new(
        xs,
        vec![24.0, 31.0, 29.0, 38.0, 43.0, 47.0],
    )));
    let pane = PaneId::new(0);
    let axis = AxisId::new(0);
    let bar_spec = |id: SeriesId, name: &str, pal: usize| SeriesSpec {
        id,
        name: name.to_string(),
        pane,
        y_axis: axis,
        visibility: VisibilityMode::Visible,
        palette_index: pal,
        style: SeriesStyle::Bar(BarStyle {
            color: StrokeColor::ThemePalette(pal),
            width_ratio: 0.78,
            mode: BarMode::Grouped,
            ..BarStyle::default()
        }),
    };
    let spec = ChartSpec {
        title: "Grouped Revenue Mix".to_string(),
        series: vec![
            bar_spec(s0, "Desktop", 0),
            bar_spec(s1, "Cloud", 1),
            bar_spec(s2, "Mobile", 2),
        ],
        x_categories: cats.into_iter().map(str::to_string).collect(),
        tooltip_trigger: TooltipTrigger::Item,
        tooltip_mode: TooltipMode::Both,
        ..ChartSpec::default()
    };
    (spec, ds)
}

pub(super) fn build_heatmap_model(theme: &ChartTheme) -> (ChartSpec, ChartDataset) {
    let x_labels: Vec<String> = (0..8).map(|c| format!("C{}", c + 1)).collect();
    let y_labels: Vec<String> = (0..6).map(|r| format!("R{}", r + 1)).collect();
    let mut values = Vec::with_capacity(48);
    for r in 0..6 {
        for c in 0..8 {
            let v = ((r as f64 * 0.75 + c as f64 * 0.45).sin() * 0.5 + 0.5) * 100.0;
            values.push(v);
        }
    }
    let mut ds = ChartDataset::new();
    let id = ds.push_series(SeriesData::Heatmap(HeatmapGrid::new(
        6,
        8,
        x_labels.clone(),
        y_labels.clone(),
        values,
    )));
    let spec = ChartSpec {
        title: "Latency Matrix Heatmap".to_string(),
        series: vec![SeriesSpec {
            id,
            name: "Load %".to_string(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Heatmap(HeatmapStyle {
                low_color: theme.series_color(5),
                mid_color: theme.series_color(3),
                high_color: theme.series_color(1),
                show_values: VisibilityMode::Visible,
            }),
        }],
        x_categories: x_labels,
        y_categories: y_labels,
        tooltip_trigger: TooltipTrigger::Item,
        tooltip_mode: TooltipMode::Both,
        ..ChartSpec::default()
    };
    (spec, ds)
}

pub(super) fn build_radar_model() -> (ChartSpec, ChartDataset) {
    let axes: Vec<String> = ["Speed", "Memory", "IME", "A11y", "Binary", "GPU"]
        .into_iter()
        .map(str::to_string)
        .collect();
    let mut ds = ChartDataset::new();
    let s0 = ds.push_series(SeriesData::Radar(RadarData::new(
        axes.clone(),
        vec![92.0, 88.0, 96.0, 86.0, 91.0, 94.0],
        Some(100.0),
    )));
    let s1 = ds.push_series(SeriesData::Radar(RadarData::new(
        axes,
        vec![76.0, 72.0, 79.0, 82.0, 68.0, 80.0],
        Some(100.0),
    )));
    let spec = ChartSpec {
        title: "Engine Profile Radar".to_string(),
        series: vec![
            SeriesSpec {
                id: s0,
                name: "KRui".to_string(),
                pane: PaneId::new(0),
                y_axis: AxisId::new(0),
                visibility: VisibilityMode::Visible,
                palette_index: 0,
                style: SeriesStyle::Radar(RadarStyle {
                    color: StrokeColor::ThemePalette(0),
                    width: 2.2,
                    fill_alpha: 0.24,
                    marker: PointMarker::default(),
                }),
            },
            SeriesSpec {
                id: s1,
                name: "Baseline".to_string(),
                pane: PaneId::new(0),
                y_axis: AxisId::new(0),
                visibility: VisibilityMode::Visible,
                palette_index: 4,
                style: SeriesStyle::Radar(RadarStyle {
                    color: StrokeColor::ThemePalette(4),
                    width: 2.0,
                    fill_alpha: 0.18,
                    marker: PointMarker::default(),
                }),
            },
        ],
        tooltip_trigger: TooltipTrigger::Item,
        tooltip_mode: TooltipMode::Both,
        ..ChartSpec::default()
    };
    (spec, ds)
}

pub(super) fn build_pie_model() -> (ChartSpec, ChartDataset) {
    let slices = vec![
        PieSlice {
            label: "Core".to_string(),
            value: 34.0,
            color: None,
        },
        PieSlice {
            label: "Renderer".to_string(),
            value: 26.0,
            color: None,
        },
        PieSlice {
            label: "Text".to_string(),
            value: 18.0,
            color: None,
        },
        PieSlice {
            label: "Charts".to_string(),
            value: 13.0,
            color: None,
        },
        PieSlice {
            label: "Controls".to_string(),
            value: 9.0,
            color: None,
        },
    ];
    let mut ds = ChartDataset::new();
    let id = ds.push_series(SeriesData::Pie(slices));
    let spec = ChartSpec {
        title: "Bundle Share Donut".to_string(),
        series: vec![SeriesSpec {
            id,
            name: "Modules".to_string(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Pie(PieStyle::default()),
        }],
        tooltip_trigger: TooltipTrigger::Item,
        tooltip_mode: TooltipMode::Both,
        ..ChartSpec::default()
    };
    (spec, ds)
}

pub(super) fn build_sample_pivot_table() -> PivotTable {
    let mut tbl = PivotTable::new(&["Region", "Quarter", "Product", "Revenue"]);
    let regions = ["APAC", "EMEA", "AMER"];
    let quarters = ["Q1", "Q2", "Q3", "Q4"];
    let products = ["Engine", "Studio"];
    for (ri, region) in regions.iter().enumerate() {
        for (qi, quarter) in quarters.iter().enumerate() {
            for (pi, product) in products.iter().enumerate() {
                let rev = 110.0 + (ri as f64) * 45.0 + (qi as f64) * 28.0 + (pi as f64) * 52.0;
                tbl.push_row(vec![
                    PivotCell::Text((*region).to_string()),
                    PivotCell::Text((*quarter).to_string()),
                    PivotCell::Text((*product).to_string()),
                    PivotCell::Number(rev),
                ]);
            }
        }
    }
    tbl
}

pub(super) fn build_default_pivot_spec() -> PivotSpec {
    PivotSpec {
        row_dims: vec!["Region".to_string(), "Quarter".to_string()],
        col_dim: Some("Quarter".to_string()),
        value_field: "Revenue".to_string(),
        agg: AggFn::Sum,
        view: PivotChartView::GroupedBar,
        normalize: NormalizeMode::None,
        ..PivotSpec::default()
    }
}

fn vis(flag: bool) -> VisibilityMode {
    if flag {
        VisibilityMode::Visible
    } else {
        VisibilityMode::Hidden
    }
}

pub(super) fn build_surface_model(
    cmap: ColorMap3d,
    overlays: OverlayToggles,
    floor_on: bool,
) -> (Chart3dSpec, Chart3dDataset) {
    const N: usize = 40;
    let x_labels: Vec<String> = (0..N).map(|i| format!("{i}")).collect();
    let z_labels: Vec<String> = (0..N).map(|i| format!("{i}")).collect();
    let mut vals = Vec::with_capacity(N * N);
    for iz in 0..N {
        let z = (iz as f64 / (N - 1) as f64) * 2.0 - 1.0;
        for ix in 0..N {
            let x = (ix as f64 / (N - 1) as f64) * 2.0 - 1.0;
            let r = (x * x + z * z).sqrt();
            let wave = (r * 7.5).cos() * (-r * 1.45).exp() * 0.9;
            let peak_a = (-((x - 0.35).powi(2) + (z + 0.25).powi(2)) * 9.0).exp() * 0.65;
            let peak_b = (-((x + 0.4).powi(2) + (z - 0.3).powi(2)) * 10.0).exp() * 0.55;
            vals.push((wave + peak_a + peak_b) * 100.0 + 40.0);
        }
    }
    let spec = Chart3dSpec {
        title: "40x40 Interference Surface".to_string(),
        kind: Chart3dKind::Surface,
        color_map: cmap,
        wireframe: vis(overlays.wireframe),
        contours: vis(overlays.contours),
        floor_projection: vis(floor_on),
        x_title: "X".to_string(),
        y_title: "Amplitude".to_string(),
        z_title: "Z".to_string(),
        ..Chart3dSpec::default()
    };
    (
        spec,
        Chart3dDataset::Surface(Surface3dData::new(N, N, x_labels, z_labels, vals)),
    )
}

pub(super) fn build_bar3d_model(
    cmap: ColorMap3d,
    overlays: OverlayToggles,
    floor_on: bool,
) -> (Chart3dSpec, Chart3dDataset) {
    const ROWS: usize = 6;
    const COLS: usize = 6;
    let row_labels: Vec<String> = (0..ROWS).map(|r| format!("R{}", r + 1)).collect();
    let col_labels: Vec<String> = (0..COLS).map(|c| format!("C{}", c + 1)).collect();
    let mut vals = Vec::with_capacity(ROWS * COLS);
    for r in 0..ROWS {
        for c in 0..COLS {
            let v = 25.0 + ((r as f64 * 0.9 + c as f64 * 0.6).sin() * 0.5 + 0.5) * 95.0;
            vals.push(v);
        }
    }
    let spec = Chart3dSpec {
        title: "6x6 Regional Matrix Bars".to_string(),
        kind: Chart3dKind::Bar3d,
        color_map: cmap,
        wireframe: vis(overlays.wireframe),
        contours: vis(overlays.contours),
        floor_projection: vis(floor_on),
        x_title: "Col".to_string(),
        y_title: "Score".to_string(),
        z_title: "Row".to_string(),
        ..Chart3dSpec::default()
    };
    (
        spec,
        Chart3dDataset::Bar3d(Bar3dData::new(ROWS, COLS, row_labels, col_labels, vals)),
    )
}

pub(super) fn build_scatter3d_model(
    cmap: ColorMap3d,
    overlays: OverlayToggles,
    floor_on: bool,
) -> (Chart3dSpec, Chart3dDataset) {
    const N: usize = 120;
    let mut xs = Vec::with_capacity(N);
    let mut ys = Vec::with_capacity(N);
    let mut zs = Vec::with_capacity(N);
    let mut labels = Vec::with_capacity(N);
    for i in 0..N {
        let t = i as f64 / (N - 1) as f64;
        let angle = t * std::f64::consts::TAU * 3.0;
        let radius = 0.25 + 0.65 * t;
        xs.push(angle.cos() * radius);
        zs.push(angle.sin() * radius);
        ys.push(15.0 + t * 85.0 + (angle * 2.0).sin() * 12.0);
        labels.push(format!("P{:03}", i + 1));
    }
    let spec = Chart3dSpec {
        title: "120-Point Helical Scatter".to_string(),
        kind: Chart3dKind::Scatter3d,
        color_map: cmap,
        wireframe: vis(overlays.wireframe),
        contours: vis(overlays.contours),
        floor_projection: vis(floor_on),
        x_title: "X".to_string(),
        y_title: "Elevation".to_string(),
        z_title: "Z".to_string(),
        ..Chart3dSpec::default()
    };
    (
        spec,
        Chart3dDataset::Scatter3d(Scatter3dData::new(xs, ys, zs, labels)),
    )
}

pub(super) const fn color_map_index(cmap: ColorMap3d) -> u8 {
    match cmap {
        ColorMap3d::SciChart => 0,
        ColorMap3d::Plasma => 1,
        ColorMap3d::Viridis => 2,
        ColorMap3d::Ocean => 3,
        ColorMap3d::Thermal => 4,
    }
}
