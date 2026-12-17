//! Slim `#[state_holder]` holding 50K OHLCV chart specs/dataset and `AsyncWatch` live ticks.

use crate::services::{
    chart_color_pack_for_state, LiveOhlcSample, ShowcaseChartDataService, StockMarketConv,
};
use krui::charts::{ChartDataset, ChartSpec, ChartTheme, SeriesId};
use krui::{state_holder, AsyncWatch, ReadSignal, Signal};
use krui_ui::ChartLiveTickBatch;
use std::sync::Arc;

#[state_holder]
pub struct ChartsStockStageState {
    pub spec: Signal<ChartSpec>,
    pub dataset: Signal<ChartDataset>,
    pub theme: Signal<ChartTheme>,
    pub reset_zoom_seq: Signal<u64>,
    pub live_append: Signal<Option<ChartLiveTickBatch>>,
    pub live_tick: AsyncWatch<Option<LiveOhlcSample>>,
    service: Arc<dyn ShowcaseChartDataService>,
}

impl ChartsStockStageState {
    /// Creates [`ChartsStockStageState`] and returns initial Stock 50K series identifiers.
    pub fn new(service: Arc<dyn ShowcaseChartDataService>) -> (Self, [SeriesId; 5]) {
        let sync = service.current_color_pack_event();
        let pack = chart_color_pack_for_state(sync.pack_index, sync.custom_hue);
        let bundle = service.initial_stock_bundle(pack, StockMarketConv::KrJp);
        let live_tick =
            AsyncWatch::from_stream(service.latest_stock_tick(), service.subscribe_stock_ticks());
        let state = Self {
            spec: Signal::new(bundle.spec),
            dataset: Signal::new(bundle.dataset),
            theme: Signal::new(bundle.theme),
            reset_zoom_seq: Signal::new(0),
            live_append: Signal::new(None),
            live_tick,
            service,
        };
        (state, bundle.series_ids)
    }

    /// Returns read-only zoom reset trigger handle for `<Chart2dControl />`.
    #[must_use]
    pub fn reset_seq_arg(&self) -> Option<ReadSignal<u64>> {
        Some(self.reset_zoom_seq.read_only())
    }

    /// Returns read-only live tick append handle for `<Chart2dControl />`.
    #[must_use]
    pub fn live_append_arg(&self) -> Option<ReadSignal<Option<ChartLiveTickBatch>>> {
        Some(self.live_append.read_only())
    }

    /// Returns the injected chart data service reference.
    #[must_use]
    pub fn service_ref(&self) -> &Arc<dyn ShowcaseChartDataService> {
        &self.service
    }
}

/// Converts a pure [`LiveOhlcSample`] into a [`ChartLiveTickBatch`].
#[must_use]
pub fn to_live_batch(s: LiveOhlcSample) -> ChartLiveTickBatch {
    ChartLiveTickBatch {
        seq: s.seq,
        time: s.time,
        open: s.open,
        high: s.high,
        low: s.low,
        close: s.close,
        volume: s.volume,
        bb_upper: s.bb_upper,
        bb_lower: s.bb_lower,
        sma: s.sma,
        ema: s.ema,
        rsi: s.rsi,
    }
}
