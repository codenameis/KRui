//! Deterministic 50k financial OHLCV, Commercial Style, and BI Pivot datasets for showcase.

use krui::charts::*;

/// Generates a deterministic 50,000-bar OHLCV series using fast xorshift64 PRNG.
pub fn generate_stock_ohlc(count: usize) -> OhlcColumns {
    let mut time = Vec::with_capacity(count);
    let mut open = Vec::with_capacity(count);
    let mut high = Vec::with_capacity(count);
    let mut low = Vec::with_capacity(count);
    let mut close = Vec::with_capacity(count);
    let mut volume = Vec::with_capacity(count);

    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut price = 72_000.0_f64;
    for i in 0..count {
        let (r1, r2, r3) = (
            next_unit(&mut seed),
            next_unit(&mut seed),
            next_unit(&mut seed),
        );
        let cycle = (i as f64 * 0.0045).sin() * 110.0 + (i as f64 * 0.0007).cos() * 240.0;
        let step = (r1 - 0.495) * 320.0 + cycle * 0.025;
        let o = price;
        let c = (o + step).clamp(12_000.0, 240_000.0);
        let h = o.max(c) + r2 * 260.0 + 40.0;
        let l = (o.min(c) - r3 * 240.0 - 40.0).max(1_000.0);
        let vol = 400.0 + step.abs() * 6.5 + r2 * 1_600.0;
        time.push(i as f64);
        open.push(o);
        high.push(h);
        low.push(l);
        close.push(c);
        volume.push(vol);
        price = c;
    }
    OhlcColumns::new(time, open, high, low, close, volume)
}

pub(crate) fn next_unit(state: &mut u64) -> f64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    ((x >> 11) as f64) / ((1_u64 << 53) as f64)
}

/// Builds the Multi-Pane Stock Composite spec (Pane 0: 50k Candles+SMA+EMA+BB+Volume; Pane 1: RSI14).
pub fn build_stock_model(
    ohlc: OhlcColumns,
    candle_kind: CandleKind,
    pivot_method: Option<MarketPivotMethod>,
    theme: &ChartTheme,
) -> (ChartSpec, ChartDataset) {
    let time = ohlc.time.clone();
    let close = ohlc.close.clone();
    let bb = bollinger_bands(&close, 20, 2.0);
    let ref_all = build_stock_references(&ohlc, pivot_method, theme);

    let mut ds = ChartDataset::new();
    let id_ohlc = ds.push_series(SeriesData::Ohlc(ohlc));
    let id_bb = ds.push_series(SeriesData::Band(BandColumns::new(
        time.clone(),
        bb.upper,
        bb.lower,
    )));
    let id_sma = ds.push_series(SeriesData::Xy(XyColumns::new(
        time.clone(),
        sma(&close, 20),
    )));
    let id_ema = ds.push_series(SeriesData::Xy(XyColumns::new(
        time.clone(),
        ema(&close, 50),
    )));
    let id_rsi = ds.push_series(SeriesData::Xy(XyColumns::new(time, rsi(&close, 14))));

    let spec = ChartSpec {
        title: "KRX/NASDAQ 50K OHLCV + Bollinger + Market Pivots + RSI(14)".to_string(),
        panes: build_stock_panes(),
        series: build_stock_series_list((id_ohlc, id_bb, id_sma, id_ema, id_rsi), candle_kind),
        reference_lines: ref_all,
        reference_zones: vec![ReferenceZone {
            pane: PaneId::new(1),
            y_axis: AxisId::new(0),
            y_min: Some(30.0),
            y_max: Some(70.0),
            fill: rgba(0x63, 0x66, 0xf1, 0x18),
            label: "Neutral".to_string(),
        }],
        tooltip_trigger: TooltipTrigger::AxisX,
        tooltip_mode: TooltipMode::Both,
        minimap: MinimapMode::AutoWhenZoomed,
        ..ChartSpec::default()
    };
    (spec, ds)
}

fn build_stock_references(
    ohlc: &OhlcColumns,
    pivot_method: Option<MarketPivotMethod>,
    theme: &ChartTheme,
) -> Vec<ReferenceLine> {
    let last = ohlc.len().saturating_sub(1);
    let win_hi = ohlc.high[last.saturating_sub(240)..=last]
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    let win_lo = ohlc.low[last.saturating_sub(240)..=last]
        .iter()
        .copied()
        .fold(f64::INFINITY, f64::min);
    let mut lines = match pivot_method {
        Some(m) => market_pivots_to_references(
            compute_market_pivots(win_hi, win_lo, ohlc.close[last], ohlc.open[last], m),
            PaneId::new(0),
            AxisId::new(0),
            theme,
        ),
        None => Vec::new(),
    };
    lines.push(ReferenceLine {
        pane: PaneId::new(1),
        y_axis: AxisId::new(0),
        value: 70.0,
        label: "OB 70".to_string(),
        color: rgba(0xfb, 0x71, 0x85, 0xf2),
        width: 1.0,
        dash: LineDash::Dashed,
    });
    lines.push(ReferenceLine {
        pane: PaneId::new(1),
        y_axis: AxisId::new(0),
        value: 30.0,
        label: "OS 30".to_string(),
        color: rgba(0x60, 0xa5, 0xfa, 0xf2),
        width: 1.0,
        dash: LineDash::Dashed,
    });
    lines
}

