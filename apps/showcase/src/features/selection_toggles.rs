//! M3 Selection showcase root panel combining Toggles, Controls, Chips, and Pickers.

mod state;

use crate::features::selection_chips::SelectionChipsFeature;
use crate::features::selection_controls::SelectionControlsFeature;
use crate::features::selection_pickers::SelectionPickersFeature;
use krui::{component, include_krui, Element};
use state::SelectionTogglesState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/selection_toggles/view.krui";

/// Selection showcase panel hosting Checkboxes, Switches, Radios, Sliders, Chips, and Pickers.
#[component]
pub fn SelectionFeature() -> Element {
    let state = SelectionTogglesState::default();
    include_krui!("src/features/selection_toggles/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(SelectionTogglesState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry() -> krui::RegistryRef {
    use crate::features::preview_support::{expect_unit, overlay_methods};
    let st = SelectionTogglesState::default();
    overlay_methods(
        st,
        &[("toggle_switch_dark", 0), ("toggle_switch_haptic", 0)],
        |s, name, args| match name {
            "toggle_switch_dark" => Some(expect_unit(name, args).map(|()| {
                s.toggle_switch_dark();
                krui::Value::Unit
            })),
            "toggle_switch_haptic" => Some(expect_unit(name, args).map(|()| {
                s.toggle_switch_haptic();
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
