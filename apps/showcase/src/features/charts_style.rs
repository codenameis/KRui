//! Style Packs & Markers vertical feature slice.

mod state;

use crate::features::charts_style_stages::ChartsStyleStagesFeature;
use crate::services::{
    ChartMinimapMode, ShowcaseServices, StyleCurveKind, StyleMarkerMode, StyleThemePreset,
    StyleTooltipMode,
};
use krui::{component, include_krui, try_use_service, Element};
use state::ChartsStyleState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/charts_style/view.krui";

/// Style Packs chart studio tab component.
#[component]
pub fn ChartsStyleFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = ChartsStyleState::new(services.charts.clone());
    include_krui!("src/features/charts_style/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(ChartsStyleState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, expect_unit, overlay_methods};
    let st = ChartsStyleState::new(services.charts.clone());
    overlay_methods(
        st,
        &[
            ("select_preset", 1),
            ("set_curve", 1),
            ("set_marker_vis", 1),
            ("set_tooltip_mode", 1),
            ("set_minimap_mode", 1),
            ("threshold_down", 0),
            ("threshold_up", 0),
        ],
        |s, name, args| match name {
            "select_preset" => Some(expect_arg::<StyleThemePreset>(name, args).map(|v| {
                s.select_preset(v);
                krui::Value::Unit
            })),
            "set_curve" => Some(expect_arg::<StyleCurveKind>(name, args).map(|v| {
                s.set_curve(v);
                krui::Value::Unit
            })),
            "set_marker_vis" => Some(expect_arg::<StyleMarkerMode>(name, args).map(|v| {
                s.set_marker_vis(v);
                krui::Value::Unit
            })),
            "set_tooltip_mode" => Some(expect_arg::<StyleTooltipMode>(name, args).map(|v| {
                s.set_tooltip_mode(v);
                krui::Value::Unit
            })),
            "set_minimap_mode" => Some(expect_arg::<ChartMinimapMode>(name, args).map(|v| {
                s.set_minimap_mode(v);
                krui::Value::Unit
            })),
            "threshold_down" => Some(expect_unit(name, args).map(|()| {
                s.threshold_down();
                krui::Value::Unit
            })),
            "threshold_up" => Some(expect_unit(name, args).map(|()| {
                s.threshold_up();
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
