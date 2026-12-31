//! Single translation boundary converting `winit` and `accesskit` events into [`HostInputEvent`].
//!
//! Both single-window (`window_loop`, `cursor_routing`, `session`) and multi-window
//! (`multi_window`, `multi_window_runner`) paths share these helpers so every host input
//! variant is constructed in one place.

use krui_a11y::A11yActionRequest;
use krui_host_api::{HostImeCommand, HostInputEvent};
use krui_ui_types::{KeyInfo, Mods, PointerButton, Timestamp, TouchPhaseKind};

/// Normalized pointer move/drag coordinates and modifier snapshot.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PointerMoveInput {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) mods: Mods,
}

/// Normalized pointer button transition routed into [`HostInputEvent::PointerButton`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct PointerButtonInput {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) button: PointerButton,
    pub(crate) pressed: bool,
    pub(crate) mods: Mods,
    pub(crate) now: Timestamp,
}

/// Normalized wheel scroll event routed into [`HostInputEvent::Wheel`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct WheelInput {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) dx: f32,
    pub(crate) dy: f32,
    pub(crate) mods: Mods,
}

/// Normalized touch event routed into [`HostInputEvent::Touch`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct TouchInput {
    pub(crate) id: u64,
    pub(crate) phase: TouchPhaseKind,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) dt_secs: f32,
}

pub(crate) const fn pointer_move(input: PointerMoveInput) -> HostInputEvent {
    HostInputEvent::PointerMove {
        x: input.x,
        y: input.y,
        mods: input.mods,
    }
}

pub(crate) const fn pointer_drag(input: PointerMoveInput) -> HostInputEvent {
    HostInputEvent::PointerDrag {
        x: input.x,
        y: input.y,
        mods: input.mods,
    }
}

pub(crate) const fn pointer_button(input: PointerButtonInput) -> HostInputEvent {
    HostInputEvent::PointerButton {
        x: input.x,
        y: input.y,
        button: input.button,
        pressed: input.pressed,
        mods: input.mods,
        now: input.now,
    }
}

pub(crate) const fn pointer_leave() -> HostInputEvent {
    HostInputEvent::PointerLeave
}

pub(crate) const fn relative_pointer_motion(dx: f32, dy: f32, mods: Mods) -> HostInputEvent {
    HostInputEvent::RelativePointerMotion { dx, dy, mods }
}

pub(crate) const fn wheel(input: WheelInput) -> HostInputEvent {
    HostInputEvent::Wheel {
        x: input.x,
        y: input.y,
        dx: input.dx,
        dy: input.dy,
        mods: input.mods,
    }
}

pub(crate) const fn touch(input: TouchInput) -> HostInputEvent {
    HostInputEvent::Touch {
        id: input.id,
        phase: input.phase,
        x: input.x,
        y: input.y,
        dt_secs: input.dt_secs,
    }
}

pub(crate) fn key(info: KeyInfo, mods: Mods, repeat: bool) -> HostInputEvent {
    HostInputEvent::Key { info, mods, repeat }
}

pub(crate) fn key_up(info: KeyInfo, mods: Mods) -> HostInputEvent {
    HostInputEvent::KeyUp { info, mods }
}

pub(crate) fn ime(ime_ev: winit::event::Ime) -> HostInputEvent {
    HostInputEvent::Ime(HostImeCommand::Event(crate::ime_event_from_winit(ime_ev)))
}

pub(crate) fn clipboard_paste(text: String) -> HostInputEvent {
    HostInputEvent::ClipboardPaste(text)
}

pub(crate) fn a11y_action(request: A11yActionRequest) -> HostInputEvent {
    HostInputEvent::A11yAction(request)
}

pub(crate) const fn window_focus_changed(focused: bool) -> HostInputEvent {
    HostInputEvent::WindowFocusChanged(focused)
}

pub(crate) const fn set_caret_visible(visible: bool) -> HostInputEvent {
    HostInputEvent::SetCaretVisible(visible)
}
