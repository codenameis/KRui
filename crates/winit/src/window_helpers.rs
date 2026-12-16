//! Helper utilities (`KruiWinitEvent`, `compute_idle_control_flow`, `key_info_from_winit`,
//! `apply_key_action`, `WindowEventHooks`) for `krui-winit`.

use crate::clipboard::{get_clipboard_text, set_clipboard_text};
use crate::session::EngineSession;
use krui_core::{HoveredCursorKind, KeyAction, KeyInfo, Mods, TouchPhaseKind, ViewTree};
use krui_signals::UiWaker;
use krui_style::FramePacingMode;
use std::time::{Duration, Instant};
use winit::event::{KeyEvent, Modifiers, MouseButton, TouchPhase};
use winit::event_loop::{ControlFlow, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::window::CursorIcon;

/// Frame-pacing interval (8,333 microseconds = 120 Hz) used while `FrameClock` animations are active.
pub const FRAME_PACE_120HZ: Duration = Duration::from_micros(8_333);

/// Idle duration after keyboard/pointer/IME activity before caret blink redraws suspend (`0%` idle CPU).
pub const CARET_BLINK_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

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
        let _ = self.proxy.send_event(KruiWinitEvent::WakeUi);
    }
}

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

/// Converts a display refresh rate in millihertz (from `MonitorHandle::refresh_rate_millihertz`)
/// into a per-frame pacing duration without any 120Hz software cap (defaults to 60Hz when `None`).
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

/// Computes `ControlFlow` for active desktop windows honoring [`FramePacingMode`] and native monitor cadence.
///
/// Hidden or minimized windows (`!is_visible_active`) always suspend polling (`Wait` unless preview watcher needs 150ms poll).
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "Public paced control-flow helper takes explicit boolean activity flags"
)]
pub fn compute_paced_idle_control_flow(
    is_visible_active: bool,
    has_active_animations: bool,
    should_blink_caret: bool,
    has_preview_watcher: bool,
    pacing: FramePacingMode,
    monitor_interval: Duration,
    now: Instant,
) -> ControlFlow {
    if !is_visible_active {
        return if has_preview_watcher {
            ControlFlow::WaitUntil(now + Duration::from_millis(150))
        } else {
            ControlFlow::Wait
        };
    }
    match pacing {
        FramePacingMode::Uncapped => ControlFlow::Poll,
        FramePacingMode::LowLatency if has_active_animations => ControlFlow::Poll,
        FramePacingMode::DisplayNative if has_active_animations => {
            ControlFlow::WaitUntil(now + monitor_interval)
        }
        _ if has_preview_watcher => ControlFlow::WaitUntil(now + Duration::from_millis(150)),
        _ if should_blink_caret => ControlFlow::WaitUntil(now + Duration::from_millis(500)),
        _ => ControlFlow::Wait,
    }
}

/// Coalesces high-frequency OS `WindowEvent::Resized` streams to at most one swapchain/layout flush
/// per monitor refresh interval while guaranteeing the final requested dimensions are never dropped.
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

/// Optional application hooks for customizing window keyboard shortcuts, navigation, and window titles.
pub trait WindowEventHooks {
    /// Invoked on event loop ticks; returning `Some(...)` triggers optional preview path reload + redraw.
    fn on_tick(&mut self, _session: &mut EngineSession) -> Option<Option<String>> {
        None
    }

    /// Invoked before standard key routing; returning `Some(...)` consumes the key event.
    fn on_key_down(
        &mut self,
        _session: &mut EngineSession,
        _key_info: &KeyInfo,
        _mods: Mods,
    ) -> Option<Option<String>> {
        None
    }

    /// Invoked on mouse button press/release before DOM click/drag routing.
    /// `button`: `0` = left, `1` = middle, `2` = right. Returning `Some(...)` consumes the event.
    fn on_pointer_button(
        &mut self,
        _session: &mut EngineSession,
        _x: f32,
        _y: f32,
        _button: u8,
        _pressed: bool,
        _mods: Mods,
    ) -> Option<Option<String>> {
        None
    }

