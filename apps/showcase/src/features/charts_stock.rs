//! Stock 50K Multi-Pane toolbar and streaming control vertical slice.

mod state;

use crate::features::charts_stock_stage::ChartsStockStageFeature;
use crate::features::runtime_bridge::ShowcaseRuntimeBridge;
use crate::services::{
    ChartMinimapMode, ShowcaseServices, StockCandleKind, StockMarketConv, StockPivotMethod,
};
use krui::{component, include_krui, try_use_service, Element, Scope};
use state::ChartsStockState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/charts_stock/view.krui";

/// Stock 50K chart tab component registering live-tick stream toggle with `ShowcaseRuntimeBridge`.
#[component]
pub fn ChartsStockFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let bridge = try_use_service::<ShowcaseRuntimeBridge>().unwrap_or_default();
    let state = ChartsStockState::new(services.charts.clone());

    bridge.set_stock_live_signal(Some(state.live_streaming));
    Scope::current().on_cleanup(move || bridge.set_stock_live_signal(None));

    include_krui!("src/features/charts_stock/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(ChartsStockState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, expect_unit, overlay_methods};
    let st = ChartsStockState::new(services.charts.clone());
    overlay_methods(
        st,
        &[
            ("set_candle_kind", 1),
            ("set_market_conv", 1),
            ("set_pivot_method", 1),
            ("set_minimap_mode", 1),
            ("toggle_live_stream", 0),
            ("step_live_tick", 0),
            ("reset_zoom", 0),
        ],
        |s, name, args| match name {
            "set_candle_kind" => Some(expect_arg::<StockCandleKind>(name, args).map(|v| {
                s.set_candle_kind(v);
                krui::Value::Unit
            })),
            "set_market_conv" => Some(expect_arg::<StockMarketConv>(name, args).map(|v| {
                s.set_market_conv(v);
                krui::Value::Unit
            })),
            "set_pivot_method" => Some(expect_arg::<StockPivotMethod>(name, args).map(|v| {
                s.set_pivot_method(v);
                krui::Value::Unit
            })),
            "set_minimap_mode" => Some(expect_arg::<ChartMinimapMode>(name, args).map(|v| {
                s.set_minimap_mode(v);
                krui::Value::Unit
            })),
            "toggle_live_stream" => Some(expect_unit(name, args).map(|()| {
                s.toggle_live_stream();
                krui::Value::Unit
            })),
            "step_live_tick" => Some(expect_unit(name, args).map(|()| {
                s.step_live_tick();
                krui::Value::Unit
            })),
            "reset_zoom" => Some(expect_unit(name, args).map(|()| {
                s.reset_zoom();
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
