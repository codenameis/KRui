//! Charts Studio top-level router vertical slice.

mod state;

use crate::features::charts_3d::Charts3dFeature;
use crate::features::charts_pivot::ChartsPivotFeature;
use crate::features::charts_stock::ChartsStockFeature;
use crate::features::charts_style::ChartsStyleFeature;
use crate::services::{ChartDemoTab, ShowcaseServices};
use krui::{component, include_krui, try_use_service, Element};
use state::ChartsNavState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/charts_nav/view.krui";

/// Charts Studio page container routing Stock 50K, Style Packs, BI Pivot, and 3D Charts.
#[component]
pub fn ChartsNavFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = ChartsNavState::new(services.shell.clone());
    include_krui!("src/features/charts_nav/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(ChartsNavState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, overlay_methods};
    let st = ChartsNavState::new(services.shell.clone());
    overlay_methods(st, &[("set_tab", 1)], |s, name, args| match name {
        "set_tab" => Some(expect_arg::<ChartDemoTab>(name, args).map(|t| {
            s.set_tab(t);
            krui::Value::Unit
        })),
        _ => None,
    })
}
