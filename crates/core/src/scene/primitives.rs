//! Draw primitives, scene container, backend policies, damage metadata, and path checks.

use super::{CanvasCommand, ResolvedClipPath, ResolvedConicGradient, ResolvedRadialGradient};
use crate::media::ImageSource;
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color};
use krui_text::RasterizedGlyph;
use std::path::{Path, PathBuf};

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

    /// Returns the opacity multiplier associated with this draw item (`1.0` for `PopLayer`).
    #[must_use]
    pub const fn opacity(&self) -> f32 {
        match self {
            DrawPrimitive::StyledBox { opacity, .. }
            | DrawPrimitive::TextGlyphs { opacity, .. }
            | DrawPrimitive::CanvasBatch { opacity, .. }
            | DrawPrimitive::Image { opacity, .. }
            | DrawPrimitive::PushLayer { opacity, .. } => *opacity,
            DrawPrimitive::PopLayer => 1.0,
        }
    }

    /// Returns `true` when this primitive starts, ends, or forces an offscreen compositing layer.
    #[must_use]
    pub fn is_layer_boundary(&self) -> bool {
        match self {
            DrawPrimitive::PushLayer { .. } | DrawPrimitive::PopLayer => true,
            DrawPrimitive::StyledBox {
                backdrop_blur_px, ..
            } => *backdrop_blur_px > 0.0,
            DrawPrimitive::TextGlyphs { .. }
            | DrawPrimitive::CanvasBatch { .. }
            | DrawPrimitive::Image { .. } => false,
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