    /// Invoked when an active hook-captured pointer interaction is cancelled
    /// (for example, window focus loss). Returning `Some(...)` triggers redraw.
    fn on_pointer_cancel(&mut self, _session: &mut EngineSession) -> Option<Option<String>> {
        None
    }

    /// Invoked after pointer movement has been routed through the view tree.
    fn on_pointer_moved(
        &mut self,
        _session: &mut EngineSession,
        _x: f32,
        _y: f32,
        _mods: Mods,
    ) -> bool {
        false
    }

    /// Invoked before standard scroll routing; returning `Some(...)` consumes the wheel event.
    fn on_mouse_wheel(
        &mut self,
        _session: &mut EngineSession,
        _x: f32,
        _y: f32,
        _dy: f32,
        _mods: Mods,
    ) -> Option<Option<String>> {
        None
    }

    /// Invoked on each frame right before scene presentation (ideal for updating
    /// `RawWgpuViewport` / `ExternalTextureId` 3D viewports after layout/input ticks).
    fn on_before_present(&mut self, _session: &mut EngineSession, _dt_secs: f32) {}

    /// Returns `true` when external host animations (e.g. live 3D orbits or streams)
    /// require continuous 120Hz frame pacing across idle waits.
    fn has_active_animations(&self, _session: &EngineSession) -> bool {
        false
    }

    /// Invoked at the start of every redraw with real frame delta `dt_secs` before
    /// building the scene, enabling frame-locked signal/viewport updates.
    fn on_frame(&mut self, _session: &mut EngineSession, _dt_secs: f32) {}

    /// Invoked after rendering each frame; returning `Some(title)` updates the native window title.
    fn on_after_frame(
        &mut self,
        _session: &EngineSession,
        _frame_us: u128,
        _reload_count: u64,
    ) -> Option<String> {
        None
    }

    /// Invoked when the system tray icon is clicked or a native tray menu item is activated.
    fn on_tray_event(
        &mut self,
        _session: &mut EngineSession,
        _event: &crate::tray::TrayEvent,
    ) -> crate::tray::WindowCommand {
        crate::tray::WindowCommand::None
    }

    /// Polled on event-loop turns to execute UI-initiated window or tray commands.
    fn take_window_command(&mut self, _session: &mut EngineSession) -> crate::tray::WindowCommand {
        crate::tray::WindowCommand::None
    }
}

pub(crate) struct NoopWindowHooks;
impl WindowEventHooks for NoopWindowHooks {}

pub(crate) fn mouse_button_code(button: MouseButton) -> Option<u8> {
    match button {
        MouseButton::Left => Some(0),
        MouseButton::Middle => Some(1),
        MouseButton::Right => Some(2),
        MouseButton::Back => Some(3),
        MouseButton::Forward => Some(4),
        _ => None,
    }
}

pub(crate) fn pointer_button_from_winit(button: MouseButton) -> Option<krui_core::PointerButton> {
    mouse_button_code(button).and_then(krui_core::PointerButton::from_code)
}