fn build_stock_panes() -> Vec<ChartPaneSpec> {
    vec![
        ChartPaneSpec {
            id: PaneId::new(0),
            title: "50,000 Bars · Candles + MA + BB + Volume".to_string(),
            weight: 0.72,
            y_axes: vec![
                YAxisSpec {
                    id: AxisId::new(0),
                    side: AxisSide::Right,
                    height_ratio: [0.24, 1.0],
                    title: "Price".to_string(),
                    ..YAxisSpec::default()
                },
                YAxisSpec {
                    id: AxisId::new(1),
                    side: AxisSide::Left,
                    height_ratio: [0.0, 0.22],
                    title: "Vol".to_string(),
                    ..YAxisSpec::default()
                },
            ],
        },
        ChartPaneSpec {
            id: PaneId::new(1),
            title: "RSI(14)".to_string(),
            weight: 0.28,
            y_axes: vec![YAxisSpec {
                id: AxisId::new(0),
                side: AxisSide::Right,
                fixed_domain: Some(Domain::normalized(0.0, 100.0)),
                ..YAxisSpec::default()
            }],
        },
    ]
}

fn build_stock_series_list(
    (id_ohlc, id_bb, id_sma, id_ema, id_rsi): (SeriesId, SeriesId, SeriesId, SeriesId, SeriesId),
    candle_kind: CandleKind,
) -> Vec<SeriesSpec> {
    vec![
        SeriesSpec {
            id: id_bb,
            name: "BB(20, 2.0)".to_string(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 4,
            style: SeriesStyle::Band(BandStyle {
                fill: rgba(0x63, 0x66, 0xf1, 0x22),
                stroke: Some(rgba(0x81, 0x8c, 0xf8, 0x90)),
                stroke_width: 1.0,
            }),
        },
        SeriesSpec {
            id: id_ohlc,
            name: "Volume".to_string(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(1),
            visibility: VisibilityMode::Visible,
            palette_index: 2,
            style: SeriesStyle::Bar(BarStyle {
                width_ratio: 0.65,
                volume_linked_ohlc: Some(id_ohlc),
                ..BarStyle::default()
            }),
        },
        SeriesSpec {
            id: id_ohlc,
            name: "Price".to_string(),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: 0,
            style: SeriesStyle::Candle(CandleStyleConfig::standard(candle_kind)),
        },
        stock_line_series(
            id_sma,
            "SMA(20)",
            PaneId::new(0),
            3,
            LineStyle {
                color: StrokeColor::Solid(rgba(0xf5, 0x9e, 0x0b, 0xff)),
                width: 1.6,
                ..LineStyle::default()
            },
        ),
        stock_line_series(
            id_ema,
            "EMA(50)",
            PaneId::new(0),
            4,
            LineStyle {
                color: StrokeColor::Solid(rgba(0xa8, 0x55, 0xf7, 0xff)),
                width: 1.6,
                dash: LineDash::Dashed,
                ..LineStyle::default()
            },
        ),
        stock_line_series(
            id_rsi,
            "RSI(14)",
            PaneId::new(1),
            0,
            LineStyle {
                color: StrokeColor::ThemePalette(0),
                width: 1.8,
                ..LineStyle::default()
            },
        ),
    ]
}

fn stock_line_series(
    id: SeriesId,
    name: &str,
    pane: PaneId,
    palette_index: usize,
    style: LineStyle,
) -> SeriesSpec {
    SeriesSpec {
        id,
        name: name.to_string(),
        pane,
        y_axis: AxisId::new(0),
        visibility: VisibilityMode::Visible,
        palette_index,
        style: SeriesStyle::Line(style),
    }
}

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
        SeriesSpec {
            id: s0,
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
        },
        SeriesSpec {
            id: s1,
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
        },
        SeriesSpec {
            id: s2,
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
        },
    ]
}

/// Builds a Donut allocation chart + Radar benchmark chart pair for Demo 2.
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

/// Builds a 128-row multi-dimensional BI sales [`PivotTable`] (`Region × Quarter × Category × Channel`).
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
