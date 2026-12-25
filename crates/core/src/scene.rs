//! Platform-agnostic scene primitives, 2D canvas drawing commands, and security path validation.

pub use crate::canvas_2d::{
    BatchMarker, BatchRect, BatchSegment, CanvasCommand, CanvasContext2D, CanvasDraw,
    CanvasFillRule, CanvasGradient, CanvasGradientStop, CanvasLineCap, CanvasLineJoin,
    CanvasMarkerShape, CanvasRedrawMode, CanvasStrokePaint, CanvasTextAlign, PathSegment, Size,
};
use krui_style::{Affine2, Color};

/// Clamps per-scene GPU/CPU resource usage so adversarial or pathological content
/// degrades gracefully instead of exhausting memory or hanging the driver (Section 6).
/// Host memory tier used to size GPU atlases, caches, and runtime LRU bounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MemoryBudgetProfile {
    /// Selects low-memory limits on `KRUI_LOW_MEMORY`, ARM Linux, or weak GPUs; desktop otherwise.
    #[default]
    Auto,
    /// Lean unified desktop limits (4 mask layers, 2 color layers, 32 MB image cache).
    Desktop,
    /// Reduced limits tailored for Raspberry Pi / constrained UMA hardware.
    LowMemory,
    /// Ultra-lean LVGL-class profile (512x512 mask atlas, direct swapchain present, tight caches).
    LvglClass,
}

/// Concrete resource limits resolved from a [`MemoryBudgetProfile`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedMemoryBudget {
    pub is_low_memory: bool,
    pub max_mask_atlas_layers: u32,
    pub max_color_atlas_layers: u32,
    pub initial_mask_atlas_dim: u32,
    pub direct_present_without_composed_target: bool,
    pub max_image_cache_bytes: usize,
    pub text_glyph_cache_capacity: usize,
    pub max_cached_text_layouts: usize,
    pub max_lowering_cache_entries: usize,
}

impl ResolvedMemoryBudget {
    /// Default lean desktop memory limits.
    pub const DESKTOP: Self = Self {
        is_low_memory: false,
        max_mask_atlas_layers: 4,
        max_color_atlas_layers: 2,
        initial_mask_atlas_dim: 1_024,
        direct_present_without_composed_target: false,
        max_image_cache_bytes: 32 * 1024 * 1024,
        text_glyph_cache_capacity: 1_024,
        max_cached_text_layouts: 1_024,
        max_lowering_cache_entries: 1_024,
    };

    /// Reduced memory limits for embedded / UMA GPUs.
    pub const LOW_MEMORY: Self = Self {
        is_low_memory: true,
        max_mask_atlas_layers: 2,
        max_color_atlas_layers: 1,
        initial_mask_atlas_dim: 512,
        direct_present_without_composed_target: false,
        max_image_cache_bytes: 16 * 1024 * 1024,
        text_glyph_cache_capacity: 768,
        max_cached_text_layouts: 512,
        max_lowering_cache_entries: 256,
    };

    /// Ultra-lean embedded limits competing directly with LVGL GPU mode.
    pub const LVGL_CLASS: Self = Self {
        is_low_memory: true,
        max_mask_atlas_layers: 2,
        max_color_atlas_layers: 1,
        initial_mask_atlas_dim: 512,
        direct_present_without_composed_target: true,
        max_image_cache_bytes: 8 * 1024 * 1024,
        text_glyph_cache_capacity: 512,
        max_cached_text_layouts: 256,
        max_lowering_cache_entries: 128,
    };
}

impl MemoryBudgetProfile {
    /// Reads `KRUI_LOW_MEMORY` when set to a recognized boolean literal.
    #[must_use]
    pub fn env_override() -> Option<bool> {
        env_low_memory_override()
    }

    /// Resolves this profile into concrete atlas, cache, and LRU bounds.
    #[must_use]
    pub fn resolve(self) -> ResolvedMemoryBudget {
        match self {
            Self::Desktop => ResolvedMemoryBudget::DESKTOP,
            Self::LowMemory => ResolvedMemoryBudget::LOW_MEMORY,
            Self::LvglClass => ResolvedMemoryBudget::LVGL_CLASS,
            Self::Auto => {
                if Self::env_override().unwrap_or_else(is_constrained_host) {
                    ResolvedMemoryBudget::LOW_MEMORY
                } else {
                    ResolvedMemoryBudget::DESKTOP
                }
            }
        }
    }
}

const fn is_constrained_host() -> bool {
    cfg!(all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "arm")
    ))
}

#[cfg(not(target_arch = "wasm32"))]
const LOW_MEMORY_ENV_VAR: &str = "KRUI_LOW_MEMORY";
#[cfg(not(target_arch = "wasm32"))]
const LOW_MEMORY_TRUTHY_TOKENS: &[&str] = &["1", "true", "yes", "on"];
#[cfg(not(target_arch = "wasm32"))]
const LOW_MEMORY_FALSY_TOKENS: &[&str] = &["0", "false", "no", "off"];

