//! Slim `#[state_holder]` for `Selection` Checkboxes and Switches.

use krui::{state_holder, Signal};

#[state_holder]
pub struct SelectionTogglesState {
    pub chk_auto_save: Signal<bool>,
    pub chk_analytics: Signal<bool>,
    pub switch_dark: Signal<bool>,
    pub switch_haptic: Signal<bool>,
}

impl Default for SelectionTogglesState {
    fn default() -> Self {
        Self {
            chk_auto_save: Signal::new(true),
            chk_analytics: Signal::new(false),
            switch_dark: Signal::new(true),
            switch_haptic: Signal::new(true),
        }
    }
}

impl SelectionTogglesState {
    /// Toggles the high-contrast preview switch.
    pub fn toggle_switch_dark(&self) {
        self.switch_dark.update(|v| *v = !*v);
    }

    /// Toggles the input focus highlight switch.
    pub fn toggle_switch_haptic(&self) {
        self.switch_haptic.update(|v| *v = !*v);
    }
}
