//! Root [`ShowcaseRoot`] composition shell providing services and host bridge to all slices.

mod state;

use crate::features::charts_nav::ChartsNavFeature;
use crate::features::color_pack::ColorPackFeature;
use crate::features::components_page::ComponentsPageFeature;
use crate::features::hue_control::HueControlFeature;
use crate::features::overlays::OverlaysFeature;
use crate::features::runtime_bridge::ShowcaseRuntimeBridge;
use crate::features::theme::{ThemeFeature, ThemeRailFeature};
use crate::features::viewport_3d::Viewport3dFeature;
use crate::services::{ShowcasePage, ShowcaseServices};
use krui::{component, include_krui, provide_service, Element, KruiComponent};
use state::ShellState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/shell/view.krui";

/// Builds [`ShowcaseRoot`] directly as the top-level document fragment so `shell/view.krui`
/// executes with `__is_top_mount == true` and applies `krui://preset/unstyled` + stylesheets.
pub fn showcase_root_element(services: ShowcaseServices, bridge: ShowcaseRuntimeBridge) -> Element {
    let props = ShowcaseRoot::__krui_props_builder()
        .services(services)
        .bridge(bridge)
        .build_props();
    <ShowcaseRoot as KruiComponent>::render_with_props(props)
}

/// Root Track 2 composition component providing pure domain services & GPU bridge to all slices.
#[component]
pub fn ShowcaseRoot(
    #[prop] services: ShowcaseServices,
    #[prop] bridge: ShowcaseRuntimeBridge,
) -> Element {
    provide_service(services.clone());
    provide_service(bridge);
    let state = ShellState::new(services.shell.clone());
    include_krui!("src/features/shell/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(ShellState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, expect_unit, overlay_methods};
    let st = ShellState::new(services.shell.clone());
    overlay_methods(
        st,
        &[("select_page", 1), ("open_search", 0), ("hide_to_tray", 0)],
        |s, name, args| match name {
            "select_page" => Some(expect_arg::<ShowcasePage>(name, args).map(|p| {
                s.select_page(p);
                krui::Value::Unit
            })),
            "open_search" => Some(expect_unit(name, args).map(|()| {
                s.open_search();
                krui::Value::Unit
            })),
            "hide_to_tray" => Some(expect_unit(name, args).map(|()| {
                s.hide_to_tray();
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
