//! SplitButton and FAB speed-dial sub-slice.

mod state;

use crate::services::{FabQuickAction, ShowcaseServices, SplitSaveMode};
use krui::{component, include_krui, try_use_service, Element};
use state::ActionsMenusState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/actions_menus/view.krui";

/// Standalone `SplitButton` + `FabMenu` box component.
#[component]
pub fn ActionsMenusFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = ActionsMenusState::new(services.shell.clone());
    include_krui!("src/features/actions_menus/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(ActionsMenusState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, expect_unit, overlay_methods};
    let st = ActionsMenusState::new(services.shell.clone());
    overlay_methods(
        st,
        &[
            ("trigger_split_primary", 0),
            ("toggle_split_menu", 0),
            ("pick_split_mode", 1),
            ("toggle_fab_menu", 0),
            ("pick_fab_action", 1),
        ],
        |s, name, args| match name {
            "trigger_split_primary" => Some(expect_unit(name, args).map(|()| {
                s.trigger_split_primary();
                krui::Value::Unit
            })),
            "toggle_split_menu" => Some(expect_unit(name, args).map(|()| {
                s.toggle_split_menu();
                krui::Value::Unit
            })),
            "pick_split_mode" => Some(expect_arg::<SplitSaveMode>(name, args).map(|m| {
                s.pick_split_mode(m);
                krui::Value::Unit
            })),
            "toggle_fab_menu" => Some(expect_unit(name, args).map(|()| {
                s.toggle_fab_menu();
                krui::Value::Unit
            })),
            "pick_fab_action" => Some(expect_arg::<FabQuickAction>(name, args).map(|a| {
                s.pick_fab_action(a);
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
