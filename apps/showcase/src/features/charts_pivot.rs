//! BI Pivot Studio options toolbar vertical slice.

mod state;

use crate::features::charts_pivot_stage::ChartsPivotStageFeature;
use crate::services::{
    PivotAggKind, PivotColPreset, PivotNormKind, PivotRowPreset, PivotViewKind, ShowcaseServices,
};
use krui::{component, include_krui, try_use_service, Element};
use state::ChartsPivotState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/charts_pivot/view.krui";

/// BI Pivot Studio chart tab component.
#[component]
pub fn ChartsPivotFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = ChartsPivotState::new(services.charts.clone());
    include_krui!("src/features/charts_pivot/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(ChartsPivotState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, overlay_methods};
    let st = ChartsPivotState::new(services.charts.clone());
    overlay_methods(
        st,
        &[
            ("set_row_preset", 1),
            ("set_col_preset", 1),
            ("set_agg", 1),
            ("set_normalize", 1),
            ("set_view", 1),
        ],
        |s, name, args| match name {
            "set_row_preset" => Some(expect_arg::<PivotRowPreset>(name, args).map(|v| {
                s.set_row_preset(v);
                krui::Value::Unit
            })),
            "set_col_preset" => Some(expect_arg::<PivotColPreset>(name, args).map(|v| {
                s.set_col_preset(v);
                krui::Value::Unit
            })),
            "set_agg" => Some(expect_arg::<PivotAggKind>(name, args).map(|v| {
                s.set_agg(v);
                krui::Value::Unit
            })),
            "set_normalize" => Some(expect_arg::<PivotNormKind>(name, args).map(|v| {
                s.set_normalize(v);
                krui::Value::Unit
            })),
            "set_view" => Some(expect_arg::<PivotViewKind>(name, args).map(|v| {
                s.set_view(v);
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
