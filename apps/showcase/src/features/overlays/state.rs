//! Slim `#[state_holder]` for showcase modal overlays and async confirmation/export commands.

use crate::services::{ActiveOverlay, DrawerSection, ShowcaseShellService};
use krui::{state_holder, AsyncCommand, AsyncWatch, Effect};
use std::sync::Arc;

#[state_holder]
pub struct OverlayState {
    pub active: AsyncWatch<ActiveOverlay>,
    pub drawer_section: AsyncWatch<DrawerSection>,
    pub confirm_cmd: AsyncCommand<String, String>,
    pub copy_tokens_cmd: AsyncCommand<String, String>,
    service: Arc<dyn ShowcaseShellService>,
}

impl OverlayState {
    /// Constructs [`OverlayState`] watching active overlay & drawer section streams.
    pub fn new(service: Arc<dyn ShowcaseShellService>) -> Self {
        let copy_tokens_cmd: AsyncCommand<String, String> = AsyncCommand::drop_while_pending();
        let last_exported = copy_tokens_cmd.last_value;
        Effect::new(move || {
            last_exported.with(|maybe_json| {
                if let Some(json) = maybe_json.as_deref() {
                    write_desktop_clipboard(json);
                }
            });
        });

        Self {
            active: AsyncWatch::from_stream(service.active_overlay(), service.subscribe_overlay()),
            drawer_section: AsyncWatch::from_stream(
                service.drawer_section(),
                service.subscribe_drawer_section(),
            ),
            confirm_cmd: AsyncCommand::drop_while_pending(),
            copy_tokens_cmd,
            service,
        }
    }

    /// Opens `target` full-viewport modal overlay (used by preview action dispatcher).
    #[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
    pub fn open(&self, target: ActiveOverlay) {
        self.service.open_overlay(target);
    }

    /// Closes any currently active modal overlay.
    pub fn close(&self) {
        self.service.close_overlay();
    }

    /// Executes dialog confirmation asynchronously via `AsyncCommand`.
    pub fn confirm_dialog(&self) {
        let fut = self.service.confirm_dialog_async();
        self.confirm_cmd.execute(fut);
    }

    /// Exports active pure-CSS theme tokens JSON asynchronously via `AsyncCommand`.
    pub fn copy_theme_tokens(&self) {
        let fut = self.service.export_theme_tokens_async();
        self.copy_tokens_cmd.execute(fut);
    }

    /// Selects a modal navigation drawer destination and dismisses the modal drawer.
    pub fn pick_modal_drawer_item(&self, section: DrawerSection) {
        self.service.select_drawer_section(section, true);
    }
}

fn write_desktop_clipboard(json: &str) {
    #[cfg(all(feature = "desktop", not(target_arch = "wasm32")))]
    krui::set_clipboard_text(json);
    #[cfg(not(all(feature = "desktop", not(target_arch = "wasm32"))))]
    let _ = json;
}
