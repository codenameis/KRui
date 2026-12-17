//! 3D Surface / Bars / Scatter option toolbar vertical slice.

mod state;

use crate::features::charts_3d_stage::Charts3dStageFeature;
use crate::services::{
    Chart3dCameraPreset, Chart3dColormapKind, Chart3dModeKind, ShowcaseServices,
};
use krui::{component, include_krui, try_use_service, Element};
use state::Charts3dState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/charts_3d/view.krui";

/// 3D Charts studio tab component.
#[component]
pub fn Charts3dFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = Charts3dState::new(services.charts.clone());
    include_krui!("src/features/charts_3d/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(Charts3dState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, expect_unit, overlay_methods};
    let st = Charts3dState::new(services.charts.clone());
    overlay_methods(
        st,
        &[
            ("set_kind", 1),
            ("set_colormap", 1),
            ("toggle_wireframe", 0),
            ("toggle_contours", 0),
            ("toggle_floor_map", 0),
            ("set_camera", 1),
        ],
        |s, name, args| match name {
            "set_kind" => Some(expect_arg::<Chart3dModeKind>(name, args).map(|v| {
                s.set_kind(v);
                krui::Value::Unit
            })),
            "set_colormap" => Some(expect_arg::<Chart3dColormapKind>(name, args).map(|v| {
                s.set_colormap(v);
                krui::Value::Unit
            })),
            "toggle_wireframe" => Some(expect_unit(name, args).map(|()| {
                s.toggle_wireframe();
                krui::Value::Unit
            })),
            "toggle_contours" => Some(expect_unit(name, args).map(|()| {
                s.toggle_contours();
                krui::Value::Unit
            })),
            "toggle_floor_map" => Some(expect_unit(name, args).map(|()| {
                s.toggle_floor_map();
                krui::Value::Unit
            })),
            "set_camera" => Some(expect_arg::<Chart3dCameraPreset>(name, args).map(|v| {
                s.set_camera(v);
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
