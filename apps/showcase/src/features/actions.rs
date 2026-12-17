//! M3 Actions showcase vertical feature slice.

mod state;

use crate::features::actions_menus::ActionsMenusFeature;
use crate::services::{DemoActionKind, DensityMode, ShowcaseServices};
use krui::{component, include_krui, try_use_service, Element};
use state::ActionsState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/actions/view.krui";

/// Actions showcase panel (`Button`, `Fab`, `IconButton`, `SegmentedButton`, `<ActionsMenusFeature />`).
#[component]
pub fn ActionsFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = ActionsState::new(services.shell.clone());
    include_krui!("src/features/actions/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(ActionsState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, expect_unit, overlay_methods};
    let st = ActionsState::new(services.shell.clone());
    overlay_methods(
        st,
        &[
            ("record_action", 1),
            ("toggle_fav", 0),
            ("toggle_bookmark", 0),
            ("set_density", 1),
        ],
        |s, name, args| match name {
            "record_action" => Some(expect_arg::<DemoActionKind>(name, args).map(|k| {
                s.record_action(k);
                krui::Value::Unit
            })),
            "toggle_fav" => Some(expect_unit(name, args).map(|()| {
                s.toggle_fav();
                krui::Value::Unit
            })),
            "toggle_bookmark" => Some(expect_unit(name, args).map(|()| {
                s.toggle_bookmark();
                krui::Value::Unit
            })),
            "set_density" => Some(expect_arg::<DensityMode>(name, args).map(|d| {
                s.set_density(d);
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