/// Converts a `winit::keyboard::Key` and optional text slice into a platform-agnostic [`KeyInfo`].
pub fn key_info_from_logical_key(logical_key: &Key, text: Option<&str>) -> KeyInfo {
    let text = text.map(|s| s.to_string());
    match logical_key {
        Key::Named(NamedKey::Escape) => KeyInfo::Escape,
        Key::Named(NamedKey::Tab) => KeyInfo::Tab,
        Key::Named(NamedKey::Backspace) => KeyInfo::Backspace,
        Key::Named(NamedKey::Delete) => KeyInfo::Delete,
        Key::Named(NamedKey::ArrowLeft) => KeyInfo::ArrowLeft,
        Key::Named(NamedKey::ArrowRight) => KeyInfo::ArrowRight,
        Key::Named(NamedKey::ArrowUp) => KeyInfo::ArrowUp,
        Key::Named(NamedKey::ArrowDown) => KeyInfo::ArrowDown,
        Key::Named(NamedKey::Home) => KeyInfo::Home,
        Key::Named(NamedKey::End) => KeyInfo::End,
        Key::Named(NamedKey::PageUp) => KeyInfo::PageUp,
        Key::Named(NamedKey::PageDown) => KeyInfo::PageDown,
        Key::Named(NamedKey::Enter) => KeyInfo::Enter,
        Key::Named(NamedKey::Space) => KeyInfo::Space,
        Key::Character(ch) => KeyInfo::Character {
            logical: ch.to_string(),
            text,
        },
        Key::Named(named) => KeyInfo::Other(format!("{named:?}")),
        Key::Unidentified(_) | Key::Dead(_) => {
            if let Some(raw) = text {
                if !raw.is_empty() && !raw.chars().all(char::is_control) {
                    return KeyInfo::Character {
                        logical: raw.clone(),
                        text: Some(raw),
                    };
                }
            }
            KeyInfo::Other(String::new())
        }
    }
}

/// Converts a `winit::event::KeyEvent` into a platform-agnostic [`KeyInfo`].
pub fn key_info_from_winit(event: &KeyEvent) -> KeyInfo {
    key_info_from_logical_key(&event.logical_key, event.text.as_deref())
}

/// Executes a [`KeyAction`] produced by `route_key` against `tree` (and the system clipboard).
pub fn apply_key_action(tree: &mut ViewTree, action: KeyAction) -> bool {
    match action {
        KeyAction::None => false,
        KeyAction::ClearFocus => tree.clear_focus(),
        KeyAction::FocusTab { shift } => tree.dispatch_key_tab(shift).is_some(),
        KeyAction::Backspace => tree.dispatch_backspace(),
        KeyAction::Delete => tree.dispatch_delete(),
        KeyAction::DeleteWordBackward => tree.dispatch_delete_word_backward(),
        KeyAction::DeleteWordForward => tree.dispatch_delete_word_forward(),
        KeyAction::CursorLeft => tree.dispatch_cursor_left(),
        KeyAction::CursorRight => tree.dispatch_cursor_right(),
        KeyAction::CursorUp => tree.dispatch_cursor_up(),
        KeyAction::CursorDown => tree.dispatch_cursor_down(),
        KeyAction::CursorHome => tree.dispatch_cursor_home(),
        KeyAction::CursorEnd => tree.dispatch_cursor_end(),
        KeyAction::SelectLeft => tree.dispatch_select_left(),
        KeyAction::SelectRight => tree.dispatch_select_right(),
        KeyAction::SelectUp => tree.dispatch_select_up(),
        KeyAction::SelectDown => tree.dispatch_select_down(),
        KeyAction::SelectHome => tree.dispatch_select_home(),
        KeyAction::SelectEnd => tree.dispatch_select_end(),
        KeyAction::WordLeft => tree.dispatch_word_left(),
        KeyAction::WordRight => tree.dispatch_word_right(),
        KeyAction::SelectWordLeft => tree.dispatch_select_word_left(),
        KeyAction::SelectWordRight => tree.dispatch_select_word_right(),
        KeyAction::Enter => tree.dispatch_key_enter(),
        KeyAction::Space => tree.dispatch_key_space(),
        KeyAction::InsertText(txt) => tree.dispatch_text_input(&txt),
        KeyAction::SelectAll => tree.select_all(),
        KeyAction::Copy => tree.selected_text().is_some_and(|txt| {
            set_clipboard_text(&txt);
            true
        }),
        KeyAction::Cut => tree.cut_selected_text().is_some_and(|txt| {
            set_clipboard_text(&txt);
            true
        }),
        KeyAction::Paste => {
            let clip = get_clipboard_text();
            !clip.is_empty() && tree.dispatch_text_input(&clip)
        }
        KeyAction::Undo => tree.dispatch_undo(),
        KeyAction::Redo => tree.dispatch_redo(),
        KeyAction::PageUp => tree.dispatch_page_up(),
        KeyAction::PageDown => tree.dispatch_page_down(),
        KeyAction::ScrollUp => tree.dispatch_scroll_up(),
        KeyAction::ScrollDown => tree.dispatch_scroll_down(),
    }
}

