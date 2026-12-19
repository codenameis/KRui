//! Platform-agnostic scene primitives, 2D canvas drawing commands, and security path validation.

pub use crate::canvas_2d::{
    BatchMarker, BatchRect, BatchSegment, CanvasCommand, CanvasContext2D, CanvasDraw,
    CanvasFillRule, CanvasGradient, CanvasGradientStop, CanvasLineCap, CanvasLineJoin,
    CanvasMarkerShape, CanvasRedrawMode, CanvasStrokePaint, CanvasTextAlign, PathSegment, Size,
};
use crate::media::ImageSource;
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color};
use krui_text::RasterizedGlyph;
use std::path::{Path, PathBuf};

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
}

/// Concrete resource limits resolved from a [`MemoryBudgetProfile`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedMemoryBudget {
    pub is_low_memory: bool,
    pub max_mask_atlas_layers: u32,
    pub max_color_atlas_layers: u32,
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
        max_image_cache_bytes: 16 * 1024 * 1024,
        text_glyph_cache_capacity: 768,
        max_cached_text_layouts: 512,
        max_lowering_cache_entries: 256,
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

/// A draw item in a frame's `PaintScene`, combining layout bounds with compositor-only
/// `Affine2` transform matrix, `opacity`, and optional ancestor clip rectangle (`overflow: hidden/scroll`).
#[derive(Clone, Debug, PartialEq)]
pub enum DrawPrimitive {
    /// Styled box (`<div>`, `<button>`, input frame, shadow, blur, gradient).
    StyledBox {
        rect: LayoutRect,
        clip: Option<LayoutRect>,
        clip_radius: f32,
        clip_radii: [f32; 4],
        transform: Affine2,
        opacity: f32,
        background_color: Color,
        background_gradient: Option<krui_style::LinearGradient>,
        radial_gradient: Option<ResolvedRadialGradient>,
        conic_gradient: Option<ResolvedConicGradient>,
        border_color: Color,
        border_width: f32,
        border_radius: f32,
        corner_radii: [f32; 4],
        box_shadow: Option<krui_style::BoxShadow>,
        backdrop_blur_px: f32,
    },
    /// Rasterized text glyph run.
    TextGlyphs {
        origin_x: f32,
        origin_y: f32,
        clip: Option<LayoutRect>,
        clip_radius: f32,
        clip_radii: [f32; 4],
        transform: Affine2,
        opacity: f32,
        color: Color,
        glyphs: std::sync::Arc<[RasterizedGlyph]>,
    },
    /// 2D vector command batch (`<canvas>`, `<svg>`, vector controls).
    CanvasBatch {
        viewport: LayoutRect,
        clip: Option<LayoutRect>,
        clip_radius: f32,
        clip_radii: [f32; 4],
        transform: Affine2,
        opacity: f32,
        commands: std::sync::Arc<[CanvasCommand]>,
    },
    /// Raster `<img>` or host `ExternalTexture` draw item with `uv_rect` and `border_radius`.
    Image {
        rect: LayoutRect,
        uv_rect: [f32; 4],
        clip: Option<LayoutRect>,
        clip_radius: f32,
        clip_radii: [f32; 4],
        transform: Affine2,
        opacity: f32,
        border_radius: f32,
        source: ImageSource,
    },
    /// Begins an isolated group-opacity, CSS `filter`, or nested/rotated-clip compositing layer so
    /// parent fills and overlapping children composite cleanly without double-alpha bleed or clip loss.
    PushLayer {
        bounds: LayoutRect,
        clip: Option<LayoutRect>,
        clip_radius: f32,
        clip_radii: [f32; 4],
        local_clip: Option<(LayoutRect, [f32; 4], Affine2)>,
        clip_path: Option<ResolvedClipPath>,
        perspective: Option<(LayoutRect, krui_style::Mat4)>,
        opacity: f32,
        filter: krui_style::CssFilterEffect,
    },
    /// Ends the current isolated group-opacity compositing layer and composites it into its parent.
    PopLayer,
}

impl DrawPrimitive {
    /// Returns the ancestor clip rectangle in logical window coordinates, if any.
    pub fn clip_rect(&self) -> Option<LayoutRect> {
        match self {
            DrawPrimitive::StyledBox { clip, .. }
            | DrawPrimitive::TextGlyphs { clip, .. }
            | DrawPrimitive::CanvasBatch { clip, .. }
            | DrawPrimitive::Image { clip, .. }
            | DrawPrimitive::PushLayer { clip, .. } => *clip,
            DrawPrimitive::PopLayer => None,
        }
    }
}

/// Complete per-frame paint scene submitted to the active `RendererBackend`.
#[derive(Clone, Debug, PartialEq)]
pub struct PaintScene {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
    pub clear_color: Color,
    pub primitives: Vec<DrawPrimitive>,
}

