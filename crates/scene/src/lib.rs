//! # `krui-scene`
//!
//! Backend- and text-shaper-neutral display list (`PaintScene`, `DrawPrimitive`), resource budget
//! descriptors, run-scoped deferred glyph resolution, and ping-pong scene pooling.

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

mod glyphs;
mod primitives;
mod snapshot;

pub use glyphs::{DecodedGlyphBitmap, DeferredGlyphSource, InlineGlyphSource, PositionedGlyph};
pub use krui_ui_types::{
    BatchMarker, BatchRect, BatchSegment, CanvasCommand, CanvasContext2D, CanvasDraw,
    CanvasFillRule, CanvasGradient, CanvasGradientStop, CanvasLineCap, CanvasLineJoin,
    CanvasMarkerShape, CanvasRedrawMode, CanvasStrokePaint, CanvasTextAlign, PathSegment, Size,
};
pub use primitives::{
    ActiveBackendKind, DrawPrimitive, FrameDamageOutput, FrameRenderStats, GpuApiBackend,
    GpuPowerPreference, PaintScene, RenderBackendPreference, ResolvedClipPath,
    ResolvedConicGradient, ResolvedRadialGradient, SceneBuildPerfStats, SceneBuildPhaseTimings,
    ScrollShiftHint,
};
pub use snapshot::{DynamicSlotBuffer, DynamicSlotOverride, PaintScenePool};

/// Pure renderer runtime configuration injected by entrypoints (zero `std::env` reads in `krui-renderer`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RendererRuntimeConfig {
    pub backend_preference: RenderBackendPreference,
    pub power_preference: GpuPowerPreference,
    pub api_backend: GpuApiBackend,
    pub memory_budget: MemoryBudgetProfile,
    pub verify_damage_parity: bool,
}

/// Host memory tier used to size GPU atlases, caches, and runtime LRU bounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MemoryBudgetProfile {
    /// Selects low-memory limits on ARM Linux or explicit host overrides; desktop otherwise.
    #[default]
    Auto,
    /// Lean unified desktop limits (4 mask layers, 2 color layers, 32 MB image cache).
    Desktop,
    /// Reduced limits tailored for Raspberry Pi / constrained UMA hardware.
    LowMemory,
    /// Ultra-lean LVGL-class profile (512x512 mask atlas, direct swapchain present, tight caches).
    LvglClass,
}

impl MemoryBudgetProfile {
    /// Parses a `KRUI_LOW_MEMORY` boolean flag token without touching process environment variables.
    #[must_use]
    pub fn parse_low_memory_flag(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if ["1", "true", "yes", "on"]
            .iter()
            .any(|tok| trimmed.eq_ignore_ascii_case(tok))
        {
            Some(Self::LowMemory)
        } else if ["0", "false", "no", "off"]
            .iter()
            .any(|tok| trimmed.eq_ignore_ascii_case(tok))
        {
            Some(Self::Desktop)
        } else {
            None
        }
    }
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
    /// Resolves this profile into concrete atlas, cache, and LRU bounds without inspecting env vars.
    #[must_use]
    pub const fn resolve(self) -> ResolvedMemoryBudget {
        self.resolve_with_override(None)
    }

