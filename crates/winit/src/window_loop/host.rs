//! Core `StandardWindowHost`, `WindowVisibility`, and tray handle definitions for `window_loop`.

use crate::app_icon::WindowOptions;
use crate::ime_adapter::WinitImeStateCache;
#[cfg(all(feature = "preview", debug_assertions))]
use crate::preview;
use crate::session::EngineSession;
use crate::softbuffer_presenter::DesktopWindowPresenter;
use crate::window_helpers::{KruiWinitEvent, ResizeCoalescer, WindowEventHooks};
use krui_core::{HoveredCursorKind, Mods};
use std::sync::Arc;
use std::time::Instant;
use winit::event_loop::EventLoopProxy;
use winit::window::Window;

/// Owned native system tray handle dropped cleanly on exit.
pub(crate) struct ActiveTrayHost {
    #[cfg(feature = "tray")]
    pub(crate) tray: tray_icon::TrayIcon,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowVisibility {
    Focused,
    Unfocused,
    Hidden,
}

impl WindowVisibility {
    pub(crate) const fn is_focused(self) -> bool {
        matches!(self, Self::Focused)
    }

    pub(crate) const fn is_hidden(self) -> bool {
        matches!(self, Self::Hidden)
    }

    pub(crate) fn set_focused(&mut self, focused: bool) {
        if !self.is_hidden() {
            *self = if focused {
                Self::Focused
            } else {
                Self::Unfocused
            };
        }
    }

    pub(crate) fn reveal(&mut self) {
        if matches!(self, Self::Hidden) {
            *self = Self::Unfocused;
        }
    }
}

#[cfg(all(feature = "preview", debug_assertions))]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreviewDecorState {
    Clean,
    Decorated,
}

pub(crate) struct StandardWindowHost<H: WindowEventHooks> {
    pub(crate) base_title: String,
    pub(crate) last_window_title: String,
    pub(crate) session: EngineSession,
    pub(crate) hooks: H,
    pub(crate) options: WindowOptions,
    pub(crate) window: Option<Arc<Window>>,
    pub(crate) presenter: Option<DesktopWindowPresenter>,
    pub(crate) a11y_adapter: Option<accesskit_winit::Adapter>,
    pub(crate) tray_host: Option<ActiveTrayHost>,
    pub(crate) proxy: EventLoopProxy<KruiWinitEvent>,
    pub(crate) cursor_pos: (f32, f32),
    pub(crate) is_left_mouse_down: bool,
    pub(crate) hook_pointer_buttons: u8,
    pub(crate) visibility: WindowVisibility,
    pub(crate) mods: Mods,
    pub(crate) current_cursor_kind: HoveredCursorKind,
    pub(crate) pointer_lock_active: bool,
    pub(crate) ime_cache: WinitImeStateCache,
    pub(crate) epoch: Instant,
    pub(crate) last_frame: Instant,
    pub(crate) last_touch_time: Instant,
    pub(crate) last_caret_activity: Instant,
    pub(crate) resize_coalescer: ResizeCoalescer,
    pub(crate) cached_monitor_interval: std::time::Duration,
    pub(crate) last_resize_event: Option<Instant>,
    pub(crate) last_present_activity: Option<Instant>,
    pub(crate) deferred_redraw_at: Option<Instant>,
    pub(crate) pending_cursor_pos: Option<winit::dpi::PhysicalPosition<f64>>,
    pub(crate) pending_wheel_delta: Option<(f32, f32)>,
    #[cfg(all(feature = "preview", debug_assertions))]
    pub(crate) last_hot_reload_check: Instant,
    #[cfg(all(feature = "preview", debug_assertions))]
    pub(crate) hot_reloader: Option<preview::DevFileWatcher>,
    #[cfg(all(feature = "preview", debug_assertions))]
    pub(crate) preview_decor_state: PreviewDecorState,
}
