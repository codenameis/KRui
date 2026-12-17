//! Slim `#[state_holder]` for Badges, LinearProgress, and 120Hz CircularProgress spinner.

use krui::{batch, state_holder, Computed, Signal};

const BADGE_CYCLE_MOD: i32 = 13;
const INITIAL_UNREAD_COUNT: i32 = 4;
const INITIAL_PROGRESS_PX: f32 = 140.0;
const PROGRESS_MIN_PX: f32 = 20.0;
const PROGRESS_MAX_PX: f32 = 220.0;
const PROGRESS_STEP_PX: f32 = 20.0;
const PERCENT_SCALE: f32 = 100.0;
const INIT_PROGRESS_LABEL: &str = "진행률 64% (140 / 220px)";

/// Computes integer progress percentage (`0..=100`) from bar pixel width.
#[must_use]
pub fn progress_pct_from_px(px: f32) -> i32 {
    if !px.is_finite() {
        return 0;
    }
    ((px / PROGRESS_MAX_PX) * PERCENT_SCALE)
        .round()
        .clamp(0.0, PERCENT_SCALE) as i32
}

#[state_holder]
pub struct CommunicationState {
    pub unread_count: Signal<i32>,
    pub unread_text: Computed<String>,
    pub progress_px: Signal<f32>,
    pub progress_pct: Computed<i32>,
    pub progress_label: Signal<String>,
    pub spinner_running: Signal<bool>,
}

impl Default for CommunicationState {
    fn default() -> Self {
        let unread_count = Signal::new(INITIAL_UNREAD_COUNT);
        let progress_px = Signal::new(INITIAL_PROGRESS_PX);
        Self {
            unread_count,
            unread_text: Computed::new(move || {
                let count = unread_count.get();
                if count <= 0 {
                    String::new()
                } else {
                    count.to_string()
                }
            }),
            progress_px,
            progress_pct: Computed::new(move || progress_pct_from_px(progress_px.get())),
            progress_label: Signal::new(INIT_PROGRESS_LABEL.to_string()),
            spinner_running: Signal::new(true),
        }
    }
}

impl CommunicationState {
    /// Increments badge count modulo `BADGE_CYCLE_MOD`.
    pub fn bump_badge(&self) {
        self.unread_count
            .update(|n| *n = (*n + 1) % BADGE_CYCLE_MOD);
    }

    /// Steps linear progress bar width by +/- `PROGRESS_STEP_PX`.
    pub fn step_progress(&self, increase: bool) {
        let delta = if increase {
            PROGRESS_STEP_PX
        } else {
            -PROGRESS_STEP_PX
        };
        let next =
            (self.progress_px.get_untracked() + delta).clamp(PROGRESS_MIN_PX, PROGRESS_MAX_PX);
        let pct = progress_pct_from_px(next);
        let px_sig = self.progress_px;
        let lbl_sig = self.progress_label;
        batch(move || {
            px_sig.set(next);
            lbl_sig.set(format!(
                "진행률 {pct}% ({next:.0} / {PROGRESS_MAX_PX:.0}px)"
            ));
        });
    }

    /// Toggles 120Hz pure-CSS spinner rotation state.
    pub fn toggle_spinner(&self) {
        self.spinner_running.update(|v| *v = !*v);
    }
}
