//! Idle scheduling constants for desktop event loops.

use std::time::Duration;

/// Idle duration after keyboard/pointer/IME activity before caret blink redraws suspend (`0%` idle CPU).
pub const CARET_BLINK_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

/// Window visibility state for idle pacing checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayWindowVisibility {
    Visible,
    HiddenToTray,
    Minimized,
}

/// Text-input focus state for idle caret blink gating.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputFocusState {
    Unfocused,
    Focused,
}

/// OS window focus state for idle caret blink gating.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowFocusState {
    Unfocused,
    Focused,
}

/// Frame/idle inputs passed to [`super::compute_paced_idle_control_flow`] callers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrayIdleState {
    /// Window visibility (visible, hidden to tray, or minimized).
    pub visibility: TrayWindowVisibility,
    /// Active frame-clock or CSS animations are running.
    pub animation: crate::frame_pacing::AnimationActivity,
    /// An editable text input currently holds focus.
    pub input_focus: InputFocusState,
    /// Native window currently holds OS focus.
    pub window_focus: WindowFocusState,
    /// Elapsed time since last keyboard/pointer/IME input.
    pub idle_since_input: Duration,
}
