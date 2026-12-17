//! Slim `#[state_holder]` for the root Showcase shell layout, page switcher, status banner, and tray trigger.

use crate::services::{
    color_pack_slug_for_index, ActiveOverlay, ColorPackSyncEvent, ShowcasePage,
    ShowcaseShellService,
};
use krui::{state_holder, AsyncWatch, Effect, Signal};
use std::sync::Arc;

#[state_holder]
pub struct ShellState {
    pub page: AsyncWatch<ShowcasePage>,
    pub theme_slug: Signal<String>,
    pub color_pack_slug: Signal<String>,
    pub custom_seed_hue_css: Signal<String>,
    pub status_banner: Signal<String>,
    service: Arc<dyn ShowcaseShellService>,
}

impl ShellState {
    /// Creates root [`ShellState`] subscribed to shell page, theme, color pack, and status streams.
    pub fn new(service: Arc<dyn ShowcaseShellService>) -> Self {
        let initial_theme = service.theme();
        let initial_sync = ColorPackSyncEvent {
            pack_index: service.color_pack_index(),
            custom_hue: service.custom_seed_hue(),
            dark_mode: false,
        };
        let theme_watch = AsyncWatch::from_stream(initial_theme, service.subscribe_theme());
        let color_watch =
            AsyncWatch::from_stream(initial_sync, service.subscribe_color_pack_sync());
        let banner_watch =
            AsyncWatch::from_stream(service.status_banner(), service.subscribe_status_banner());

        let theme_slug = Signal::new(initial_theme.slug().to_string());
        let color_pack_slug =
            Signal::new(color_pack_slug_for_index(initial_sync.pack_index).to_string());
        let custom_seed_hue_css = Signal::new(initial_sync.custom_hue.to_string());
        let status_banner = Signal::new(banner_watch.get_untracked());

        Effect::new(move || {
            theme_slug.set(theme_watch.get().slug().to_string());
        });
        Effect::new(move || {
            let ev = color_watch.get();
            color_pack_slug.set(color_pack_slug_for_index(ev.pack_index).to_string());
            custom_seed_hue_css.set(ev.custom_hue.to_string());
        });
        Effect::new(move || {
            status_banner.set(banner_watch.get());
        });

        Self {
            page: AsyncWatch::from_stream(service.page(), service.subscribe_page()),
            theme_slug,
            color_pack_slug,
            custom_seed_hue_css,
            status_banner,
            service,
        }
    }

    /// Switches top-level showcase page (`Components`, `3D`, `Charts`).
    pub fn select_page(&self, page: ShowcasePage) {
        let active_theme = self.service.theme().display_name();
        self.service.select_page(page);
        self.service
            .publish_status(format!("{} · {}", page.title(), active_theme));
    }

    /// Opens the global M3 component search overlay.
    pub fn open_search(&self) {
        self.service.open_overlay(ActiveOverlay::SearchOverlay);
    }

    /// Signals desktop tray host to hide the showcase window to the system tray.
    pub fn hide_to_tray(&self) {
        self.service.request_hide_to_tray();
    }
}
