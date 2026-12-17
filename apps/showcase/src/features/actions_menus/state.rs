//! Slim `#[state_holder]` for `SplitButton` dropdown menu and `FabMenu` speed dial.

use crate::services::{DemoActionKind, FabQuickAction, ShowcaseShellService, SplitSaveMode};
use krui::{batch, state_holder, Computed, Signal};
use std::sync::Arc;

#[state_holder]
pub struct ActionsMenusState {
    pub split_menu_open: Signal<bool>,
    pub split_mode: Signal<SplitSaveMode>,
    pub split_mode_label: Computed<String>,
    pub fab_menu_open: Signal<bool>,
    service: Arc<dyn ShowcaseShellService>,
}

impl ActionsMenusState {
    /// Creates [`ActionsMenusState`] wired to [`ShowcaseShellService`].
    pub fn new(service: Arc<dyn ShowcaseShellService>) -> Self {
        let split_mode = Signal::new(SplitSaveMode::SaveNow);
        Self {
            split_menu_open: Signal::new(false),
            split_mode,
            split_mode_label: Computed::new(move || split_mode.get().label().to_string()),
            fab_menu_open: Signal::new(false),
            service,
        }
    }

    /// Records the primary SplitButton click action in the status banner.
    pub fn trigger_split_primary(&self) {
        self.service
            .publish_status(format!("{} 실행됨", DemoActionKind::Filled.label()));
    }

    /// Toggles `SplitButton` menu visibility.
    pub fn toggle_split_menu(&self) {
        self.split_menu_open.update(|v| *v = !*v);
    }

    /// Selects a [`SplitSaveMode`] and closes the dropdown menu.
    pub fn pick_split_mode(&self, mode: SplitSaveMode) {
        let open_sig = self.split_menu_open;
        let mode_sig = self.split_mode;
        batch(move || {
            mode_sig.set(mode);
            open_sig.set(false);
        });
        self.service
            .publish_status(format!("SplitButton 모드: {}", mode.label()));
    }

    /// Toggles `FabMenu` speed-dial expansion.
    pub fn toggle_fab_menu(&self) {
        self.fab_menu_open.update(|v| *v = !*v);
    }

    /// Executes a [`FabQuickAction`] and closes the speed-dial menu.
    pub fn pick_fab_action(&self, action: FabQuickAction) {
        self.fab_menu_open.set(false);
        self.service
            .publish_status(format!("FAB 메뉴 실행: {}", action.label()));
    }
}
