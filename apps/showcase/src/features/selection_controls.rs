//! Selection Radio, Select, and Slider controls vertical slice.

mod state;

use krui::{component, include_krui, Element};
use state::SelectionControlsState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/selection_controls/view.krui";

/// Standalone RadioButtons + SelectField + SliderField box component.
#[component]
pub fn SelectionControlsFeature() -> Element {
    let state = SelectionControlsState::default();
    include_krui!("src/features/selection_controls/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(SelectionControlsState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry() -> krui::RegistryRef {
    std::rc::Rc::new(SelectionControlsState::default())
}
