//! Event-loop idle `ControlFlow` helpers for 0% idle CPU desktop windows and tray residency.

use std::time::{Duration, Instant};
use winit::event_loop::ControlFlow;

/// Frame-pacing interval (8,333 microseconds = 120 Hz) used while `FrameClock` animations are active.
pub const FRAME_PACE_120HZ: Duration = Duration::from_micros(8_333);

/// Idle duration after keyboard/pointer/IME activity before caret blink redraws suspend (`0%` idle CPU).
pub const CARET_BLINK_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

/// Window animation/caret/watcher activity snapshot for [`compute_idle_control_flow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdleControlInput {
    pub animation: crate::frame_pacing::AnimationActivity,
    pub caret: crate::frame_pacing::CaretBlinkState,
    pub preview_watcher: PreviewWatcherState,
}

/// Focus and visibility snapshot for [`compute_window_idle_control_flow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowIdleInput {
    pub animation: crate::frame_pacing::AnimationActivity,
    pub input_focus: InputFocusState,
    pub window_focus: WindowFocusState,
    pub idle_since_input: Duration,
    pub preview_watcher: PreviewWatcherState,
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

/// Live-preview file watcher state for periodic idle polling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewWatcherState {
    Inactive,
    Active,
}

/// Computes the optimal `winit::event_loop::ControlFlow` for the current frame.
///
/// - Never returns [`ControlFlow::Poll`] (eliminating 100% CPU busy-wait loops during async tasks).
/// - When `animation` is [`super::AnimationActivity::Active`], schedules 120 Hz frame-paced redraws via [`ControlFlow::WaitUntil`].
/// - When `preview_watcher` is [`PreviewWatcherState::Active`], wakes every `150ms`; when caret blinks, wakes every `500ms`.
/// - Otherwise returns [`ControlFlow::Wait`] for **0% idle CPU**.
pub fn compute_idle_control_flow(input: IdleControlInput, now: Instant) -> ControlFlow {
    if input.animation == crate::frame_pacing::AnimationActivity::Active {
        ControlFlow::WaitUntil(now + FRAME_PACE_120HZ)
    } else if input.preview_watcher == PreviewWatcherState::Active {
        ControlFlow::WaitUntil(now + Duration::from_millis(150))
    } else if input.caret == crate::frame_pacing::CaretBlinkState::Blinking {
        ControlFlow::WaitUntil(now + Duration::from_millis(500))
    } else {
        ControlFlow::Wait
    }
}

/// Computes `ControlFlow` for a focused/unfocused window, stopping 500ms caret blink wakeups
/// when the window is unfocused or `idle_since_input >= CARET_BLINK_IDLE_TIMEOUT` (10 seconds).
pub fn compute_window_idle_control_flow(input: WindowIdleInput, now: Instant) -> ControlFlow {
    let should_blink = input.input_focus == InputFocusState::Focused
        && input.window_focus == WindowFocusState::Focused
        && input.idle_since_input < CARET_BLINK_IDLE_TIMEOUT;
    compute_idle_control_flow(
        IdleControlInput {
            animation: input.animation,
            caret: if should_blink {
                crate::frame_pacing::CaretBlinkState::Blinking
            } else {
                crate::frame_pacing::CaretBlinkState::Steady
            },
            preview_watcher: input.preview_watcher,
        },
        now,
    )
}

/// Window visibility state passed inside [`TrayIdleState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayWindowVisibility {
    Visible,
    HiddenToTray,
    Minimized,
}

/// Frame/idle inputs passed to [`compute_tray_aware_idle_control_flow`].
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
    /// Preview file watcher requires periodic polling.
    pub preview_watcher: PreviewWatcherState,
}

/// Computes idle `ControlFlow` while ensuring hidden-to-tray or minimized windows sleep (`ControlFlow::Wait`)
/// with 0% CPU usage even if compositor animations or focused inputs existed before hiding.
pub fn compute_tray_aware_idle_control_flow(state: TrayIdleState, now: Instant) -> ControlFlow {
    let suppressed = state.visibility != TrayWindowVisibility::Visible;
    compute_window_idle_control_flow(
        WindowIdleInput {
            animation: if suppressed {
                crate::frame_pacing::AnimationActivity::Idle
            } else {
                state.animation
            },
            input_focus: if suppressed {
                InputFocusState::Unfocused
            } else {
                state.input_focus
            },
            window_focus: if suppressed {
                WindowFocusState::Unfocused
            } else {
                state.window_focus
            },
            idle_since_input: state.idle_since_input,
            preview_watcher: if suppressed {
                PreviewWatcherState::Inactive
            } else {
                state.preview_watcher
            },
        },
        now,
    )
}
