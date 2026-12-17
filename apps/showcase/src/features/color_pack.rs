//! CSS Color Pack swatch grid vertical feature slice.

mod state;

use crate::services::ShowcaseServices;
use krui::{component, include_krui, try_use_service, Element};
use state::ColorPackState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/color_pack/view.krui";

/// Standalone TOC color-pack picker component.
#[component]
pub fn ColorPackFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = ColorPackState::new(services.shell.clone());
    include_krui!("src/features/color_pack/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(ColorPackState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, overlay_methods};
    let st = ColorPackState::new(services.shell.clone());
    overlay_methods(
        st,
        &[("select_color_pack", 1)],
        |s, name, args| match name {
            "select_color_pack" => Some(expect_arg::<i32>(name, args).map(|idx| {
                s.select_color_pack(idx);
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
