//! Window event hooks, input/key/cursor conversion helpers, and headless session driver.

use super::WinitWakeHandle;
use crate::session::EngineSession;
use krui_core::{HoveredCursorKind, KeyInfo, Mods};
use winit::event::{KeyEvent, Modifiers, MouseButton};
use winit::keyboard::{Key, NamedKey};
use winit::window::CursorIcon;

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
        _pos: (f32, f32),
        _button: u8,
        _pressed: bool,
        _mods: Mods,
    ) -> Option<Option<String>> {
        None
    }

    /// Invoked when an active hook-captured pointer interaction is cancelled.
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

    /// Invoked on each frame right before scene presentation.
    fn on_before_present(&mut self, _session: &mut EngineSession, _dt_secs: f32) {}

    /// Returns `true` when external host animations require continuous 120Hz frame pacing.
    fn has_active_animations(&self, _session: &EngineSession) -> bool {
        false
    }

    /// Invoked at the start of every redraw with real frame delta `dt_secs`.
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

    /// Called once after the `winit` `EventLoop` is constructed so async executors can wake the UI loop.
    fn on_wake_handle_ready(&mut self, _handle: WinitWakeHandle) {}

    /// Runs one frontend turn flush (completed jobs, emit drain, retained-tree prop/binding patch).
    fn on_turn_flush(&mut self, _session: &mut EngineSession) -> bool {
        false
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
        Key::Named(NamedKey::Enter) => KeyInfo::Enter,
        Key::Named(NamedKey::Space) => KeyInfo::Space,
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

pub(crate) fn run_headless_window_session<H: WindowEventHooks>(
    title: &str,
    session: &mut EngineSession,
    hooks: &mut H,
) {
    let _ = hooks.on_turn_flush(session);
    let first = session.step_frame(1.0 / 120.0);
    {
        let tree = &mut session.tree;
        session.reactive_session.enter(|| {
            let _ = tree.dispatch_key_tab(false);
            let _ = tree.dispatch_key_activate();
            let _ = tree.dispatch_key_tab(false);
            let _ = tree.dispatch_text_input("A4");
        });
    }
    let _ = hooks.on_turn_flush(session);
    for _ in 0..120 {
        let _ = hooks.on_turn_flush(session);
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