pub(crate) fn run_headless_window_session(title: &str, session: &mut EngineSession) {
    let first = session.step_frame(1.0 / 120.0);
    let tree = &mut session.tree;
    session.reactive_session.enter(|| {
        let _ = tree.dispatch_key_tab(false);
        let _ = tree.dispatch_key_activate();
        let _ = tree.dispatch_key_tab(false);
        let _ = tree.dispatch_text_input("A4");
    });
    for _ in 0..120 {
        let _ = session.step_frame(1.0 / 120.0);
    }
    println!(
        "[{title}] Headless 120-frame OK: nodes={}, relayouts={}, first_frame_us={}us",
        session.tree.node_count(),
        first.total_relayout_passes,
        first.total_frame_us
    );
}

pub(crate) fn cursor_icon_from_kind(kind: HoveredCursorKind) -> Option<CursorIcon> {
    Some(match kind {
        HoveredCursorKind::None => return None,
        HoveredCursorKind::Default => CursorIcon::Default,
        HoveredCursorKind::Pointer => CursorIcon::Pointer,
        HoveredCursorKind::Text => CursorIcon::Text,
        HoveredCursorKind::Crosshair => CursorIcon::Crosshair,
        HoveredCursorKind::Move => CursorIcon::Move,
        HoveredCursorKind::Grab => CursorIcon::Grab,
        HoveredCursorKind::Grabbing => CursorIcon::Grabbing,
        HoveredCursorKind::EwResize => CursorIcon::EwResize,
        HoveredCursorKind::NsResize => CursorIcon::NsResize,
        HoveredCursorKind::NeswResize => CursorIcon::NeswResize,
        HoveredCursorKind::NwseResize => CursorIcon::NwseResize,
        HoveredCursorKind::ColResize => CursorIcon::ColResize,
        HoveredCursorKind::RowResize => CursorIcon::RowResize,
        HoveredCursorKind::NotAllowed => CursorIcon::NotAllowed,
        HoveredCursorKind::Wait => CursorIcon::Wait,
        HoveredCursorKind::Progress => CursorIcon::Progress,
        HoveredCursorKind::ZoomIn => CursorIcon::ZoomIn,
        HoveredCursorKind::ZoomOut => CursorIcon::ZoomOut,
        HoveredCursorKind::Help => CursorIcon::Help,
        HoveredCursorKind::Copy => CursorIcon::Copy,
        HoveredCursorKind::Alias => CursorIcon::Alias,
        HoveredCursorKind::Cell => CursorIcon::Cell,
        HoveredCursorKind::AllScroll => CursorIcon::AllScroll,
    })
}

pub(crate) fn apply_window_cursor(
    win: &winit::window::Window,
    kind: HoveredCursorKind,
    pointer_locked: bool,
) {
    if pointer_locked {
        win.set_cursor_visible(false);
        return;
    }
    match cursor_icon_from_kind(kind) {
        Some(icon) => {
            win.set_cursor(icon);
            win.set_cursor_visible(true);
        }
        None => win.set_cursor_visible(false),
    }
}

pub(crate) fn mods_from_winit(mods: &Modifiers) -> Mods {
    let s = mods.state();
    Mods {
        ctrl: s.control_key(),
        alt: s.alt_key(),
        shift: s.shift_key(),
        super_key: s.super_key(),
    }
}
