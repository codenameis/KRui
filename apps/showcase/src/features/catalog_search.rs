//! M3 Catalog search vertical feature slice backed by `AsyncQuery`.

mod state;

use crate::services::ShowcaseServices;
use krui::{component, include_krui, try_use_service, Element};
use state::CatalogSearchState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/catalog_search/view.krui";

/// Standalone component catalog search (`SearchBar` + `SearchView`).
#[component]
pub fn CatalogSearchFeature(#[prop(default)] modal: bool) -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = CatalogSearchState::new(services.catalog.clone(), modal);
    include_krui!("src/features/catalog_search/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(CatalogSearchState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, expect_unit, overlay_methods};
    use crate::services::ComponentCategory;
    let st = CatalogSearchState::new(services.catalog.clone(), false);
    overlay_methods(
        st,
        &[
            ("on_search_input", 1),
            ("clear_search", 0),
            ("dismiss_modal", 0),
            ("pick_category", 1),
        ],
        |s, name, args| match name {
            "on_search_input" => Some(expect_arg::<String>(name, args).map(|v| {
                s.on_search_input(v);
                krui::Value::Unit
            })),
            "clear_search" => Some(expect_unit(name, args).map(|()| {
                s.clear_search();
                krui::Value::Unit
            })),
            "dismiss_modal" => Some(expect_unit(name, args).map(|()| {
                s.dismiss_modal();
                krui::Value::Unit
            })),
            "pick_category" => Some(expect_arg::<ComponentCategory>(name, args).map(|c| {
                s.pick_category(c);
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
