//! Slim `#[state_holder]` for the `Actions` demo buttons, FABs, icon buttons, and density segments.

use crate::services::{DemoActionKind, DensityMode, ShowcaseShellService};
use krui::{state_holder, Signal};
use std::sync::Arc;

#[state_holder]
pub struct ActionsState {
    pub action_count: Signal<i32>,
    pub fav_selected: Signal<bool>,
    pub bookmark_selected: Signal<bool>,
    pub density: Signal<DensityMode>,
    service: Arc<dyn ShowcaseShellService>,
}

impl ActionsState {
    /// Creates [`ActionsState`] wired to [`ShowcaseShellService`] for status banner reporting.
    pub fn new(service: Arc<dyn ShowcaseShellService>) -> Self {
        Self {
            action_count: Signal::new(0),
            fav_selected: Signal::new(false),
            bookmark_selected: Signal::new(true),
            density: Signal::new(DensityMode::Standard),
            service,
        }
    }

    /// Increments the activation counter and publishes a status banner message.
    pub fn record_action(&self, kind: DemoActionKind) {
        self.action_count.update(|n| *n += 1);
        let count = self.action_count.get_untracked();
        self.service
            .publish_status(format!("{} 실행됨 (누적 {count}회)", kind.label()));
    }

    /// Toggles favorite `IconButton`.
    pub fn toggle_fav(&self) {
        self.fav_selected.update(|v| *v = !*v);
    }

    /// Toggles bookmark `IconButton`.
    pub fn toggle_bookmark(&self) {
        self.bookmark_selected.update(|v| *v = !*v);
    }

    /// Updates `SegmentedButton` density and announces it in the status banner.
    pub fn set_density(&self, mode: DensityMode) {
        self.density.set(mode);
        self.service
            .publish_status(format!("밀도 변경: {}", mode.label()));
    }
}
