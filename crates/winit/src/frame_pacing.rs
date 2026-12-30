//! Helper utilities (`KruiWinitEvent`, `compute_paced_idle_control_flow`, `key_info_from_winit`,
//! `WindowEventHooks`) for `krui-winit`.

mod hooks;
pub(crate) mod idle_flow;

pub(crate) use self::hooks::{
    NoopWindowHooks, apply_window_cursor, mods_from_winit, mouse_button_code,
    pointer_button_from_winit,
};
pub use self::hooks::{WindowEventHooks, key_info_from_logical_key, key_info_from_winit};
pub use idle_flow::{
    CARET_BLINK_IDLE_TIMEOUT, InputFocusState, TrayIdleState, TrayWindowVisibility,
    WindowFocusState,
};
use krui_ui_types::{FramePacingMode, TouchPhaseKind, UiWaker};
use std::time::{Duration, Instant};
use winit::event::TouchPhase;
use winit::event_loop::{ControlFlow, EventLoopProxy};

/// Custom user event envelope dispatched into `EventLoop::<KruiWinitEvent>` from background
/// `UiWaker` threads, live-preview file watchers, system tray callbacks, and `accesskit_winit::Adapter`.
#[derive(Debug)]
pub enum KruiWinitEvent {
    /// Wakes the UI thread to drain completed background tasks (`poll_async_tasks`) and request redraw.
    WakeUi,
    /// Accessibility activation, action request, or deactivation event forwarded by `accesskit_winit`.
    AccessKit(accesskit_winit::Event),
    /// Native system tray icon click or context-menu activation.
    Tray(crate::tray::TrayEvent),
}

impl From<accesskit_winit::Event> for KruiWinitEvent {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::AccessKit(event)
    }
}

/// Thread-safe handle allowing background async bridges to wake the `winit` UI event loop.
#[derive(Clone)]
pub struct WinitWakeHandle {
    proxy: EventLoopProxy<KruiWinitEvent>,
}

impl WinitWakeHandle {
    pub(crate) fn new(proxy: EventLoopProxy<KruiWinitEvent>) -> Self {
        Self { proxy }
    }

    /// Posts a [`KruiWinitEvent::WakeUi`] wakeup to the event loop without busy-waiting.
    pub fn wake(&self) {
        if self.proxy.send_event(KruiWinitEvent::WakeUi).is_err() {
            // Event loop already terminated; no waiter remains to wake.
        }
    }
}

pub(crate) struct WinitProxyUiWaker {
    proxy: EventLoopProxy<KruiWinitEvent>,
}

impl WinitProxyUiWaker {
    pub(crate) fn new(proxy: EventLoopProxy<KruiWinitEvent>) -> Self {
        Self { proxy }
    }
}

pub(crate) fn map_winit_theme(theme: winit::window::Theme) -> krui_style::ColorScheme {
    match theme {
        winit::window::Theme::Dark => krui_style::ColorScheme::Dark,
        winit::window::Theme::Light => krui_style::ColorScheme::Light,
    }
}

impl UiWaker for WinitProxyUiWaker {
    fn wake(&self) {
        if self.proxy.send_event(KruiWinitEvent::WakeUi).is_err() {
            // Event loop already terminated; no waiter remains to wake.
        }
    }
}

/// Converts a display refresh rate in millihertz into a per-frame pacing duration (default 60Hz).
pub fn monitor_refresh_interval(monitor_millihertz: Option<u32>) -> Duration {
    let mhz = monitor_millihertz.filter(|&v| v > 0).unwrap_or(60_000) as u64;
    let us = (1_000_000_000_u64 + (mhz / 2)) / mhz;
    Duration::from_micros(us.max(1))
}

const MIN_ESTIMATED_INTERVAL_US: f64 = 1_000_000.0 / 360.0;
const MAX_ESTIMATED_INTERVAL_US: f64 = 1_000_000.0 / 24.0;
const MAX_PRESENT_GAP_US: f64 = 100_000.0;
const REFRESH_EWMA_ALPHA: f64 = 0.25;

/// EWMA estimator inferring display refresh intervals (`24..=360 Hz`) from present timestamps
/// whenever the windowing backend reports `None` for monitor refresh rate (H7).
#[derive(Debug, Clone, Copy)]
pub(crate) struct RefreshRateEstimator {
    last_present: Option<Instant>,
    ewma_us: Option<f64>,
    valid_samples: u8,
}

