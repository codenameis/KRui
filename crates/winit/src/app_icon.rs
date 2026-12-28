//! Application window icon decoding and close-behavior types.

pub(crate) mod icon;

pub(crate) use icon::apply_window_icon;
pub use icon::{AppIcon, AppIconError, CloseBehavior, MAX_ICON_DIMENSION};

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
