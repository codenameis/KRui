//! Centralized Track 1 overlay state holder governing mutually exclusive showcase modals/sheets.

use super::app_state::ShowcaseAppState;
use super::enums::ActiveOverlay;
use krui::*;

/// Reactive holder owning the single active full-screen overlay ([`ActiveOverlay`]).
#[state_holder]
#[derive(Clone)]
pub struct OverlayState {
    /// Currently open modal/sheet overlay (`ActiveOverlay::None` when closed).
    pub active: Signal<ActiveOverlay>,
}

impl FromAppState<ShowcaseAppState> for OverlayState {
    fn from_app_state(_app: &ShowcaseAppState) -> Self {
        Self {
            active: Signal::new(ActiveOverlay::None),
        }
    }
}

#[state_holder]
impl OverlayState {
    /// Opens `target` overlay, replacing any previously active modal cleanly.
    pub fn open(&self, target: ActiveOverlay) {
        self.active.set(target);
    }

    /// Closes any active modal overlay.
    pub fn close(&self) {
        self.active.set(ActiveOverlay::None);
    }
}

impl OverlayState {
    /// Dismisses the active overlay when open and returns its status banner message.
    pub fn dismiss_if_open(&self) -> Option<&'static str> {
        let current = self.active.get_untracked();
        let msg = current.dismiss_message()?;
        self.active.set(ActiveOverlay::None);
        Some(msg)
    }
}
