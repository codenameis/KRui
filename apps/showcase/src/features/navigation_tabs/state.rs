//! Slim `#[state_holder]` for the Primary Tabs demo sub-slice in `Navigation`.

use crate::services::{NavTabKind, ShowcaseShellService, ThemePack};
use krui::{state_holder, AsyncWatch, Effect, Signal};
use std::sync::Arc;

#[state_holder]
pub struct NavigationTabsState {
    pub active_tab: Signal<NavTabKind>,
    pub theme_summary: Signal<String>,
    pub status_banner: Signal<String>,
    service: Arc<dyn ShowcaseShellService>,
}

impl NavigationTabsState {
    /// Creates [`NavigationTabsState`] subscribed to theme and status banner updates.
    pub fn new(service: Arc<dyn ShowcaseShellService>) -> Self {
        let initial_theme = service.theme();
        let theme_watch = AsyncWatch::from_stream(initial_theme, service.subscribe_theme());
        let theme_summary = Signal::new(format_theme_summary(initial_theme));
        let banner_watch =
            AsyncWatch::from_stream(service.status_banner(), service.subscribe_status_banner());
        let status_banner = Signal::new(banner_watch.get_untracked());
        Effect::new(move || {
            theme_summary.set(format_theme_summary(theme_watch.get()));
        });
        Effect::new(move || {
            status_banner.set(banner_watch.get());
        });
        Self {
            active_tab: Signal::new(NavTabKind::Overview),
            theme_summary,
            status_banner,
            service,
        }
    }

    /// Switches the active Primary Tab ([`NavTabKind`]).
    pub fn set_active_tab(&self, tab: NavTabKind) {
        self.active_tab.set(tab);
        let _ = &self.service;
    }
}

fn format_theme_summary(pack: ThemePack) -> String {
    format!("{} ({})", pack.display_name(), pack.shape_spec())
}
