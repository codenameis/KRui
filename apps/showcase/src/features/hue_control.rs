//! Custom OKLCH Hue selector vertical feature slice.

mod state;

use crate::services::{SeedHuePreset, ShowcaseServices};
use krui::{component, include_krui, try_use_service, Element};
use state::HueControlState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/hue_control/view.krui";

/// Standalone Custom OKLCH Hue control panel component.
#[component]
pub fn HueControlFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = HueControlState::new(services.shell.clone());
    include_krui!("src/features/hue_control/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(HueControlState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, expect_unit, overlay_methods};
    let st = HueControlState::new(services.shell.clone());
    overlay_methods(
        st,
        &[
            ("on_seed_hue_input", 1),
            ("prev_custom_seed_hue", 0),
            ("next_custom_seed_hue", 0),
            ("apply_hue_preset", 1),
        ],
        |s, name, args| match name {
            "on_seed_hue_input" => Some(expect_arg::<String>(name, args).map(|v| {
                s.on_seed_hue_input(v);
                krui::Value::Unit
            })),
            "prev_custom_seed_hue" => Some(expect_unit(name, args).map(|()| {
                s.prev_custom_seed_hue();
                krui::Value::Unit
            })),
            "next_custom_seed_hue" => Some(expect_unit(name, args).map(|()| {
                s.next_custom_seed_hue();
                krui::Value::Unit
            })),
            "apply_hue_preset" => Some(expect_arg::<SeedHuePreset>(name, args).map(|p| {
                s.apply_hue_preset(p);
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
