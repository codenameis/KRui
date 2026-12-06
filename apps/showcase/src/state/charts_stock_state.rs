//! Track 1 state holder for Tab 1 (`Stock 50K Multi-Pane`) on the `Chart` page.

use super::charts_live_and_3d::append_live_ohlc_and_indicators;
use super::enums::{
    CandleOptionRow, ChartMinimapMode, MarketConvOptionRow, PivotMethodOptionRow, StockCandleKind,
    StockMarketConv, StockPivotMethod,
};
use krui::charts::*;
use krui::*;

const LIVE_BAR_INTERVAL_SECS: f32 = 0.26;
const PIVOT_LOOKBACK_BARS: usize = 240;
const RSI_OVERBOUGHT_VALUE: f64 = 70.0;
const RSI_OVERSOLD_VALUE: f64 = 30.0;
const INIT_LIVE_SEED: i64 = 0x1337_BEEF_9876_5432_u64.cast_signed();

fn build_candle_options() -> Vec<CandleOptionRow> {
    [
        ("Solid", StockCandleKind::Solid),
        ("Hollow", StockCandleKind::Hollow),
        ("Heikin-Ashi", StockCandleKind::HeikinAshi),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (label, value))| CandleOptionRow {
        id: id as i32,
        label: label.to_string(),
        value,
    })
    .collect()
}

fn build_market_options() -> Vec<MarketConvOptionRow> {
    [
        ("KR (Red Up)", StockMarketConv::KrJp),
        ("US (Green Up)", StockMarketConv::UsEu),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (label, value))| MarketConvOptionRow {
        id: id as i32,
        label: label.to_string(),
        value,
    })
    .collect()
}

fn build_pivot_options() -> Vec<PivotMethodOptionRow> {
    [
        ("Off", StockPivotMethod::Off),
        ("Classic", StockPivotMethod::Classic),
        ("Fibonacci", StockPivotMethod::Fibonacci),
        ("Camarilla", StockPivotMethod::Camarilla),
        ("Woodie", StockPivotMethod::Woodie),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (label, value))| PivotMethodOptionRow {
        id: id as i32,
        label: label.to_string(),
        value,
    })
    .collect()
}

/// Stock 50K multi-pane chart studio state holder.
#[state_holder]
#[derive(Clone)]
pub struct StockChartState {
    pub chart: ChartController,
    pub candle_kind: Signal<StockCandleKind>,
    pub market_conv: Signal<StockMarketConv>,
    pub pivot_method: Signal<StockPivotMethod>,
    pub minimap_mode: Signal<ChartMinimapMode>,
    pub live_streaming: Signal<bool>,
    pub candle_options: Signal<Vec<CandleOptionRow>>,
    pub market_options: Signal<Vec<MarketConvOptionRow>>,
    pub pivot_options: Signal<Vec<PivotMethodOptionRow>>,
    live_seed: Signal<i64>,
    live_accum: Signal<f32>,
}

impl StockChartState {
    /// Wraps the initialized 50K `ChartController` with typed studio option state.
    #[must_use]
    pub fn from_controller(chart: ChartController) -> Self {
        Self {
            chart,
            candle_kind: Signal::new(StockCandleKind::Solid),
            market_conv: Signal::new(StockMarketConv::KrJp),
            pivot_method: Signal::new(StockPivotMethod::Classic),
            minimap_mode: Signal::new(ChartMinimapMode::Auto),
            live_streaming: Signal::new(false),
            candle_options: Signal::new(build_candle_options()),
            market_options: Signal::new(build_market_options()),
            pivot_options: Signal::new(build_pivot_options()),
            live_seed: Signal::new(INIT_LIVE_SEED),
            live_accum: Signal::new(0.0),
        }
    }

    /// Synchronizes active showcase color pack while preserving market convention.
    pub fn sync_color_pack(&self, pack: ChartColorPack) {
        let next = self.chart.theme.get_untracked().with_color_pack(pack);
        self.chart.apply_chart_theme(next);
    }

    /// Advances live OHLCV bar streaming when enabled.
    pub fn tick_live(&self, dt_secs: f32) -> bool {
        if !self.live_streaming.get_untracked() {
            return false;
        }
        let next = self.live_accum.get_untracked() + dt_secs;
        if next < LIVE_BAR_INTERVAL_SECS {
            self.live_accum.set(next);
            return true;
        }
        self.live_accum.set(0.0);
        self.step_live_tick();
        true
    }

