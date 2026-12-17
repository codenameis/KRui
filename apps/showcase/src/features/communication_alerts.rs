//! SnackbarControl and Tooltip alerts vertical slice.

mod state;

use crate::services::ShowcaseServices;
use krui::{component, include_krui, try_use_service, Element};
use krui_ui::SnackbarControl;
use state::CommunicationAlertsState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/communication_alerts/view.krui";

/// Standalone Snackbar + Tooltip communication stage component.
#[component]
pub fn CommunicationAlertsFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = CommunicationAlertsState::new(services.shell.clone());
    include_krui!("src/features/communication_alerts/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(
        CommunicationAlertsState::preview_registry(),
    ))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_unit, overlay_methods};
    let st = CommunicationAlertsState::new(services.shell.clone());
    overlay_methods(
        st,
        &[
            ("reopen_snackbar", 0),
            ("on_snackbar_action", 0),
            ("on_snackbar_dismiss", 0),
            ("toggle_rich_tooltip", 0),
        ],
        |s, name, args| match name {
            "reopen_snackbar" => Some(expect_unit(name, args).map(|()| {
                s.reopen_snackbar();
                krui::Value::Unit
            })),
            "on_snackbar_action" => Some(expect_unit(name, args).map(|()| {
                s.on_snackbar_action();
                krui::Value::Unit
            })),
            "on_snackbar_dismiss" => Some(expect_unit(name, args).map(|()| {
                s.on_snackbar_dismiss();
                krui::Value::Unit
            })),
            "toggle_rich_tooltip" => Some(expect_unit(name, args).map(|()| {
                s.toggle_rich_tooltip();
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
