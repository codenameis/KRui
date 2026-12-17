//! Components page category switcher vertical slice.

mod state;

use crate::features::actions::ActionsFeature;
use crate::features::communication::CommunicationFeature;
use crate::features::containment::ContainmentFeature;
use crate::features::navigation::NavigationFeature;
use crate::features::selection_toggles::SelectionFeature;
use crate::features::text_inputs::TextInputsFeature;
use crate::services::{ComponentCategory, ShowcaseServices};
use krui::{component, include_krui, try_use_service, Element};
use state::ComponentsPageState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/components_page/view.krui";

/// Components page router rendering the 6 Material 3 / Tailwind UI Kit category tabs.
#[component]
pub fn ComponentsPageFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = ComponentsPageState::new(services.shell.clone());
    include_krui!("src/features/components_page/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(ComponentsPageState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, overlay_methods};
    let st = ComponentsPageState::new(services.shell.clone());
    overlay_methods(st, &[("select_category", 1)], |s, name, args| match name {
        "select_category" => Some(expect_arg::<ComponentCategory>(name, args).map(|c| {
            s.select_category(c);
            krui::Value::Unit
        })),
        _ => None,
    })
}
