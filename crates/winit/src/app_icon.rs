//! Application window icon decoding and desktop close/tray launch options.

pub(crate) mod icon;

use crate::tray::TrayConfig;
pub(crate) use icon::apply_window_icon;
pub use icon::{AppIcon, AppIconError, CloseBehavior, MAX_ICON_DIMENSION};
use krui_style::FramePacingMode;

/// Window icon, background-tray residency, frame pacing, and close behavior configuration for desktop windows.
#[derive(Debug, Clone, Default)]
pub struct WindowOptions {
    /// Optional window titlebar/taskbar icon.
    pub icon: Option<AppIcon>,
    /// Action taken on OS `CloseRequested`.
    pub close_behavior: CloseBehavior,
    /// Starts the app hidden in the background tray when `true` (window shown later on command).
    pub start_hidden: bool,
    /// Optional OS system tray icon + native context menu configuration.
    pub tray: Option<TrayConfig>,
    /// Frame pacing / swapchain presentation policy (`LowLatency` by default).
    pub pacing_mode: FramePacingMode,
    /// Optional initial logical window position `(x, y)` applied on window creation.
    pub initial_position: Option<(i32, i32)>,
}

impl WindowOptions {
    /// Sets the initial window position `(x, y)` in logical screen coordinates.
    #[must_use]
    pub const fn with_position(mut self, x: i32, y: i32) -> Self {
        self.initial_position = Some((x, y));
        self
    }
}

impl WindowOptions {
    /// Sets the desktop window icon.
    pub fn with_icon(mut self, icon: AppIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Sets how `CloseRequested` is handled (`Exit` or `HideToTray`).
    pub fn with_close_behavior(mut self, close_behavior: CloseBehavior) -> Self {
        self.close_behavior = close_behavior;
        self
    }

    /// Starts the window hidden so the application stays resident in the tray until opened.
    pub fn with_start_hidden(mut self, start_hidden: bool) -> Self {
        self.start_hidden = start_hidden;
        self
    }

    /// Attaches a cross-platform OS system tray icon and native context menu.
    pub fn with_tray(mut self, tray: TrayConfig) -> Self {
        self.tray = Some(tray);
        self
    }

    /// Sets the frame pacing and swapchain presentation policy ([`FramePacingMode`]).
    pub fn with_pacing_mode(mut self, pacing_mode: FramePacingMode) -> Self {
        self.pacing_mode = pacing_mode;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_window_icon_populates_window_and_windows_taskbar_icon() {
        let icon = AppIcon::from_rgba(vec![255; 16 * 16 * 4], 16, 16).expect("valid 16x16 icon");
        let attrs = apply_window_icon(winit::window::Window::default_attributes(), Some(&icon));
        assert!(attrs.window_icon.is_some());

        let none_attrs = apply_window_icon(winit::window::Window::default_attributes(), None);
        assert!(none_attrs.window_icon.is_none());
    }
}
