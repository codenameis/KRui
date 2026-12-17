//! Slim `#[state_holder]` for `Navigation` AppBars, Popup Menu, Navigation Rail/Bar, and Drawer.

use crate::services::{
    ActiveOverlay, BottomNavDest, DemoActionKind, DrawerSection, NavMenuPreset,
    ShowcaseShellService, ThemePack,
};
use krui::{batch, state_holder, AsyncWatch, Computed, Effect, Signal};
use std::sync::Arc;

#[state_holder]
pub struct NavigationDemoState {
    pub bottom_nav: Signal<BottomNavDest>,
    pub drawer_section: AsyncWatch<DrawerSection>,
    pub nav_menu_open: Signal<bool>,
    pub nav_menu: Signal<NavMenuPreset>,
    pub nav_menu_label: Computed<String>,
    pub theme_summary: Signal<String>,
    service: Arc<dyn ShowcaseShellService>,
}

impl NavigationDemoState {
    /// Creates [`NavigationDemoState`] subscribed to drawer & active theme streams.
    pub fn new(service: Arc<dyn ShowcaseShellService>) -> Self {
        let initial_theme = service.theme();
        let drawer_section =
            AsyncWatch::from_stream(service.drawer_section(), service.subscribe_drawer_section());
        let theme_watch = AsyncWatch::from_stream(initial_theme, service.subscribe_theme());
        let theme_summary = Signal::new(format_theme_summary(initial_theme));
        Effect::new(move || {
            theme_summary.set(format_theme_summary(theme_watch.get()));
        });

        let nav_menu = Signal::new(NavMenuPreset::DefaultView);
        Self {
            bottom_nav: Signal::new(BottomNavDest::Primary),
            drawer_section,
            nav_menu_open: Signal::new(false),
            nav_menu,
            nav_menu_label: Computed::new(move || nav_menu.get().label().to_string()),
            theme_summary,
            service,
        }
    }

    /// Switches NavigationBar / NavigationRail active destination.
    pub fn set_bottom_nav(&self, dest: BottomNavDest) {
        self.bottom_nav.set(dest);
    }

    /// Selects an inline drawer destination and updates shell status banner.
    pub fn set_drawer_item(&self, section: DrawerSection) {
        self.service.select_drawer_section(section, false);
    }

    /// Toggles the TopAppBar popup menu.
    pub fn toggle_nav_menu(&self) {
        self.nav_menu_open.update(|v| *v = !*v);
    }

    /// Selects a popup menu preset and closes the popup menu.
    pub fn pick_nav_menu_item(&self, preset: NavMenuPreset) {
        let menu_sig = self.nav_menu;
        let open_sig = self.nav_menu_open;
        batch(move || {
            menu_sig.set(preset);
            open_sig.set(false);
        });
        self.service
            .publish_status(format!("메뉴 선택: {}", preset.label()));
    }

    /// Opens a global overlay such as `SearchOverlay` or `ModalDrawer`.
    pub fn open_overlay(&self, overlay: ActiveOverlay) {
        self.service.open_overlay(overlay);
    }

    /// Publishes a demo toolbar action to the status banner.
    pub fn record_toolbar_action(&self, kind: DemoActionKind) {
        self.service
            .publish_status(format!("{} 실행됨", kind.label()));
    }
}

fn format_theme_summary(pack: ThemePack) -> String {
    format!("{} ({})", pack.display_name(), pack.shape_spec())
}