    /// Resolves this profile with an optional host-supplied low-memory override.
    #[must_use]
    pub const fn resolve_with_override(
        self,
        low_memory_override: Option<bool>,
    ) -> ResolvedMemoryBudget {
        match self {
            Self::Desktop => ResolvedMemoryBudget::DESKTOP,
            Self::LowMemory => ResolvedMemoryBudget::LOW_MEMORY,
            Self::LvglClass => ResolvedMemoryBudget::LVGL_CLASS,
            Self::Auto => {
                let use_low = match low_memory_override {
                    Some(v) => v,
                    None => is_constrained_host(),
                };
                if use_low {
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

/// Hard per-frame resource caps preventing driver hangs or OOM on pathological content.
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
    #[must_use]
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
/// flow alongside standard desktop/web UI events without breaking changes.
#[derive(Clone, Debug, PartialEq)]
pub enum ExtensibleEvent<CustomPayload = ()> {
    PointerDown { x: f32, y: f32 },
    PointerMove { x: f32, y: f32 },
    PointerUp { x: f32, y: f32 },
    KeyDown { key: String, shift: bool },
    TextInput(String),
    Custom(CustomPayload),
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_style::{Affine2, Color};
    use std::sync::Arc;

    fn sample_glyph(key: u64, x: f32) -> PositionedGlyph {
        PositionedGlyph {
            x,
            y: 0.0,
            width: 4,
            height: 6,
            cache_key: key,
            is_notdef: false,
            is_color: false,
            span_index: 0,
            char_start: 0,
            char_end: 1,
            glyph_color: None,
        }
    }

    #[test]
    fn inline_glyph_source_resolves_indexed_and_fallback_keys() {
        let b1 = DecodedGlyphBitmap {
            alpha_mask: Arc::from([10_u8, 20]),
            color_rgba: None,
            is_color: false,
        };
        let b2 = DecodedGlyphBitmap {
            alpha_mask: Arc::from([30_u8, 40]),
            color_rgba: None,
            is_color: false,
        };
        let src = InlineGlyphSource::from_entries([(101, b1.clone()), (202, b2.clone())]);
        assert_eq!(src.resolve_glyph(0, 101), Some(b1));
        assert_eq!(src.resolve_glyph(99, 202), Some(b2));
        assert!(src.resolve_glyph(0, 999).is_none());
    }

    #[test]
    fn text_glyphs_eq_compares_presence_not_source_pointer() {
        let g = sample_glyph(77, 1.5);
        let copy_g = g;
        assert_eq!(g, copy_g);

        let bmp = DecodedGlyphBitmap {
            alpha_mask: Arc::from([255_u8]),
            color_rgba: None,
            is_color: false,
        };
        let mk = |with_src: bool| DrawPrimitive::TextGlyphs {
            origin_x: 1.0,
            origin_y: 2.0,
            clip: None,
            clip_radius: 0.0,
            clip_radii: [0.0; 4],
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            color: Color::WHITE,
            glyphs: Arc::from([g]),
            glyph_source: with_src
                .then(|| Arc::new(InlineGlyphSource::single(77, bmp.clone())) as Arc<_>),
        };
        let with_src_a = mk(true);
        let with_src_b = mk(true);
        if let (
            DrawPrimitive::TextGlyphs {
                glyph_source: Some(src_a),
                ..
            },
            DrawPrimitive::TextGlyphs {
                glyph_source: Some(src_b),
                ..
            },
        ) = (&with_src_a, &with_src_b)
        {
            assert_ne!(
                Arc::as_ptr(src_a).cast::<()>(),
                Arc::as_ptr(src_b).cast::<()>()
            );
        } else {
            panic!("expected TextGlyphs with distinct glyph_source Arcs");
        }
        assert_eq!(with_src_a, with_src_b);
        assert_ne!(with_src_a, mk(false));
    }

    #[test]
    fn renderer_runtime_config_parsers_handle_tokens_case_and_invalid_values() {
        assert_eq!(
            RenderBackendPreference::parse_env_token("  GPU "),
            Some(RenderBackendPreference::Auto)
        );
        for tok in ["", "auto", "performance", "perf", "gpu", "wgpu"] {
            assert_eq!(
                RenderBackendPreference::parse_env_token(tok),
                Some(RenderBackendPreference::Auto),
                "token `{tok}`"
            );
        }
        for tok in ["hybrid", "balanced"] {
            assert_eq!(
                RenderBackendPreference::parse_env_token(tok),
                Some(RenderBackendPreference::Hybrid),
                "token `{tok}`"
            );
        }
        for tok in [
            "cpu",
            "power-save",
            "powersave",
            "eco",
            "skia",
            "tinyskia",
            "lite",
            "softbuffer",
        ] {
            assert_eq!(
                RenderBackendPreference::parse_env_token(tok),
                Some(RenderBackendPreference::ForceTinySkia),
                "token `{tok}`"
            );
        }
        assert_eq!(RenderBackendPreference::parse_env_token("unknown"), None);

        assert_eq!(
            GpuPowerPreference::parse_env_token("HIGH"),
            Some(GpuPowerPreference::HighPerformance)
        );
        assert_eq!(
            GpuPowerPreference::parse_env_token("integrated"),
            Some(GpuPowerPreference::LowPower)
        );
        assert_eq!(GpuPowerPreference::parse_env_token("mid"), None);

        assert_eq!(
            GpuApiBackend::parse_env_token("VK"),
            Some(GpuApiBackend::Vulkan)
        );
        assert_eq!(
            GpuApiBackend::parse_env_token("dx12"),
            Some(GpuApiBackend::Dx12)
        );
        assert_eq!(
            GpuApiBackend::parse_env_token("browser"),
            Some(GpuApiBackend::BrowserWebGpu)
        );
        assert_eq!(GpuApiBackend::parse_env_token("d3d9"), None);

        assert_eq!(
            MemoryBudgetProfile::parse_low_memory_flag(" true "),
            Some(MemoryBudgetProfile::LowMemory)
        );
        assert_eq!(
            MemoryBudgetProfile::parse_low_memory_flag("0"),
            Some(MemoryBudgetProfile::Desktop)
        );
        assert_eq!(MemoryBudgetProfile::parse_low_memory_flag("maybe"), None);
    }
}
