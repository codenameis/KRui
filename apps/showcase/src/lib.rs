//! Multi-theme showcase entrypoint used by desktop and WebAssembly hosts.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

#[cfg(feature = "charts")]
pub mod chart_bridge;
#[cfg(feature = "charts")]
mod city_glb;
#[cfg(feature = "charts")]
mod city_json;
#[cfg(feature = "charts")]
pub mod city_mesh;
#[cfg(feature = "charts")]
pub mod city_shader;
#[cfg(feature = "desktop-runtime")]
pub mod gpu3d_hook;
pub mod ui;

use ::ui::{DefaultStylesheet, Provide, Use};
use krui::controls::themes::{BuiltInTheme, SLOT_COMMON_THEME};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

thread_local! {
    static ACTIVE_SHOWCASE_THEME_IDX: Cell<u8> = const { Cell::new(0) };
}

/// Returns the active main showcase theme index (`0..=2`).
#[must_use]
pub fn active_showcase_theme_index() -> u8 {
    ACTIVE_SHOWCASE_THEME_IDX.with(Cell::get)
}

/// Converts a canonical showcase theme index (`0..=2`) into [`BuiltInTheme`].
#[must_use]
pub const fn showcase_theme_from_index(idx: u8) -> BuiltInTheme {
    match idx {
        1 => BuiltInTheme::TailwindCss,
        2 => BuiltInTheme::LiquidGlass,
        _ => BuiltInTheme::Material3Expressive,
    }
}

/// Converts a [`BuiltInTheme`] into its canonical showcase index (`0..=2`).
#[must_use]
pub const fn showcase_theme_to_index(theme: BuiltInTheme) -> u8 {
    match theme {
        BuiltInTheme::Material3Expressive => 0,
        BuiltInTheme::TailwindCss => 1,
        BuiltInTheme::LiquidGlass => 2,
    }
}

/// Default stylesheet marker installing whichever main showcase theme is currently active.
pub struct ActiveShowcaseTheme;

impl DefaultStylesheet for ActiveShowcaseTheme {
    fn initial() -> Option<(&'static str, &'static str)> {
        let theme = showcase_theme_from_index(ACTIVE_SHOWCASE_THEME_IDX.with(Cell::get));
        Some((SLOT_COMMON_THEME, theme.css()))
    }
}

/// Thread-safe runtime flags injected into showcase views via [`Provide`].
#[derive(Debug)]
pub struct ShowcaseRuntimeFlags {
    gpu_3d_available: AtomicBool,
    dark_mode: AtomicBool,
    active_theme: AtomicU8,
    city_file_override: Option<String>,
}

impl Default for ShowcaseRuntimeFlags {
    fn default() -> Self {
        Self::new(false)
    }
}

impl ShowcaseRuntimeFlags {
    /// Creates runtime flags with explicit GPU 3D availability.
    #[must_use]
    pub const fn new(gpu_3d: bool) -> Self {
        Self::with_city_file(gpu_3d, None)
    }

    /// Creates runtime flags with explicit GPU 3D availability and optional external city file path.
    #[must_use]
    pub const fn with_city_file(gpu_3d: bool, city_file_override: Option<String>) -> Self {
        Self {
            gpu_3d_available: AtomicBool::new(gpu_3d),
            dark_mode: AtomicBool::new(false),
            active_theme: AtomicU8::new(0),
            city_file_override,
        }
    }

    /// Returns `true` when the desktop `wgpu` 3D viewport backend is active.
    #[must_use]
    pub fn is_gpu_3d_available(&self) -> bool {
        self.gpu_3d_available.load(Ordering::Acquire)
    }

    /// Enables or disables the desktop `wgpu` 3D viewport path (e.g., on fallback).
    pub fn set_gpu_3d_available(&self, value: bool) {
        self.gpu_3d_available.store(value, Ordering::Release);
    }

    /// Returns `true` when the showcase shell is in dark mode.
    #[must_use]
    pub fn is_dark_mode(&self) -> bool {
        self.dark_mode.load(Ordering::Acquire)
    }

    /// Updates the showcase shell dark mode flag.
    pub fn set_dark_mode(&self, value: bool) {
        self.dark_mode.store(value, Ordering::Release);
    }

    /// Returns the currently selected main showcase theme index (`0..=2`).
    #[must_use]
    pub fn active_theme_index(&self) -> u8 {
        self.active_theme.load(Ordering::Acquire)
    }

    /// Returns the currently selected main showcase [`BuiltInTheme`].
    #[must_use]
    pub fn active_theme(&self) -> BuiltInTheme {
        showcase_theme_from_index(self.active_theme_index())
    }

    /// Updates the active main showcase theme for Pages 1, 5, and 6.
    pub fn set_active_theme(&self, theme: BuiltInTheme) {
        let idx = showcase_theme_to_index(theme);
        self.active_theme.store(idx, Ordering::Release);
        ACTIVE_SHOWCASE_THEME_IDX.with(|c| c.set(idx));
    }

    /// Returns the optional external 3D city model path passed via `--city-file`.
    #[must_use]
    pub fn city_file_override(&self) -> Option<&str> {
        self.city_file_override.as_deref()
    }
}

/// Root application context shared across desktop and WebAssembly showcase hosts.
#[derive(Debug)]
pub struct ShowcaseApp {
    runtime: Arc<ShowcaseRuntimeFlags>,
}

impl Default for ShowcaseApp {
    fn default() -> Self {
        Self::new()
    }
}

impl ShowcaseApp {
    /// Creates a new default showcase context (CPU 3D path).
    #[must_use]
    pub fn new() -> Self {
        Self::with_options(false, None)
    }

    /// Creates a showcase context configuring whether 3D viewports use desktop `wgpu`.
    #[must_use]
    pub fn with_gpu_3d(gpu_3d: bool) -> Self {
        Self::with_options(gpu_3d, None)
    }

    /// Creates a showcase context configuring desktop `wgpu` and optional `--city-file` path.
    #[must_use]
    pub fn with_options(gpu_3d: bool, city_file: Option<String>) -> Self {
        ACTIVE_SHOWCASE_THEME_IDX.with(|c| c.set(0));
        let runtime = Arc::new(ShowcaseRuntimeFlags::with_city_file(gpu_3d, city_file));
        #[cfg(feature = "charts")]
        {
            chart_bridge::set_shared_runtime(Arc::clone(&runtime));
            chart_bridge::set_gpu_3d_enabled(gpu_3d);
            chart_bridge::set_city_file_override(
                runtime.city_file_override().map(ToOwned::to_owned),
            );
            chart_bridge::sync_showcase_theme(
                BuiltInTheme::Material3Expressive,
                krui::ColorScheme::Light,
            );
        }
        Self { runtime }
    }

    /// Returns the shared [`ShowcaseRuntimeFlags`] handle.
    #[must_use]
    pub fn runtime(&self) -> Arc<ShowcaseRuntimeFlags> {
        Arc::clone(&self.runtime)
    }
}

impl Provide<ShowcaseRuntimeFlags> for ShowcaseApp {
    fn provide(&self) -> Use<ShowcaseRuntimeFlags> {
        Use::from_arc(Arc::clone(&self.runtime))
    }
}