impl Default for RefreshRateEstimator {
    fn default() -> Self {
        Self::new()
    }
}

impl RefreshRateEstimator {
    pub(crate) const fn new() -> Self {
        Self {
            last_present: None,
            ewma_us: None,
            valid_samples: 0,
        }
    }

    pub(crate) fn record_present(&mut self, now: Instant) {
        if let Some(prev) = self.last_present {
            let dt_us = now.duration_since(prev).as_micros() as f64;
            if (MIN_ESTIMATED_INTERVAL_US * 0.5..=MAX_PRESENT_GAP_US).contains(&dt_us) {
                let clamped = dt_us.clamp(MIN_ESTIMATED_INTERVAL_US, MAX_ESTIMATED_INTERVAL_US);
                self.ewma_us = Some(match self.ewma_us {
                    Some(cur) => cur * (1.0 - REFRESH_EWMA_ALPHA) + clamped * REFRESH_EWMA_ALPHA,
                    None => clamped,
                });
                self.valid_samples = self.valid_samples.saturating_add(1);
            }
        }
        self.last_present = Some(now);
    }

    pub(crate) fn estimated_interval(&self) -> Option<Duration> {
        (self.valid_samples >= 2)
            .then_some(self.ewma_us)
            .flatten()
            .map(|us| Duration::from_micros(us.round().max(1.0) as u64))
    }
}

pub(crate) fn reported_monitor_millihertz(window: Option<&winit::window::Window>) -> Option<u32> {
    window
        .and_then(|w| w.current_monitor())
        .and_then(|m| m.refresh_rate_millihertz())
        .filter(|&v| v > 0)
}

pub(crate) fn active_monitor_interval(window: Option<&winit::window::Window>) -> Duration {
    monitor_refresh_interval(reported_monitor_millihertz(window))
}

/// Animation scheduler activity state used for frame pacing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationActivity {
    Idle,
    Active,
}

/// Caret blink timer activity state used for frame pacing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaretBlinkState {
    Steady,
    Blinking,
}

/// Retry-backoff phase for unpresented `Deferred` or `NeedsPrewarm` compose outcomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RetryBackoff {
    Inactive,
    Active,
}

/// Inputs governing desktop idle redraw gating and effective pacing mode.
#[derive(Clone, Copy, Debug)]
pub(crate) struct IdleRedrawQuery {
    pub(crate) poll_needs_frame: bool,
    pub(crate) vsync_paced: bool,
    pub(crate) animation: AnimationActivity,
    pub(crate) retry: RetryBackoff,
    pub(crate) pacing: FramePacingMode,
    pub(crate) elapsed_since_last: Duration,
    pub(crate) eff_interval: Duration,
}

/// Idle redraw decision keeping retry backoff free of 0ms spins and `Uncapped` polling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IdleRedrawDecision {
    pub(crate) request_redraw: bool,
    pub(crate) effective_pacing: FramePacingMode,
}

pub(crate) fn decide_idle_redraw(query: IdleRedrawQuery) -> IdleRedrawDecision {
    if query.retry == RetryBackoff::Active {
        return IdleRedrawDecision {
            request_redraw: query.elapsed_since_last >= query.eff_interval,
            effective_pacing: FramePacingMode::DisplayNative,
        };
    }
    let anim_due = query.animation == AnimationActivity::Active
        && (query.vsync_paced
            || query.pacing == FramePacingMode::Uncapped
            || query.elapsed_since_last >= query.eff_interval);
    IdleRedrawDecision {
        request_redraw: query.poll_needs_frame || anim_due,
        effective_pacing: query.pacing,
    }
}

/// Inputs governing desktop idle `ControlFlow` pacing.
#[derive(Debug, Clone, Copy)]
pub struct IdlePacingInput {
    pub is_visible_active: bool,
    pub animation: AnimationActivity,
    pub caret: CaretBlinkState,
    pub pacing: FramePacingMode,
    pub monitor_interval: Duration,
    pub now: Instant,
}

