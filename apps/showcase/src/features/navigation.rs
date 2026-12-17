//! M3 Navigation showcase vertical slice.

mod state;

use crate::features::navigation_tabs::NavigationTabsFeature;
use crate::services::{
    ActiveOverlay, BottomNavDest, DemoActionKind, DrawerSection, NavMenuPreset, ShowcaseServices,
};
use krui::{component, include_krui, try_use_service, Element};
use state::NavigationDemoState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/navigation/view.krui";

/// Navigation showcase panel mounting AppBars, Menu, Rail, Drawer, NavigationBar, and Tabs.
#[component]
pub fn NavigationFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = NavigationDemoState::new(services.shell.clone());
    include_krui!("src/features/navigation/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(NavigationDemoState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, expect_unit, overlay_methods};
    let st = NavigationDemoState::new(services.shell.clone());
    overlay_methods(
        st,
        &[
            ("set_bottom_nav", 1),
            ("set_drawer_item", 1),
            ("toggle_nav_menu", 0),
            ("pick_nav_menu_item", 1),
            ("open_overlay", 1),
            ("record_toolbar_action", 1),
        ],
        |s, name, args| match name {
            "set_bottom_nav" => Some(expect_arg::<BottomNavDest>(name, args).map(|d| {
                s.set_bottom_nav(d);
                krui::Value::Unit
            })),
            "set_drawer_item" => Some(expect_arg::<DrawerSection>(name, args).map(|sec| {
                s.set_drawer_item(sec);
                krui::Value::Unit
            })),
            "toggle_nav_menu" => Some(expect_unit(name, args).map(|()| {
                s.toggle_nav_menu();
                krui::Value::Unit
            })),
            "pick_nav_menu_item" => Some(expect_arg::<NavMenuPreset>(name, args).map(|p| {
                s.pick_nav_menu_item(p);
                krui::Value::Unit
            })),
            "open_overlay" => Some(expect_arg::<ActiveOverlay>(name, args).map(|o| {
                s.open_overlay(o);
                krui::Value::Unit
            })),
            "record_toolbar_action" => Some(expect_arg::<DemoActionKind>(name, args).map(|k| {
                s.record_toolbar_action(k);
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}
