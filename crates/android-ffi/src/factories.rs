//! Pure leaf factory registry and pixel unpremultiply helper for `krui-android-ffi`.
//!
//! Extracted to break the internal `widget_host -> owner -> session` module cycle so the crate
//! forms a strict DAG: `jni_entrypoints -> owner -> {session, widget_host} -> factories`.

use krui_host_api::{HostedApp, WidgetSnapshotApp};
use krui_ui_types::WidgetRenderConfig;
use std::sync::{Arc, Mutex, OnceLock};

/// Rust-side factory creating a [`HostedApp`] for JNI `nativeSessionOp(CREATE)`.
pub type AndroidAppFactory =
    Box<dyn Fn(u32, u32, f32, bool) -> Box<dyn HostedApp> + Send + Sync + 'static>;

/// Rust-side factory creating a [`WidgetSnapshotApp`] for JNI `nativeWidgetOp(CREATE)`.
pub type AndroidWidgetFactory =
    Box<dyn Fn(WidgetRenderConfig) -> Box<dyn WidgetSnapshotApp> + Send + Sync + 'static>;

type SharedAppFactory =
    Arc<dyn Fn(u32, u32, f32, bool) -> Box<dyn HostedApp> + Send + Sync + 'static>;
type SharedWidgetFactory =
    Arc<dyn Fn(WidgetRenderConfig) -> Box<dyn WidgetSnapshotApp> + Send + Sync + 'static>;

fn app_factory_slot() -> &'static Mutex<Option<SharedAppFactory>> {
    static SLOT: OnceLock<Mutex<Option<SharedAppFactory>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn widget_factory_slot() -> &'static Mutex<Option<SharedWidgetFactory>> {
    static SLOT: OnceLock<Mutex<Option<SharedWidgetFactory>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// Registers the Rust-side [`HostedApp`] factory invoked by `create_registered_session`.
pub fn set_android_app_factory(factory: AndroidAppFactory) {
    let wrapped: SharedAppFactory = Arc::from(factory);
    let prev = {
        let mut guard = app_factory_slot().lock().unwrap_or_else(|e| e.into_inner());
        guard.replace(wrapped)
    };
    app_factory_slot().clear_poison();
    drop(prev);
}

/// Registers the Rust-side [`WidgetSnapshotApp`] factory invoked by `create_registered_widget_host`.
pub fn set_android_widget_factory(factory: AndroidWidgetFactory) {
    let wrapped: SharedWidgetFactory = Arc::from(factory);
    let prev = {
        let mut guard = widget_factory_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.replace(wrapped)
    };
    widget_factory_slot().clear_poison();
    drop(prev);
}

pub(crate) fn build_default_app(
    width_px: u32,
    height_px: u32,
    scale_factor: f32,
    prefer_gpu: bool,
) -> Option<Box<dyn HostedApp>> {
    let factory = app_factory_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()?;
    Some(factory(width_px, height_px, scale_factor, prefer_gpu))
}

pub(crate) fn build_default_widget(
    config: WidgetRenderConfig,
) -> Option<Box<dyn WidgetSnapshotApp>> {
    let factory = widget_factory_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()?;
    Some(factory(config))
}

#[inline]
pub(crate) fn unpremultiply_channel(c: u8, a: u8) -> u8 {
    if a == 0 {
        return 0;
    }
    let a32 = u32::from(a);
    ((u32::from(c) * 255 + a32 / 2) / a32).min(255) as u8
}
