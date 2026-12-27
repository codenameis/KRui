//! Event-loop idle `ControlFlow` helpers for 0% idle CPU desktop windows and tray residency.

use std::time::{Duration, Instant};
use winit::event_loop::ControlFlow;

/// Frame-pacing interval (8,333 microseconds = 120 Hz) used while `FrameClock` animations are active.
pub const FRAME_PACE_120HZ: Duration = Duration::from_micros(8_333);

/// Idle duration after keyboard/pointer/IME activity before caret blink redraws suspend (`0%` idle CPU).
pub const CARET_BLINK_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

/// Window animation/caret activity snapshot for [`compute_idle_control_flow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdleControlInput {
    pub animation: crate::frame_pacing::AnimationActivity,
    pub caret: crate::frame_pacing::CaretBlinkState,
}

/// Focus and visibility snapshot for [`compute_window_idle_control_flow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowIdleInput {
    pub animation: crate::frame_pacing::AnimationActivity,
    pub input_focus: InputFocusState,
    pub window_focus: WindowFocusState,
    pub idle_since_input: Duration,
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

/// Computes the optimal `winit::event_loop::ControlFlow` for the current frame using `monitor_interval`.
///
/// - Never returns [`ControlFlow::Poll`] (eliminating 100% CPU busy-wait loops during async tasks).
/// - When `animation` is [`super::AnimationActivity::Active`], schedules frame-paced redraws via
///   [`ControlFlow::WaitUntil`] using `monitor_interval`.
/// - When `caret` blinks, wakes every `500ms`.
/// - Otherwise returns [`ControlFlow::Wait`] for **0% idle CPU** (file watchers wake via `WinitWakeHandle`).
pub fn compute_idle_control_flow_with_interval(
    input: IdleControlInput,
    monitor_interval: Duration,
    now: Instant,
) -> ControlFlow {
    let pace = monitor_interval.max(Duration::from_micros(1));
    if input.animation == crate::frame_pacing::AnimationActivity::Active {
        ControlFlow::WaitUntil(now + pace)
    } else if input.caret == crate::frame_pacing::CaretBlinkState::Blinking {
        ControlFlow::WaitUntil(now + Duration::from_millis(500))
    } else {
        ControlFlow::Wait
    }
}

/// Computes the optimal `winit::event_loop::ControlFlow` using the default [`FRAME_PACE_120HZ`] interval.
pub fn compute_idle_control_flow(input: IdleControlInput, now: Instant) -> ControlFlow {
    compute_idle_control_flow_with_interval(input, FRAME_PACE_120HZ, now)
}

/// Computes `ControlFlow` for a focused/unfocused window using `monitor_interval`, stopping 500ms
/// caret blink wakeups when unfocused or `idle_since_input >= CARET_BLINK_IDLE_TIMEOUT` (10 seconds).
pub fn compute_window_idle_control_flow_with_interval(
    input: WindowIdleInput,
    monitor_interval: Duration,
    now: Instant,
) -> ControlFlow {
    let should_blink = input.input_focus == InputFocusState::Focused
        && input.window_focus == WindowFocusState::Focused
        && input.idle_since_input < CARET_BLINK_IDLE_TIMEOUT;
    compute_idle_control_flow_with_interval(
        IdleControlInput {
            animation: input.animation,
            caret: if should_blink {
                crate::frame_pacing::CaretBlinkState::Blinking
            } else {
                crate::frame_pacing::CaretBlinkState::Steady
            },
        },
        monitor_interval,
        now,
    )
}

/// Computes `ControlFlow` for a focused/unfocused window using the default [`FRAME_PACE_120HZ`] interval.
pub fn compute_window_idle_control_flow(input: WindowIdleInput, now: Instant) -> ControlFlow {
    compute_window_idle_control_flow_with_interval(input, FRAME_PACE_120HZ, now)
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
}

/// Computes idle `ControlFlow` using `monitor_interval` while ensuring hidden-to-tray or minimized
/// windows sleep (`ControlFlow::Wait`) with 0% CPU usage even if animations existed before hiding.
pub fn compute_tray_aware_idle_control_flow_with_interval(
    state: TrayIdleState,
    monitor_interval: Duration,
    now: Instant,
) -> ControlFlow {
    let suppressed = state.visibility != TrayWindowVisibility::Visible;
    compute_window_idle_control_flow_with_interval(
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
        },
        monitor_interval,
        now,
    )
}

/// Computes idle `ControlFlow` using the default [`FRAME_PACE_120HZ`] interval while ensuring
/// hidden-to-tray or minimized windows sleep (`ControlFlow::Wait`) with 0% CPU usage.
pub fn compute_tray_aware_idle_control_flow(state: TrayIdleState, now: Instant) -> ControlFlow {
    compute_tray_aware_idle_control_flow_with_interval(state, FRAME_PACE_120HZ, now)
}