/// Computes `ControlFlow` for active desktop windows honoring [`FramePacingMode`] and monitor cadence.
pub fn compute_paced_idle_control_flow(input: IdlePacingInput) -> ControlFlow {
    if !input.is_visible_active {
        return ControlFlow::Wait;
    }
    let has_anim = input.animation == AnimationActivity::Active;
    let should_blink = input.caret == CaretBlinkState::Blinking;
    match input.pacing {
        FramePacingMode::Uncapped if has_anim => ControlFlow::Poll,
        FramePacingMode::LowLatency | FramePacingMode::DisplayNative if has_anim => {
            ControlFlow::WaitUntil(input.now + input.monitor_interval)
        }
        _ if should_blink => ControlFlow::WaitUntil(input.now + Duration::from_millis(500)),
        _ => ControlFlow::Wait,
    }
}

/// Coalesces high-frequency OS `WindowEvent::Resized` streams to at most one flush per refresh interval.
#[derive(Debug, Clone, Copy)]
pub struct ResizeCoalescer {
    pending: Option<(u32, u32)>,
    last_flush: Instant,
}

impl ResizeCoalescer {
    /// Creates a new resize coalescer initialized at `now`.
    pub fn new(now: Instant) -> Self {
        Self {
            pending: None,
            last_flush: now,
        }
    }

    /// Records the latest requested physical `(width, height)`.
    pub fn queue(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.pending = Some((width, height));
        }
    }

    /// Returns `true` if an unapplied resize dimension is currently queued.
    pub const fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Returns the earliest `Instant` when a pending resize is allowed to flush.
    pub fn next_deadline(&self, interval: Duration) -> Option<Instant> {
        self.pending.map(|_| self.last_flush + interval)
    }

    /// Returns `true` when queued dimensions are eligible to flush for `interval`.
    pub fn is_due(&self, now: Instant, interval: Duration) -> bool {
        self.pending.is_some() && now.duration_since(self.last_flush) >= interval
    }

    /// Consumes and returns the pending dimensions when `interval` has elapsed since the previous flush.
    pub fn take_if_due(&mut self, now: Instant, interval: Duration) -> Option<(u32, u32)> {
        let size = self.pending?;
        if now.duration_since(self.last_flush) >= interval {
            self.pending = None;
            self.last_flush = now;
            Some(size)
        } else {
            None
        }
    }

    /// Consumes and returns any queued dimensions immediately, updating the flush timestamp.
    pub fn take_pending(&mut self, now: Instant) -> Option<(u32, u32)> {
        let size = self.pending.take()?;
        self.last_flush = now;
        Some(size)
    }

    /// Clears any pending resize and updates the flush timestamp after an immediate flush.
    pub fn mark_flushed(&mut self, now: Instant) {
        self.pending = None;
        self.last_flush = now;
    }
}

pub(crate) fn absorb_deferred_redraw(
    slot: &mut Option<Instant>,
    delay: Option<Duration>,
    now: Instant,
) -> bool {
    if let Some(d) = delay
        && let Some(candidate) = now.checked_add(d)
    {
        *slot = Some(slot.map_or(candidate, |cur| cur.min(candidate)));
    }
    if slot.is_some_and(|dl| now >= dl) {
        *slot = None;
        true
    } else {
        false
    }
}

pub(crate) fn merge_deadline_control_flow(
    flow: ControlFlow,
    deadline: Option<Instant>,
) -> ControlFlow {
    let Some(target) = deadline else {
        return flow;
    };
    match flow {
        ControlFlow::Poll => ControlFlow::Poll,
        ControlFlow::Wait => ControlFlow::WaitUntil(target),
        ControlFlow::WaitUntil(t) => ControlFlow::WaitUntil(t.min(target)),
    }
}

pub(crate) fn merge_resize_control_flow(
    flow: ControlFlow,
    coalescer: &ResizeCoalescer,
    monitor_interval: Duration,
) -> ControlFlow {
    merge_deadline_control_flow(flow, coalescer.next_deadline(monitor_interval))
}

