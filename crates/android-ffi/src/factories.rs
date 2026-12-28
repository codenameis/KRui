//! Pure leaf factory registry and pixel unpremultiply helper for `krui-android-ffi`.
//!
//! Extracted to break the internal `widget_host -> owner -> session` module cycle so the crate
//! forms a strict DAG: `jni_entrypoints -> owner -> {session, widget_host} -> factories`.

use krui_host_api::{HostedApp, WidgetSnapshotApp};
use krui_ui_types::WidgetRenderConfig;
use std::sync::{Mutex, OnceLock};

/// Rust-side factory creating a [`HostedApp`] for JNI `nativeSessionOp(CREATE)`.
pub type AndroidAppFactory =
    Box<dyn Fn(u32, u32, f32, bool) -> Box<dyn HostedApp> + Send + 'static>;

/// Rust-side factory creating a [`WidgetSnapshotApp`] for JNI `nativeWidgetOp(CREATE)`.
pub type AndroidWidgetFactory =
    Box<dyn Fn(WidgetRenderConfig) -> Box<dyn WidgetSnapshotApp> + Send + 'static>;

fn app_factory_slot() -> &'static Mutex<Option<AndroidAppFactory>> {
    static SLOT: OnceLock<Mutex<Option<AndroidAppFactory>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn widget_factory_slot() -> &'static Mutex<Option<AndroidWidgetFactory>> {
    static SLOT: OnceLock<Mutex<Option<AndroidWidgetFactory>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// Registers the Rust-side [`HostedApp`] factory invoked by `create_registered_session`.
pub fn set_android_app_factory(factory: AndroidAppFactory) {
    let mut guard = app_factory_slot().lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(factory);
}

/// Registers the Rust-side [`WidgetSnapshotApp`] factory invoked by `create_registered_widget_host`.
pub fn set_android_widget_factory(factory: AndroidWidgetFactory) {
    let mut guard = widget_factory_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    *guard = Some(factory);
}

pub(crate) fn build_default_app(
    width_px: u32,
    height_px: u32,
    scale_factor: f32,
    prefer_gpu: bool,
) -> Option<Box<dyn HostedApp>> {
    let guard = app_factory_slot().lock().unwrap_or_else(|e| e.into_inner());
    guard
        .as_ref()
        .map(|f| f(width_px, height_px, scale_factor, prefer_gpu))
}

pub(crate) fn build_default_widget(
    config: WidgetRenderConfig,
) -> Option<Box<dyn WidgetSnapshotApp>> {
    let guard = widget_factory_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    guard.as_ref().map(|f| f(config))
}

#[inline]
pub(crate) fn unpremultiply_channel(c: u8, a: u8) -> u8 {
    if a == 0 {
        return 0;
    }
    let a32 = u32::from(a);
    ((u32::from(c) * 255 + a32 / 2) / a32).min(255) as u8
}
