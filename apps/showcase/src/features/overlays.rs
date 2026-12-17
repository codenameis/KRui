//! Mutually exclusive Top-Layer modal overlays vertical feature slice.

mod state;

use crate::features::catalog_search::CatalogSearchFeature;
use crate::services::{ActiveOverlay, DrawerSection, ShowcaseServices};
use krui::{component, include_krui, try_use_service, Element};
use state::OverlayState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/overlays/view.krui";

/// Standalone global overlay scrim & modal host component.
#[component]
pub fn OverlaysFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = OverlayState::new(services.shell.clone());
    include_krui!("src/features/overlays/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(OverlayState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, expect_unit, overlay_methods};
    let st = OverlayState::new(services.shell.clone());
    overlay_methods(
        st,
        &[
            ("open", 1),
            ("close", 0),
            ("confirm_dialog", 0),
            ("copy_theme_tokens", 0),
            ("pick_modal_drawer_item", 1),
        ],
        |s, name, args| match name {
            "open" => Some(expect_arg::<ActiveOverlay>(name, args).map(|v| {
                s.open(v);
                krui::Value::Unit
            })),
            "close" => Some(expect_unit(name, args).map(|()| {
                s.close();
                krui::Value::Unit
            })),
            "confirm_dialog" => Some(expect_unit(name, args).map(|()| {
                s.confirm_dialog();
                krui::Value::Unit
            })),
            "copy_theme_tokens" => Some(expect_unit(name, args).map(|()| {
                s.copy_theme_tokens();
                krui::Value::Unit
            })),
            "pick_modal_drawer_item" => Some(expect_arg::<DrawerSection>(name, args).map(|sec| {
                s.pick_modal_drawer_item(sec);
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
