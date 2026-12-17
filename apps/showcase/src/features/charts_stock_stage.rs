//! Stock 50K `Chart2dControl` host stage sub-slice.

mod state;

use crate::services::{
    chart_color_pack_for_state, ChartMinimapMode, ShowcaseChartDataService, ShowcaseServices,
    StockCandleKind, StockMarketConv, StockPivotMethod,
};
use krui::charts::{MarketConvention, SeriesId};
use krui::{
    batch, component, include_krui, try_use_service, AsyncWatch, Effect, Element, ReadSignal,
};
use krui_ui::Chart2dControl;
use state::{to_live_batch, ChartsStockStageState};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/charts_stock_stage/view.krui";

/// Standalone 50K OHLCV chart stage wrapping [`Chart2dControl`].
#[component]
pub fn ChartsStockStageFeature(
    #[prop] candle_kind: ReadSignal<StockCandleKind>,
    #[prop] market_conv: ReadSignal<StockMarketConv>,
    #[prop] pivot_method: ReadSignal<StockPivotMethod>,
    #[prop] minimap_mode: ReadSignal<ChartMinimapMode>,
    #[prop] reset_seq: ReadSignal<u64>,
) -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let (state, series_ids) = ChartsStockStageState::new(services.charts.clone());

    wire_color_sync(&state);
    wire_option_effects(
        &state,
        series_ids,
        candle_kind,
        market_conv,
        pivot_method,
        minimap_mode,
    );
    wire_zoom_and_live(&state, reset_seq);

    include_krui!("src/features/charts_stock_stage/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(ChartsStockStageState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    let (st, _) = ChartsStockStageState::new(services.charts.clone());
    std::rc::Rc::new(st)
}

fn wire_color_sync(state: &ChartsStockStageState) {
    let svc = state.service_ref().clone();
    let sync_watch = AsyncWatch::from_stream(
        svc.current_color_pack_event(),
        svc.subscribe_color_pack_sync(),
    );
    let theme_sig = state.theme;
    let first = Rc::new(Cell::new(true));
    Effect::new(move || {
        let ev = sync_watch.get();
        if first.replace(false) {
            return;
        }
        let pack = chart_color_pack_for_state(ev.pack_index, ev.custom_hue);
        let next_theme = theme_sig.get_untracked().with_color_pack(pack);
        theme_sig.set(next_theme);
    });
}

fn wire_option_effects(
    state: &ChartsStockStageState,
    series_ids: [SeriesId; 5],
    candle_kind: ReadSignal<StockCandleKind>,
    market_conv: ReadSignal<StockMarketConv>,
    pivot_method: ReadSignal<StockPivotMethod>,
    minimap_mode: ReadSignal<ChartMinimapMode>,
) {
    let svc: Arc<dyn ShowcaseChartDataService> = state.service_ref().clone();
    let spec_sig = state.spec;
    let theme_sig = state.theme;
    let first = Rc::new(Cell::new(true));
    Effect::new(move || {
        let ck = candle_kind.get();
        let mc = market_conv.get();
        let pm = pivot_method.get();
        let mm = minimap_mode.get();
        if first.replace(false) {
            return;
        }
        let conv = match mc {
            StockMarketConv::KrJp => MarketConvention::KrJp,
            StockMarketConv::UsEu => MarketConvention::UsEu,
        };
        let next_theme = theme_sig.get_untracked().with_market_convention(conv);
        let next_spec = svc.build_stock_spec(series_ids, ck, pm, mm, &next_theme);
        batch(move || {
            theme_sig.set(next_theme);
            spec_sig.set(next_spec);
        });
    });
}

fn wire_zoom_and_live(state: &ChartsStockStageState, reset_seq: ReadSignal<u64>) {
    let zoom_sig = state.reset_zoom_seq;
    Effect::new(move || {
        zoom_sig.set(reset_seq.get());
    });

    let live_watch = state.live_tick;
    let append_sig = state.live_append;
    let last_seq = Rc::new(Cell::new(0u64));
    Effect::new(move || {
        let Some(sample) = live_watch.get() else {
            return;
        };
        if sample.seq > last_seq.get() {
            last_seq.set(sample.seq);
            append_sig.set(Some(to_live_batch(sample)));
        }
    });
}
