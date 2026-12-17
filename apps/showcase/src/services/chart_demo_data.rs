//! Deterministic 50,000-bar OHLCV data and multi-pane Stock spec builders.

use krui::charts::{
    bollinger_bands, compute_market_pivots, ema, market_pivots_to_references, rgba, rsi, sma,
    AxisId, AxisSide, BandColumns, BandStyle, BarStyle, CandleKind, CandleStyleConfig,
    ChartDataset, ChartPaneSpec, ChartSpec, ChartTheme, Domain, LineDash, LineStyle,
    MarketPivotMethod, MinimapMode, OhlcColumns, PaneId, ReferenceLine, ReferenceZone, SeriesData,
    SeriesId, SeriesSpec, SeriesStyle, StrokeColor, TooltipMode, TooltipTrigger, VisibilityMode,
    XyColumns, YAxisSpec,
};

/// Generates deterministic `count`-bar OHLCV columns using fast xorshift64 PRNG.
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

/// Rolling summary window kept for O(1) market pivot reference reconstruction.
#[derive(Clone, Copy, Debug)]
pub struct StockPivotWindow {
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub open: f64,
}

/// Extracts the rolling lookback pivot window from `ohlc`.
#[must_use]
pub fn extract_pivot_window(ohlc: &OhlcColumns) -> StockPivotWindow {
    let last = ohlc.len().saturating_sub(1);
    let start = last.saturating_sub(240);
    let win_hi = ohlc.high[start..=last]
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    let win_lo = ohlc.low[start..=last]
        .iter()
        .copied()
        .fold(f64::INFINITY, f64::min);
    StockPivotWindow {
        high: win_hi,
        low: win_lo,
        close: ohlc.close[last],
        open: ohlc.open[last],
    }
}

/// Builds reference lines for Stock Chart panes.
#[must_use]
pub fn build_stock_references(
    window: StockPivotWindow,
    pivot_method: Option<MarketPivotMethod>,
    theme: &ChartTheme,
) -> Vec<ReferenceLine> {
    let mut lines = match pivot_method {
        Some(m) => market_pivots_to_references(
            compute_market_pivots(window.high, window.low, window.close, window.open, m),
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

/// Builds the Multi-Pane Stock Composite spec and dataset plus series IDs.
pub fn build_stock_model(
    ohlc: OhlcColumns,
    candle_kind: CandleKind,
    pivot_method: Option<MarketPivotMethod>,
    theme: &ChartTheme,
) -> (ChartSpec, ChartDataset, StockPivotWindow, f64) {
    let window = extract_pivot_window(&ohlc);
    let time = ohlc.time.clone();
    let close = ohlc.close.clone();
    let last_ema = ema(&close, 50).last().copied().unwrap_or(window.close);
    let bb = bollinger_bands(&close, 20, 2.0);
    let ref_all = build_stock_references(window, pivot_method, theme);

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
    (spec, ds, window, last_ema)
}

/// Builds Updated Stock [`ChartSpec`] without regenerating the 50,000-bar dataset.
#[must_use]
pub fn build_stock_spec_from_series(
    ids: [SeriesId; 5],
    window: StockPivotWindow,
    candle_kind: CandleKind,
    pivot_method: Option<MarketPivotMethod>,
    minimap: MinimapMode,
    theme: &ChartTheme,
) -> ChartSpec {
    ChartSpec {
        title: "KRX/NASDAQ 50K OHLCV + Bollinger + Market Pivots + RSI(14)".to_string(),
        panes: build_stock_panes(),
        series: build_stock_series_list((ids[0], ids[1], ids[2], ids[3], ids[4]), candle_kind),
        reference_lines: build_stock_references(window, pivot_method, theme),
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
        minimap,
        ..ChartSpec::default()
    }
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
    let mut specs = vec![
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
    ];
    specs.extend(stock_overlay_lines(id_sma, id_ema, id_rsi));
    specs
}

fn stock_overlay_lines(id_sma: SeriesId, id_ema: SeriesId, id_rsi: SeriesId) -> [SeriesSpec; 3] {
    [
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