    fn rebuild_pivots(&self) {
        let method = match self.pivot_method.get_untracked() {
            StockPivotMethod::Off => None,
            StockPivotMethod::Classic => Some(MarketPivotMethod::Classic),
            StockPivotMethod::Fibonacci => Some(MarketPivotMethod::Fibonacci),
            StockPivotMethod::Camarilla => Some(MarketPivotMethod::Camarilla),
            StockPivotMethod::Woodie => Some(MarketPivotMethod::Woodie),
        };
        let theme = self.chart.theme.get_untracked();
        let lines = self.chart.dataset.with_untracked(|ds| {
            let Some(SeriesData::Ohlc(ohlc)) = ds.series.first() else {
                return Vec::new();
            };
            let last = ohlc.len().saturating_sub(1);
            let win_hi = ohlc.high[last.saturating_sub(PIVOT_LOOKBACK_BARS)..=last]
                .iter()
                .copied()
                .fold(f64::NEG_INFINITY, f64::max);
            let win_lo = ohlc.low[last.saturating_sub(PIVOT_LOOKBACK_BARS)..=last]
                .iter()
                .copied()
                .fold(f64::INFINITY, f64::min);
            let mut out = match method {
                Some(m) => market_pivots_to_references(
                    compute_market_pivots(win_hi, win_lo, ohlc.close[last], ohlc.open[last], m),
                    PaneId::new(0),
                    AxisId::new(0),
                    &theme,
                ),
                None => Vec::new(),
            };
            out.push(ReferenceLine {
                pane: PaneId::new(1),
                y_axis: AxisId::new(0),
                value: RSI_OVERBOUGHT_VALUE,
                label: "OB 70".to_string(),
                color: rgba(0xfb, 0x71, 0x85, 0xf2),
                width: 1.0,
                dash: LineDash::Dashed,
            });
            out.push(ReferenceLine {
                pane: PaneId::new(1),
                y_axis: AxisId::new(0),
                value: RSI_OVERSOLD_VALUE,
                label: "OS 30".to_string(),
                color: rgba(0x60, 0xa5, 0xfa, 0xf2),
                width: 1.0,
                dash: LineDash::Dashed,
            });
            out
        });
        self.chart.spec.update(|sp| sp.reference_lines = lines);
    }
}

#[state_holder]
impl StockChartState {
    /// Switches Stock candle body rendering (`Solid` | `Hollow` | `HeikinAshi`).
    pub fn set_candle_kind(&self, kind_choice: StockCandleKind) {
        self.candle_kind.set(kind_choice);
        let kind = match kind_choice {
            StockCandleKind::Solid => CandleKind::Solid,
            StockCandleKind::Hollow => CandleKind::Hollow,
            StockCandleKind::HeikinAshi => CandleKind::HeikinAshi,
        };
        self.chart.spec.update(|sp| {
            for s in &mut sp.series {
                if let SeriesStyle::Candle(ref mut c) = s.style {
                    c.kind = kind;
                }
            }
        });
    }

    /// Switches Stock KR/JP vs US/EU market convention.
    pub fn set_market_conv(&self, conv_choice: StockMarketConv) {
        self.market_conv.set(conv_choice);
        let conv = match conv_choice {
            StockMarketConv::KrJp => MarketConvention::KrJp,
            StockMarketConv::UsEu => MarketConvention::UsEu,
        };
        let next = self
            .chart
            .theme
            .get_untracked()
            .with_market_convention(conv);
        self.chart.apply_chart_theme(next);
        self.rebuild_pivots();
    }

    /// Switches overlayed financial market pivot method.
    pub fn set_pivot_method(&self, method: StockPivotMethod) {
        self.pivot_method.set(method);
        self.rebuild_pivots();
    }

    /// Toggles continuous live tick streaming on the 50k Stock chart.
    pub fn toggle_live_stream(&self) {
        self.live_streaming.update(|v| *v = !*v);
    }

    /// Appends one live OHLCV bar + synchronized indicators.
    pub fn step_live_tick(&self) {
        let mut seed = self.live_seed.get_untracked().cast_unsigned();
        self.chart.update_dataset(|ds| {
            append_live_ohlc_and_indicators(ds, &mut seed);
        });
        self.live_seed.set(seed.cast_signed());
    }

    /// Resets Stock viewport back to the full 50,000-bar span.
    pub fn reset_zoom(&self) {
        self.chart.reset_zoom();
    }

    /// Toggles Stock series visibility by legend ID.
    pub fn toggle_series(&self, id: u32) {
        self.chart.toggle_series(id);
    }

    /// Switches Stock overview minimap visibility.
    pub fn set_minimap_mode(&self, mode: ChartMinimapMode) {
        self.minimap_mode.set(mode);
        self.chart.set_minimap_mode(mode.to_chart_minimap());
    }
}
