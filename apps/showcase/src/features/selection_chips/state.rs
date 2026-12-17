//! Slim `#[state_holder]` for `Selection` Assist/Filter/Input/Suggestion Chips.

use crate::services::{DemoActionKind, ShowcaseShellService, ThemePack};
use krui::{state_holder, Signal};
use std::sync::Arc;

#[state_holder]
pub struct SelectionChipsState {
    pub chip_filter_a11y: Signal<bool>,
    pub chip_filter_ime: Signal<bool>,
    pub chip_input_visible: Signal<bool>,
    service: Arc<dyn ShowcaseShellService>,
}

impl SelectionChipsState {
    /// Creates [`SelectionChipsState`] wired to [`ShowcaseShellService`].
    pub fn new(service: Arc<dyn ShowcaseShellService>) -> Self {
        Self {
            chip_filter_a11y: Signal::new(true),
            chip_filter_ime: Signal::new(true),
            chip_input_visible: Signal::new(true),
            service,
        }
    }

    /// Toggles accessibility filter chip.
    pub fn toggle_chip_a11y(&self) {
        self.chip_filter_a11y.update(|v| *v = !*v);
    }

    /// Toggles IME support filter chip.
    pub fn toggle_chip_ime(&self) {
        self.chip_filter_ime.update(|v| *v = !*v);
    }

    /// Hides the removable input chip.
    pub fn remove_input_chip(&self) {
        self.chip_input_visible.set(false);
    }

    /// Restores the removable input chip.
    pub fn restore_input_chip(&self) {
        self.chip_input_visible.set(true);
    }

    /// Publishes an Assist chip activation to the status banner.
    pub fn record_assist_chip(&self) {
        self.service
            .publish_status(format!("{} 실행됨", DemoActionKind::Filled.label()));
    }

    /// Applies the suggested Material 3 pure-CSS theme pack.
    pub fn select_material_theme(&self) {
        self.service.select_theme_pack(ThemePack::Material);
        self.service
            .publish_status("테마 변경: Material 3 (순수 CSS 0-relayout)".to_string());
    }
}
