//! Core `StandardWindowHost`, `WindowVisibility`, and tray handle definitions for `window_loop`.

use crate::app_icon::WindowOptions;
use crate::frame_pacing::{KruiWinitEvent, ResizeCoalescer, WindowEventHooks};
use crate::ime_adapter::WinitImeStateCache;
use crate::session::EngineSession;
use crate::softbuffer_presenter::DesktopWindowPresenter;
use krui_host_api::{HostedApp, NextFrame};
use krui_style::CursorStyle;
use krui_ui_types::{Mods, Timestamp};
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RepaintMode {
    Normal,
    ForceFull,
}

#[cfg(feature = "gpu")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WgpuUpgradeState {
    Idle,
    SurfaceFailed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PointerLockState {
    Inactive,
    Locked,
    PendingUngrab,
}

impl PointerLockState {
    pub(crate) const fn is_locked(self) -> bool {
        matches!(self, Self::Locked)
    }
}

pub(crate) struct StandardWindowHost<A: HostedApp, H: WindowEventHooks<A>> {
    pub(crate) base_title: String,
    pub(crate) last_window_title: String,
    pub(crate) session: EngineSession<A>,
    pub(crate) hooks: H,
    pub(crate) options: WindowOptions,
    pub(crate) window: Option<Arc<Window>>,
    pub(crate) presenter: Option<DesktopWindowPresenter>,
    pub(crate) a11y_adapter: Option<accesskit_winit::Adapter>,
    pub(crate) tray_host: Option<ActiveTrayHost>,
    pub(crate) proxy: EventLoopProxy<KruiWinitEvent>,
    pub(crate) cursor_pos: (f32, f32),
    pub(crate) is_left_mouse_down: bool,
    pub(crate) a11y_dirty: bool,
    pub(crate) last_next_frame: NextFrame,
    pub(crate) hook_pointer_buttons: u8,
    pub(crate) visibility: WindowVisibility,
    pub(crate) mods: Mods,
    pub(crate) current_cursor_style: CursorStyle,
    pub(crate) pointer_lock: PointerLockState,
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
    pub(crate) repaint_mode: RepaintMode,
    #[cfg(feature = "gpu")]
    pub(crate) wgpu_upgrade_state: WgpuUpgradeState,
}

impl<A: HostedApp, H: WindowEventHooks<A>> StandardWindowHost<A, H> {
    pub(crate) fn now_ts(&self) -> Timestamp {
        Timestamp::from_micros(self.epoch.elapsed().as_micros() as u64)
    }

    pub(crate) fn apply_platform_window_title(&mut self, title: String) {
        if title != self.last_window_title {
            if let Some(win) = &self.window {
                win.set_title(&title);
            }
            self.last_window_title = title;
        }
    }
}