/// Converts a `winit::event::TouchPhase` to a platform-neutral [`TouchPhaseKind`].
pub fn touch_phase_from_winit(phase: TouchPhase) -> TouchPhaseKind {
    match phase {
        TouchPhase::Started => TouchPhaseKind::Started,
        TouchPhase::Moved => TouchPhaseKind::Moved,
        TouchPhase::Ended => TouchPhaseKind::Ended,
        TouchPhase::Cancelled => TouchPhaseKind::Cancelled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_rate_estimator_converges_and_ignores_idle_pauses() {
        let mut est = RefreshRateEstimator::new();
        let t0 = Instant::now();
        est.record_present(t0);
        assert!(est.estimated_interval().is_none());

        let step_144 = Duration::from_micros(6_944);
        let mut t = t0;
        for _ in 0..8 {
            t += step_144;
            est.record_present(t);
        }
        let d144 = est.estimated_interval().expect("144Hz estimate");
        assert!(
            (d144.as_micros() as i64 - 6_944).abs() <= 50,
            "expected ~6944us, got {d144:?}"
        );

        // 500ms idle pause must not poison the estimate.
        t += Duration::from_millis(500);
        est.record_present(t);
        let after_pause = est.estimated_interval().expect("post-pause estimate");
        assert_eq!(after_pause, d144);

        let step_240 = Duration::from_micros(4_167);
        for _ in 0..24 {
            t += step_240;
            est.record_present(t);
        }
        let d240 = est.estimated_interval().expect("240Hz estimate");
        assert!(
            (d240.as_micros() as i64 - 4_167).abs() <= 50,
            "expected ~4167us, got {d240:?}"
        );
    }

    #[test]
    fn retry_backoff_blocks_poll_needs_frame_and_uncapped_polling() {
        let interval = Duration::from_millis(64);
        let last_frame = Instant::now();
        let now = last_frame + Duration::from_millis(10);
        let decision = decide_idle_redraw(IdleRedrawQuery {
            poll_needs_frame: true,
            vsync_paced: true,
            animation: AnimationActivity::Active,
            retry: RetryBackoff::Active,
            pacing: FramePacingMode::Uncapped,
            elapsed_since_last: now.duration_since(last_frame),
            eff_interval: interval,
        });
        assert!(!decision.request_redraw);
        assert_eq!(decision.effective_pacing, FramePacingMode::DisplayNative);
        let flow = crate::session::clamp_display_native_deadline(
            compute_paced_idle_control_flow(IdlePacingInput {
                is_visible_active: true,
                animation: AnimationActivity::Active,
                caret: CaretBlinkState::Steady,
                pacing: decision.effective_pacing,
                monitor_interval: interval,
                now,
            }),
            decision.effective_pacing,
            true,
            last_frame,
            interval,
            now,
        );
        assert_eq!(flow, ControlFlow::WaitUntil(last_frame + interval));

        let due = decide_idle_redraw(IdleRedrawQuery {
            poll_needs_frame: false,
            vsync_paced: false,
            animation: AnimationActivity::Active,
            retry: RetryBackoff::Active,
            pacing: FramePacingMode::Uncapped,
            elapsed_since_last: interval,
            eff_interval: interval,
        });
        assert!(due.request_redraw);
        assert_eq!(due.effective_pacing, FramePacingMode::DisplayNative);

        let uncapped = decide_idle_redraw(IdleRedrawQuery {
            poll_needs_frame: false,
            vsync_paced: false,
            animation: AnimationActivity::Active,
            retry: RetryBackoff::Inactive,
            pacing: FramePacingMode::Uncapped,
            elapsed_since_last: Duration::from_millis(1),
            eff_interval: Duration::from_millis(16),
        });
        assert!(uncapped.request_redraw);
        assert_eq!(uncapped.effective_pacing, FramePacingMode::Uncapped);
        assert_eq!(
            compute_paced_idle_control_flow(IdlePacingInput {
                is_visible_active: true,
                animation: AnimationActivity::Active,
                caret: CaretBlinkState::Steady,
                pacing: uncapped.effective_pacing,
                monitor_interval: Duration::from_millis(16),
                now,
            }),
            ControlFlow::Poll
        );
    }

    #[test]
    fn absorb_deferred_redraw_handles_far_future_duration_without_panic() {
        let now = Instant::now();
        let mut slot = None;
        assert!(!absorb_deferred_redraw(
            &mut slot,
            Some(Duration::from_micros(u64::MAX)),
            now
        ));
    }
}
