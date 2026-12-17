//! Communication badges, linear progress, and spinner vertical slice.

mod state;

use crate::features::communication_alerts::CommunicationAlertsFeature;
use krui::{component, include_krui, Element};
use state::CommunicationState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/communication/view.krui";

/// Communication showcase panel mounting `<CommunicationAlertsFeature />`.
#[component]
pub fn CommunicationFeature() -> Element {
    let state = CommunicationState::default();
    include_krui!("src/features/communication/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(CommunicationState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry() -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, expect_unit, overlay_methods};
    let st = CommunicationState::default();
    overlay_methods(
        st,
        &[
            ("bump_badge", 0),
            ("step_progress", 1),
            ("toggle_spinner", 0),
        ],
        |s, name, args| match name {
            "bump_badge" => Some(expect_unit(name, args).map(|()| {
                s.bump_badge();
                krui::Value::Unit
            })),
            "step_progress" => Some(expect_arg::<bool>(name, args).map(|inc| {
                s.step_progress(inc);
                krui::Value::Unit
            })),
            "toggle_spinner" => Some(expect_unit(name, args).map(|()| {
                s.toggle_spinner();
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
