//! M3 Containment showcase vertical slice hosting `CarouselControl`.

mod state;

use crate::features::runtime_bridge::ShowcaseRuntimeBridge;
use crate::services::{ActiveOverlay, ShowcaseCardKind, ShowcaseServices};
use krui::{component, include_krui, try_use_service, Element, Scope};
use krui_ui::CarouselControl;
use state::ContainmentState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/containment/view.krui";

/// Containment showcase panel (`Card`, `CarouselControl`, `List`, MICL disclosure/dialog).
#[component]
pub fn ContainmentFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let bridge = try_use_service::<ShowcaseRuntimeBridge>().unwrap_or_default();
    let state = ContainmentState::new(services.shell.clone());
    bridge.set_carousel_drag_signal(Some(state.carousel_drag_px));
    Scope::current().on_cleanup(move || bridge.set_carousel_drag_signal(None));
    include_krui!("src/features/containment/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(ContainmentState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, expect_unit, overlay_methods};
    let st = ContainmentState::new(services.shell.clone());
    overlay_methods(
        st,
        &[
            ("select_card", 1),
            ("toggle_micl_dialog", 0),
            ("open_overlay", 1),
            ("record_card_more", 0),
        ],
        |s, name, args| match name {
            "select_card" => Some(expect_arg::<ShowcaseCardKind>(name, args).map(|k| {
                s.select_card(k);
                krui::Value::Unit
            })),
            "toggle_micl_dialog" => Some(expect_unit(name, args).map(|()| {
                s.toggle_micl_dialog();
                krui::Value::Unit
            })),
            "open_overlay" => Some(expect_arg::<ActiveOverlay>(name, args).map(|o| {
                s.open_overlay(o);
                krui::Value::Unit
            })),
            "record_card_more" => Some(expect_unit(name, args).map(|()| {
                s.record_card_more();
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
