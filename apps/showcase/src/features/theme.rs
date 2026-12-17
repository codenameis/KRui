//! Pure-CSS ThemePack and color-scheme controls vertical slice.

mod state;

use crate::services::{ColorSchemeMode, ShowcaseServices, ThemePack};
use krui::{component, include_krui, try_use_service, Element};
use state::ThemeState;

/// Primary TOC theme picker template path relative to `apps/showcase`.
pub const VIEW_REL_PATH: &str = "src/features/theme/view.krui";
/// Rail theme/scheme/motion controls template path relative to `apps/showcase`.
pub const RAIL_VIEW_REL_PATH: &str = "src/features/theme/rail_view.krui";

/// Standalone TOC ThemePack switcher (`Material 3` / `Tailwind v4`).
#[component]
pub fn ThemeFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = ThemeState::new(services.shell.clone());
    include_krui!("src/features/theme/view.krui")
}

/// Standalone rail bottom theme/scheme/motion controls sharing [`ThemeState`].
#[component]
pub fn ThemeRailFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = ThemeState::new(services.shell.clone());
    include_krui!("src/features/theme/rail_view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(ThemeState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, expect_unit, overlay_methods};
    let st = ThemeState::new(services.shell.clone());
    overlay_methods(
        st,
        &[
            ("select_theme", 1),
            ("cycle_color_scheme_mode", 0),
            ("toggle_dark_mode", 0),
            ("toggle_animations_paused", 0),
        ],
        |s, name, args| match name {
            "select_theme" => Some(expect_arg::<ThemePack>(name, args).map(|p| {
                s.select_theme(p);
                krui::Value::Unit
            })),
            "cycle_color_scheme_mode" => Some(expect_unit(name, args).map(|()| {
                s.cycle_color_scheme_mode();
                krui::Value::Unit
            })),
            "toggle_dark_mode" => Some(expect_unit(name, args).map(|()| {
                s.toggle_dark_mode();
                krui::Value::Unit
            })),
            "toggle_animations_paused" => Some(expect_unit(name, args).map(|()| {
                s.toggle_animations_paused();
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
