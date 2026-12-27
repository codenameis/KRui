//! Helper utilities (`KruiWinitEvent`, `compute_idle_control_flow`, `key_info_from_winit`,
//! `apply_key_action`, `WindowEventHooks`) for `krui-winit`.

mod hooks;
pub(crate) mod idle_flow;
pub(crate) mod key_action;

pub(crate) use self::hooks::{
    apply_window_cursor, mods_from_winit, mouse_button_code, pointer_button_from_winit,
    run_headless_window_session, NoopWindowHooks,
};
pub use self::hooks::{key_info_from_logical_key, key_info_from_winit, WindowEventHooks};
pub use idle_flow::{
    compute_idle_control_flow, compute_window_idle_control_flow, CARET_BLINK_IDLE_TIMEOUT,
    FRAME_PACE_120HZ,
};
pub use key_action::apply_key_action;
use krui_core::TouchPhaseKind;
use krui_signals::UiWaker;
use krui_style::FramePacingMode;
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

pub(crate) fn active_monitor_interval(window: Option<&winit::window::Window>) -> Duration {
    let mhz = window
        .and_then(|w| w.current_monitor())
        .and_then(|m| m.refresh_rate_millihertz());
    monitor_refresh_interval(mhz)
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

/// Inputs governing desktop idle `ControlFlow` pacing.
#[derive(Debug, Clone, Copy)]
pub struct IdlePacingInput {
    pub is_visible_active: bool,
    pub animation: AnimationActivity,
    pub caret: CaretBlinkState,
    pub has_preview_watcher: bool,
    pub pacing: FramePacingMode,
    pub monitor_interval: Duration,
    pub now: Instant,
}

/// Computes `ControlFlow` for active desktop windows honoring [`FramePacingMode`] and monitor cadence.
pub fn compute_paced_idle_control_flow(input: IdlePacingInput) -> ControlFlow {
    if !input.is_visible_active {
        return if input.has_preview_watcher {
            ControlFlow::WaitUntil(input.now + Duration::from_millis(150))
        } else {
            ControlFlow::Wait
        };
    }
    let has_anim = input.animation == AnimationActivity::Active;
    let should_blink = input.caret == CaretBlinkState::Blinking;
    match input.pacing {
        FramePacingMode::Uncapped => ControlFlow::Poll,
        FramePacingMode::LowLatency | FramePacingMode::DisplayNative if has_anim => {
            ControlFlow::WaitUntil(input.now + input.monitor_interval)
        }
        _ if input.has_preview_watcher => {
            ControlFlow::WaitUntil(input.now + Duration::from_millis(150))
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
    if let Some(d) = delay {
        let candidate = now + d;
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