#[cfg(not(target_arch = "wasm32"))]
fn env_low_memory_override() -> Option<bool> {
    let val = std::env::var(LOW_MEMORY_ENV_VAR).ok()?;
    let trimmed = val.trim();
    if LOW_MEMORY_TRUTHY_TOKENS
        .iter()
        .any(|token| trimmed.eq_ignore_ascii_case(token))
    {
        Some(true)
    } else if LOW_MEMORY_FALSY_TOKENS
        .iter()
        .any(|token| trimmed.eq_ignore_ascii_case(token))
    {
        Some(false)
    } else {
        None
    }
}

#[cfg(target_arch = "wasm32")]
fn env_low_memory_override() -> Option<bool> {
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuResourceLimits {
    pub max_viewport_dimension: u32,
    pub max_draw_commands_per_frame: usize,
    pub max_vertices_per_frame: usize,
    pub max_indices_per_frame: usize,
}

impl Default for GpuResourceLimits {
    fn default() -> Self {
        Self {
            max_viewport_dimension: 4096,
            max_draw_commands_per_frame: 16_384,
            max_vertices_per_frame: 262_144,
            max_indices_per_frame: 786_432,
        }
    }
}

impl GpuResourceLimits {
    /// Returns a normalized copy where `max_viewport_dimension >= 1` so `clamp(1, max_viewport_dimension)`
    /// never panics even if a caller passes `0`.
    pub const fn normalized(self) -> Self {
        Self {
            max_viewport_dimension: if self.max_viewport_dimension == 0 {
                1
            } else {
                self.max_viewport_dimension
            },
            max_draw_commands_per_frame: self.max_draw_commands_per_frame,
            max_vertices_per_frame: self.max_vertices_per_frame,
            max_indices_per_frame: self.max_indices_per_frame,
        }
    }
}

/// Extensible event envelope so custom game-engine or 6DoF VR/AR controller events can
/// flow alongside standard desktop/web UI events without breaking changes (Section 3.7).
#[derive(Clone, Debug, PartialEq)]
pub enum ExtensibleEvent<CustomPayload = ()> {
    PointerDown { x: f32, y: f32 },
    PointerMove { x: f32, y: f32 },
    PointerUp { x: f32, y: f32 },
    KeyDown { key: String, shift: bool },
    TextInput(String),
    Custom(CustomPayload),
}

/// Box-relative resolved CSS `radial-gradient(...)` geometry and stop endpoints.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedRadialGradient {
    /// Horizontal center offset from the box's geometric center in logical px.
    pub center_dx: f32,
    /// Vertical center offset from the box's geometric center in logical px.
    pub center_dy: f32,
    /// Horizontal outer gradient semi-axis in logical px.
    pub radius_x: f32,
    /// Vertical outer gradient semi-axis in logical px.
    pub radius_y: f32,
    /// Inner stop RGBA color (`0%`).
    pub inner_color: Color,
    /// Outer stop RGBA color (`100%`).
    pub outer_color: Color,
    /// Normalized inner stop position (`0.0..=1.0`).
    pub inner_stop: f32,
    /// Normalized outer stop position (`0.0..=1.0`).
    pub outer_stop: f32,
    /// Full stop list when > 2 stops or repeating gradient is authored.
    pub extra_stops: krui_style::GradientStopsRef,
    /// `true` for `repeating-radial-gradient(...)`.
    pub repeating: bool,
}

/// Resolved vector `clip-path` geometry in world coordinates relative to box transform.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedClipPath {
    /// Fill rule (`NonZero` or `EvenOdd`).
    pub fill_rule: krui_style::ClipFillRule,
    /// Closed/subpath segments in logical layout space prior to `transform`.
    pub segments: std::sync::Arc<[PathSegment]>,
    /// Cumulative ancestor + node `Affine2` transform matrix.
    pub transform: Affine2,
}

/// Box-relative resolved CSS `conic-gradient(...)` geometry and stop ramp.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedConicGradient {
    /// Horizontal center offset from box center in logical px.
    pub center_dx: f32,
    /// Vertical center offset from box center in logical px.
    pub center_dy: f32,
    /// Starting angle in degrees clockwise from 12 o'clock.
    pub from_angle_deg: f32,
    /// Ordered gradient stop list.
    pub stops: krui_style::GradientStopsRef,
    /// `true` for `repeating-conic-gradient(...)`.
    pub repeating: bool,
}

mod primitives;
pub use self::primitives::{
    validate_external_file_path, ActiveBackendKind, DrawPrimitive, FrameDamageOutput,
    FrameRenderStats, PaintScene, RenderBackendPreference, SceneBuildPerfStats,
    SceneBuildPhaseTimings, ScrollShiftHint,
};
