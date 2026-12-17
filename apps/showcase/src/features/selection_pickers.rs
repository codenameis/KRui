//! Date & Time pickers vertical slice wrapping `DatePickerControl` & `TimePickerControl`.

mod state;

use crate::services::ShowcaseServices;
use krui::{component, include_krui, try_use_service, Element};
use krui_ui::{DatePickerControl, TimePickerControl};
use state::SelectionPickersState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/selection_pickers/view.krui";

/// Standalone Date & Time picker stage component.
#[component]
pub fn SelectionPickersFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = SelectionPickersState::new(services.shell.clone());
    include_krui!("src/features/selection_pickers/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(SelectionPickersState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_unit, overlay_methods};
    let st = SelectionPickersState::new(services.shell.clone());
    overlay_methods(
        st,
        &[
            ("cancel_date_picker", 0),
            ("preset_time_morning", 0),
            ("preset_time_afternoon", 0),
            ("preset_time_evening", 0),
        ],
        |s, name, args| match name {
            "cancel_date_picker" => Some(expect_unit(name, args).map(|()| {
                s.cancel_date_picker();
                krui::Value::Unit
            })),
            "preset_time_morning" => Some(expect_unit(name, args).map(|()| {
                s.preset_time_morning();
                krui::Value::Unit
            })),
            "preset_time_afternoon" => Some(expect_unit(name, args).map(|()| {
                s.preset_time_afternoon();
                krui::Value::Unit
            })),
            "preset_time_evening" => Some(expect_unit(name, args).map(|()| {
                s.preset_time_evening();
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
