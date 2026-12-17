//! Text Inputs and Inline Catalog Search vertical slice.

mod state;

use crate::features::catalog_search::CatalogSearchFeature;
use krui::{component, include_krui, Element};
use state::TextInputsState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/text_inputs/view.krui";

/// Text Inputs panel mounting shared two-way `TextField`s and `<CatalogSearchFeature />`.
#[component]
pub fn TextInputsFeature() -> Element {
    let state = TextInputsState::default();
    include_krui!("src/features/text_inputs/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(TextInputsState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry() -> krui::RegistryRef {
    std::rc::Rc::new(TextInputsState::default())
}
