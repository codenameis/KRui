//! Track 1 `#[component(manual)]` frame driver owning `#[on_frame]` animations cleanly outside `#[state_holder]`.

use crate::state::app_state::ShowcasePage;
use crate::state::viewport3d_state::orbit_camera::advance_turntable_yaw;
use crate::state::ShowcaseState;
use krui::*;

const MIN_FRAME_DT_SECS: f32 = 0.0005;
const MAX_FRAME_DT_SECS: f32 = 0.05;

/// Track 1 `#[component]` driving per-frame 3D turntable & live chart streaming via `#[on_frame]`.
#[component(manual)]
#[derive(Clone)]
pub struct ShowcaseFrameDriver {
    #[prop]
    pub state: ShowcaseState,
}

#[component]
impl ShowcaseFrameDriver {
    /// Advances active 3D viewport or live chart animations on each frame tick.
    #[on_frame]
    pub fn tick(&self, dt_secs: f32) -> bool {
        if self.state.theme.animations_paused.get_untracked() || !dt_secs.is_finite() {
            return false;
        }
        let dt = dt_secs.clamp(MIN_FRAME_DT_SECS, MAX_FRAME_DT_SECS);
        match self.state.nav.page.get_untracked() {
            ShowcasePage::Viewport3d => {
                if !self.state.viewport3d.is_auto_spinning() {
                    return false;
                }
                self.state
                    .viewport3d
                    .orbit_yaw
                    .update(|y| *y = advance_turntable_yaw(*y, dt));
                true
            }
            ShowcasePage::Charts => self.state.charts.tick_live_stream(dt),
            ShowcasePage::Components => false,
        }
    }
}

impl ShowcaseFrameDriver {
    /// Creates a [`ShowcaseFrameDriver`] bound to `state`.
    #[must_use]
    pub fn new(state: ShowcaseState) -> Self {
        Self { state }
    }

    /// Returns `true` when the active page has running 120Hz frame animations.
    #[must_use]
    pub fn has_active_animations(&self) -> bool {
        if self.state.theme.animations_paused.get_untracked() {
            return false;
        }
        match self.state.nav.page.get_untracked() {
            ShowcasePage::Viewport3d => self.state.viewport3d.is_auto_spinning(),
            ShowcasePage::Charts => self.state.charts.has_active_stream_or_3d(),
            ShowcasePage::Components => false,
        }
    }
}