impl PaintScene {
    /// Creates an empty `PaintScene` sized to `(width, height)` logical pixels.
    pub fn new(width: u32, height: u32, clear_color: Color) -> Self {
        Self {
            width,
            height,
            scale_factor: 1.0,
            clear_color,
            primitives: Vec::with_capacity(64),
        }
    }
}

/// Telemetry returned after rendering a frame (used for CI frame-budget regression gating).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct FrameRenderStats {
    pub backend_kind: ActiveBackendKind,
    pub draw_primitives_submitted: usize,
    pub draw_primitives_clamped: usize,
    pub vertices_generated: usize,
    pub indices_generated: usize,
}

/// Active rendering backend reported in [`FrameRenderStats`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ActiveBackendKind {
    #[default]
    Wgpu,
    TinySkiaCpuFallback,
}

/// Startup backend selection policy (Section 3.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RenderBackendPreference {
    /// Probe `wgpu` hardware/adapter first; fall back automatically to `tiny-skia` if unavailable.
    #[default]
    Auto,
    /// Start on CPU (`tiny-skia`) and escalate lazily to `wgpu` on heavy frames or GPU-only effects.
    Hybrid,
    /// Explicitly require `wgpu`.
    ForceWgpu,
    /// Explicitly force the low-power `tiny-skia` CPU rasterizer (for testing and weak embedded targets).
    ForceTinySkia,
    /// Explicitly request the CPU fallback rasterizer (`TinySkiaRenderer` + `softbuffer` desktop blitting).
    CpuFallback,
}

/// Validates and canonicalizes an external file path (from drag-and-drop or clipboard paste)
/// before any filesystem access is permitted (Section 6).
pub fn validate_external_file_path(untrusted_path: &Path) -> Result<PathBuf, String> {
    let path_str = untrusted_path
        .to_str()
        .ok_or_else(|| "Rejected non-UTF8 external path".to_string())?;
    if path_str.contains('\0') {
        return Err("Rejected external path containing NUL byte".to_string());
    }
    std::fs::canonicalize(untrusted_path)
        .map_err(|e| format!("Failed to canonicalize external path `{path_str}`: {e}"))
}

/// Safe rectangular region shift hint emitted on clean single-axis integer scroll frames so
/// GPU backends can copy prior frame pixels via `ShiftScratch` and only redraw the exposed strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollShiftHint {
    /// Physical-pixel scissor/clip bounds of the scrolled region.
    pub clip_rect_px: krui_style::DamageRect,
    /// Horizontal pixel shift applied to prior pixels (`-delta_scroll_x`).
    pub dx_px: i32,
    /// Vertical pixel shift applied to prior pixels (`-delta_scroll_y`).
    pub dy_px: i32,
}

/// Incremental damage metadata returned alongside relayout status from
/// [`crate::ViewTree::build_paint_scene_with_damage_into`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrameDamageOutput {
    /// Physical-pixel rectangles needing repaint (union with any prior primitive bounds).
    pub rects: Vec<krui_style::DamageRect>,
    /// Optional safe GPU scroll-blit hint for pure scroll frames.
    pub scroll_shift: Option<ScrollShiftHint>,
    /// `true` when the entire framebuffer must be cleared and redrawn (e.g. first frame or resize).
    pub full_repaint: bool,
}

impl FrameDamageOutput {
    /// Returns fraction `[0.0, 1.0]` of the physical `(phys_w, phys_h)` viewport covered by damage.
    #[must_use]
    pub fn damage_area_ratio(&self, phys_w: u32, phys_h: u32) -> f32 {
        if self.full_repaint {
            return 1.0;
        }
        let total = (phys_w.max(1) as f64) * (phys_h.max(1) as f64);
        let mut area = 0.0_f64;
        for r in &self.rects {
            let x0 = r.x.min(phys_w);
            let y0 = r.y.min(phys_h);
            let x1 = r.x.saturating_add(r.width).min(phys_w);
            let y1 = r.y.saturating_add(r.height).min(phys_h);
            area += (x1.saturating_sub(x0) as f64) * (y1.saturating_sub(y0) as f64);
        }
        (area / total).clamp(0.0, 1.0) as f32
    }
}

/// Aggregated Stylo, shaping, culling, retained-cache, and fast-patch counters from [`crate::ViewTree`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SceneBuildPerfStats {
    pub restyle_passes: u64,
    pub text_shape_calls: u64,
    pub restyle_skipped_by_filter: u64,
    pub lowering_cache_hits: u64,
    pub cached_subtree_replays: u64,
    pub slot_fast_patches: u64,
    pub culled_subtrees: u64,
}

/// Microsecond phase breakdown of the latest scene-build & resize/restyle cycle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SceneBuildPhaseTimings {
    pub restyle_us: u64,
    pub layout_us: u64,
    pub world_rect_us: u64,
    pub paint_us: u64,
}
