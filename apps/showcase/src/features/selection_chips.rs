//! M3 Selection chips strip sub-slice.

mod state;

use crate::services::ShowcaseServices;
use krui::{component, include_krui, try_use_service, Element};
use state::SelectionChipsState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/selection_chips/view.krui";

/// Standalone Assist/Filter/Input/Suggestion Chips stage component.
#[component]
pub fn SelectionChipsFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = SelectionChipsState::new(services.shell.clone());
    include_krui!("src/features/selection_chips/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(SelectionChipsState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_unit, overlay_methods};
    let st = SelectionChipsState::new(services.shell.clone());
    overlay_methods(
        st,
        &[
            ("toggle_chip_a11y", 0),
            ("toggle_chip_ime", 0),
            ("remove_input_chip", 0),
            ("restore_input_chip", 0),
            ("record_assist_chip", 0),
            ("select_material_theme", 0),
        ],
        |s, name, args| match name {
            "toggle_chip_a11y" => Some(expect_unit(name, args).map(|()| {
                s.toggle_chip_a11y();
                krui::Value::Unit
            })),
            "toggle_chip_ime" => Some(expect_unit(name, args).map(|()| {
                s.toggle_chip_ime();
                krui::Value::Unit
            })),
            "remove_input_chip" => Some(expect_unit(name, args).map(|()| {
                s.remove_input_chip();
                krui::Value::Unit
            })),
            "restore_input_chip" => Some(expect_unit(name, args).map(|()| {
                s.restore_input_chip();
                krui::Value::Unit
            })),
            "record_assist_chip" => Some(expect_unit(name, args).map(|()| {
                s.record_assist_chip();
                krui::Value::Unit
            })),
            "select_material_theme" => Some(expect_unit(name, args).map(|()| {
                s.select_material_theme();
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
