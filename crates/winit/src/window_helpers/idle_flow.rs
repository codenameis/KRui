//! Event-loop idle `ControlFlow` helpers for 0% idle CPU desktop windows and tray residency.

use std::time::{Duration, Instant};
use winit::event_loop::ControlFlow;

/// Frame-pacing interval (8,333 microseconds = 120 Hz) used while `FrameClock` animations are active.
pub const FRAME_PACE_120HZ: Duration = Duration::from_micros(8_333);

/// Idle duration after keyboard/pointer/IME activity before caret blink redraws suspend (`0%` idle CPU).
pub const CARET_BLINK_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

/// Computes the optimal `winit::event_loop::ControlFlow` for the current frame.
///
/// - Never returns [`ControlFlow::Poll`] (eliminating 100% CPU busy-wait loops during async tasks).
/// - When `has_active_animations` is `true`, schedules 120 Hz frame-paced redraws via [`ControlFlow::WaitUntil`].
/// - When `has_preview_watcher` is active, wakes every `150ms`; when an `<input>` is focused, wakes every `500ms` for caret blink.
/// - Otherwise (including minimized/occluded windows with pending `is_paint_dirty` and in-flight async tasks), returns [`ControlFlow::Wait`] for **0% idle CPU**.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "Public idle control-flow helper preserves stable boolean flag parameters"
)]
pub fn compute_idle_control_flow(
    has_active_animations: bool,
    _is_paint_dirty: bool,
    is_input_focused: bool,
    has_preview_watcher: bool,
    now: Instant,
) -> ControlFlow {
    if has_active_animations {
        ControlFlow::WaitUntil(now + FRAME_PACE_120HZ)
    } else if has_preview_watcher {
        ControlFlow::WaitUntil(now + Duration::from_millis(150))
    } else if is_input_focused {
        ControlFlow::WaitUntil(now + Duration::from_millis(500))
    } else {
        ControlFlow::Wait
    }
}

/// Computes `ControlFlow` for a focused/unfocused window, stopping 500ms caret blink wakeups
/// when the window is unfocused or `idle_since_input >= CARET_BLINK_IDLE_TIMEOUT` (10 seconds).
#[expect(
    clippy::fn_params_excessive_bools,
    clippy::too_many_arguments,
    reason = "Public window idle control-flow helper preserves stable boolean flag parameters"
)]
pub fn compute_window_idle_control_flow(
    has_active_animations: bool,
    is_paint_dirty: bool,
    is_input_focused: bool,
    is_window_focused: bool,
    idle_since_input: Duration,
    has_preview_watcher: bool,
    now: Instant,
) -> ControlFlow {
    let should_blink =
        is_input_focused && is_window_focused && idle_since_input < CARET_BLINK_IDLE_TIMEOUT;
    compute_idle_control_flow(
        has_active_animations,
        is_paint_dirty,
        should_blink,
        has_preview_watcher,
        now,
    )
}
