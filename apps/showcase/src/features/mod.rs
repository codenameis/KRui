//! Vertical & horizontal slim feature slices implementing KRui's 4-layer presenter architecture.

pub mod actions;
pub mod actions_menus;
pub mod catalog_search;
pub mod charts_3d;
pub mod charts_3d_stage;
pub mod charts_nav;
pub mod charts_pivot;
pub mod charts_pivot_stage;
pub mod charts_stock;
pub mod charts_stock_stage;
pub mod charts_style;
pub mod charts_style_stages;
pub mod color_pack;
pub mod communication;
pub mod communication_alerts;
pub mod components_page;
pub mod containment;
pub mod hue_control;
pub mod navigation;
pub mod navigation_tabs;
pub mod overlays;
pub mod runtime_bridge;
pub mod selection_chips;
pub mod selection_controls;
pub mod selection_pickers;
pub mod selection_toggles;
pub mod shell;
pub mod text_inputs;
pub mod theme;
pub mod viewport_3d;
pub mod viewport_3d_stage;

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
mod preview_support;

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub mod preview_registry;

pub use runtime_bridge::{ShowcaseRuntimeBridge, Viewport3dHostHandles};
pub use shell::{showcase_root_element, ShowcaseRoot};

/// Descriptor for service-free build & integration preflight of a vertical slice `.krui` view.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub struct SlicePreflightSpec {
    pub name: &'static str,
    pub view_rel_path: &'static str,
    pub build_registry: fn() -> Result<krui::RegistryRef, String>,
}

/// Lists all vertical/horizontal showcase slice views paired with their service-free `preview_registry()`.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
#[must_use]
pub fn all_slice_preflight_specs() -> Vec<SlicePreflightSpec> {
    let mut specs = Vec::with_capacity(31);
    specs.extend(core_slice_specs());
    specs.extend(component_slice_specs());
    specs.extend(chart_and_3d_slice_specs());
    specs
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
fn core_slice_specs() -> [SlicePreflightSpec; 8] {
    [
        spec("shell", shell::VIEW_REL_PATH, shell::preview_registry),
        spec("theme", theme::VIEW_REL_PATH, theme::preview_registry),
        spec(
            "theme_rail",
            theme::RAIL_VIEW_REL_PATH,
            theme::preview_registry,
        ),
        spec(
            "color_pack",
            color_pack::VIEW_REL_PATH,
            color_pack::preview_registry,
        ),
        spec(
            "hue_control",
            hue_control::VIEW_REL_PATH,
            hue_control::preview_registry,
        ),
        spec(
            "catalog_search",
            catalog_search::VIEW_REL_PATH,
            catalog_search::preview_registry,
        ),
        spec(
            "overlays",
            overlays::VIEW_REL_PATH,
            overlays::preview_registry,
        ),
        spec(
            "components_page",
            components_page::VIEW_REL_PATH,
            components_page::preview_registry,
        ),
    ]
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
fn component_slice_specs() -> [SlicePreflightSpec; 12] {
    [
        spec("actions", actions::VIEW_REL_PATH, actions::preview_registry),
        spec(
            "actions_menus",
            actions_menus::VIEW_REL_PATH,
            actions_menus::preview_registry,
        ),
        spec(
            "communication",
            communication::VIEW_REL_PATH,
            communication::preview_registry,
        ),
        spec(
            "communication_alerts",
            communication_alerts::VIEW_REL_PATH,
            communication_alerts::preview_registry,
        ),
        spec(
            "containment",
            containment::VIEW_REL_PATH,
            containment::preview_registry,
        ),
        spec(
            "navigation",
            navigation::VIEW_REL_PATH,
            navigation::preview_registry,
        ),
        spec(
            "navigation_tabs",
            navigation_tabs::VIEW_REL_PATH,
            navigation_tabs::preview_registry,
        ),
        spec(
            "selection_toggles",
            selection_toggles::VIEW_REL_PATH,
            selection_toggles::preview_registry,
        ),
        spec(
            "selection_controls",
            selection_controls::VIEW_REL_PATH,
            selection_controls::preview_registry,
        ),
        spec(
            "selection_chips",
            selection_chips::VIEW_REL_PATH,
            selection_chips::preview_registry,
        ),
        spec(
            "selection_pickers",
            selection_pickers::VIEW_REL_PATH,
            selection_pickers::preview_registry,
        ),
        spec(
            "text_inputs",
            text_inputs::VIEW_REL_PATH,
            text_inputs::preview_registry,
        ),
    ]
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
fn chart_and_3d_slice_specs() -> [SlicePreflightSpec; 11] {
    [
        spec(
            "viewport_3d",
            viewport_3d::VIEW_REL_PATH,
            viewport_3d::preview_registry,
        ),
        spec(
            "viewport_3d_stage",
            viewport_3d_stage::VIEW_REL_PATH,
            viewport_3d_stage::preview_registry,
        ),
        spec(
            "charts_nav",
            charts_nav::VIEW_REL_PATH,
            charts_nav::preview_registry,
        ),
        spec(
            "charts_stock",
            charts_stock::VIEW_REL_PATH,
            charts_stock::preview_registry,
        ),
        spec(
            "charts_stock_stage",
            charts_stock_stage::VIEW_REL_PATH,
            charts_stock_stage::preview_registry,
        ),
        spec(
            "charts_style",
            charts_style::VIEW_REL_PATH,
            charts_style::preview_registry,
        ),
        spec(
            "charts_style_stages",
            charts_style_stages::VIEW_REL_PATH,
            charts_style_stages::preview_registry,
        ),
        spec(
            "charts_pivot",
            charts_pivot::VIEW_REL_PATH,
            charts_pivot::preview_registry,
        ),
        spec(
            "charts_pivot_stage",
            charts_pivot_stage::VIEW_REL_PATH,
            charts_pivot_stage::preview_registry,
        ),
        spec(
            "charts_3d",
            charts_3d::VIEW_REL_PATH,
            charts_3d::preview_registry,
        ),
        spec(
            "charts_3d_stage",
            charts_3d_stage::VIEW_REL_PATH,
            charts_3d_stage::preview_registry,
        ),
    ]
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
const fn spec(
    name: &'static str,
    view_rel_path: &'static str,
    build_registry: fn() -> Result<krui::RegistryRef, String>,
) -> SlicePreflightSpec {
    SlicePreflightSpec {
        name,
        view_rel_path,
        build_registry,
    }
}
