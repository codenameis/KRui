//! Primary Tabs sub-slice inside `Navigation`.

mod state;

use crate::services::{NavTabKind, ShowcaseServices};
use krui::{component, include_krui, try_use_service, Element};
use state::NavigationTabsState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/navigation_tabs/view.krui";

/// Standalone Primary Tabs showcase component.
#[component]
pub fn NavigationTabsFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = NavigationTabsState::new(services.shell.clone());
    include_krui!("src/features/navigation_tabs/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(NavigationTabsState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, overlay_methods};
    let st = NavigationTabsState::new(services.shell.clone());
    overlay_methods(st, &[("set_active_tab", 1)], |s, name, args| match name {
        "set_active_tab" => Some(expect_arg::<NavTabKind>(name, args).map(|t| {
            s.set_active_tab(t);
            krui::Value::Unit
        })),
        _ => None,
    })
}
