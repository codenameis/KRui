//! Slim `#[state_holder]` for Tab 1 (`Stock 50K Multi-Pane`) controls and live streaming toggle.

use crate::services::{
    ChartMinimapMode, ShowcaseChartDataService, StockCandleKind, StockMarketConv, StockPivotMethod,
};
use krui::{state_holder, Signal};
use std::sync::Arc;

#[state_holder]
pub struct ChartsStockState {
    pub candle_kind: Signal<StockCandleKind>,
    pub market_conv: Signal<StockMarketConv>,
    pub pivot_method: Signal<StockPivotMethod>,
    pub minimap_mode: Signal<ChartMinimapMode>,
    pub live_streaming: Signal<bool>,
    pub reset_seq: Signal<u64>,
    service: Arc<dyn ShowcaseChartDataService>,
}

impl ChartsStockState {
    /// Creates [`ChartsStockState`] wired to [`ShowcaseChartDataService`].
    pub fn new(service: Arc<dyn ShowcaseChartDataService>) -> Self {
        Self {
            candle_kind: Signal::new(StockCandleKind::Solid),
            market_conv: Signal::new(StockMarketConv::KrJp),
            pivot_method: Signal::new(StockPivotMethod::Classic),
            minimap_mode: Signal::new(ChartMinimapMode::Auto),
            live_streaming: Signal::new(false),
            reset_seq: Signal::new(0),
            service,
        }
    }

    /// Switches Stock candle body rendering (`Solid` | `Hollow` | `HeikinAshi`).
    pub fn set_candle_kind(&self, kind: StockCandleKind) {
        self.candle_kind.set(kind);
    }

    /// Switches Stock KR/JP vs US/EU market convention.
    pub fn set_market_conv(&self, conv: StockMarketConv) {
        self.market_conv.set(conv);
    }

    /// Switches financial pivot indicator overlay method.
    pub fn set_pivot_method(&self, method: StockPivotMethod) {
        self.pivot_method.set(method);
    }

    /// Switches Stock overview minimap visibility.
    pub fn set_minimap_mode(&self, mode: ChartMinimapMode) {
        self.minimap_mode.set(mode);
    }

    /// Toggles continuous live tick streaming on the 50K Stock chart.
    pub fn toggle_live_stream(&self) {
        self.live_streaming.update(|v| *v = !*v);
    }

    /// Requests one incremental live OHLCV bar from the domain chart service.
    pub fn step_live_tick(&self) {
        let _ = self.service.push_stock_tick();
    }

    /// Triggers X/Y zoom reset back to the full 50,000-bar span.
    pub fn reset_zoom(&self) {
        self.reset_seq.update(|n| *n += 1);
    }
}
