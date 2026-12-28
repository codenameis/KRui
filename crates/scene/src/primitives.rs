//! Backend-neutral draw primitives, resolved paint shapes, scene container, and damage metadata.

use crate::glyphs::{DeferredGlyphSource, PositionedGlyph};
use krui_style::{Affine2, Color, LayoutRect};
use krui_ui_types::{CanvasCommand, ImageSource, PathSegment};
use std::sync::Arc;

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
    pub segments: Arc<[PathSegment]>,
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
#[derive(Clone, Debug)]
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
    /// Positioned text glyph run with an optional run-scoped deferred bitmap resolver.
    TextGlyphs {
        origin_x: f32,
        origin_y: f32,
        clip: Option<LayoutRect>,
        clip_radius: f32,
        clip_radii: [f32; 4],
        transform: Affine2,
        opacity: f32,
        color: Color,
        glyphs: Arc<[PositionedGlyph]>,
        glyph_source: Option<Arc<dyn DeferredGlyphSource>>,
    },
    /// 2D vector command batch (`<canvas>`, `<svg>`, vector controls).
    CanvasBatch {
        viewport: LayoutRect,
        clip: Option<LayoutRect>,
        clip_radius: f32,
        clip_radii: [f32; 4],
        transform: Affine2,
        opacity: f32,
        commands: Arc<[CanvasCommand]>,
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

impl PartialEq for DrawPrimitive {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::StyledBox { .. }, Self::StyledBox { .. }) => styled_box_eq(self, other),
            // [Domain Why]: Compare glyph_source by presence only so distinct ViewTrees with
            // identical positioned runs compare equal without forcing eager rasterization.
            (
                Self::TextGlyphs {
                    origin_x: ox1,
                    origin_y: oy1,
                    clip: c1,
                    clip_radius: cr1,
                    clip_radii: crs1,
                    transform: t1,
                    opacity: o1,
                    color: col1,
                    glyphs: g1,
                    glyph_source: gs1,
                },
                Self::TextGlyphs {
                    origin_x: ox2,
                    origin_y: oy2,
                    clip: c2,
                    clip_radius: cr2,
                    clip_radii: crs2,
                    transform: t2,
                    opacity: o2,
                    color: col2,
                    glyphs: g2,
                    glyph_source: gs2,
                },
            ) => {
                (ox1, oy1, c1, cr1, crs1, t1, o1, col1, g1)
                    == (ox2, oy2, c2, cr2, crs2, t2, o2, col2, g2)
                    && gs1.is_some() == gs2.is_some()
            }
            (
                Self::CanvasBatch {
                    viewport: v1,
                    clip: c1,
                    clip_radius: cr1,
                    clip_radii: crs1,
                    transform: t1,
                    opacity: o1,
                    commands: cmd1,
                },
                Self::CanvasBatch {
                    viewport: v2,
                    clip: c2,
                    clip_radius: cr2,
                    clip_radii: crs2,
                    transform: t2,
                    opacity: o2,
                    commands: cmd2,
                },
            ) => (v1, c1, cr1, crs1, t1, o1, cmd1) == (v2, c2, cr2, crs2, t2, o2, cmd2),
            (
                Self::Image {
                    rect: r1,
                    uv_rect: u1,
                    clip: c1,
                    clip_radius: cr1,
                    clip_radii: crs1,
                    transform: t1,
                    opacity: o1,
                    border_radius: br1,
                    source: s1,
                },
                Self::Image {
                    rect: r2,
                    uv_rect: u2,
                    clip: c2,
                    clip_radius: cr2,
                    clip_radii: crs2,
                    transform: t2,
                    opacity: o2,
                    border_radius: br2,
                    source: s2,
                },
            ) => {
                (r1, u1, c1, cr1, crs1, t1, o1, br1, s1) == (r2, u2, c2, cr2, crs2, t2, o2, br2, s2)
            }
            (
                Self::PushLayer {
                    bounds: b1,
                    clip: c1,
                    clip_radius: cr1,
                    clip_radii: crs1,
                    local_clip: lc1,
                    clip_path: cp1,
                    perspective: p1,
                    opacity: o1,
                    filter: f1,
                },
                Self::PushLayer {
                    bounds: b2,
                    clip: c2,
                    clip_radius: cr2,
                    clip_radii: crs2,
                    local_clip: lc2,
                    clip_path: cp2,
                    perspective: p2,
                    opacity: o2,
                    filter: f2,
                },
            ) => {
                (b1, c1, cr1, crs1, lc1, cp1, p1, o1, f1)
                    == (b2, c2, cr2, crs2, lc2, cp2, p2, o2, f2)
            }
            (Self::PopLayer, Self::PopLayer) => true,
            _ => false,
        }
    }
}

fn styled_box_eq(lhs: &DrawPrimitive, rhs: &DrawPrimitive) -> bool {
    let (
        DrawPrimitive::StyledBox {
            rect: r1,
            clip: c1,
            clip_radius: cr1,
            clip_radii: crs1,
            transform: t1,
            opacity: o1,
            background_color: bg1,
            background_gradient: bgg1,
            radial_gradient: rg1,
            conic_gradient: cg1,
            border_color: bc1,
            border_width: bw1,
            border_radius: br1,
            corner_radii: crd1,
            box_shadow: bs1,
            backdrop_blur_px: bb1,
        },
        DrawPrimitive::StyledBox {
            rect: r2,
            clip: c2,
            clip_radius: cr2,
            clip_radii: crs2,
            transform: t2,
            opacity: o2,
            background_color: bg2,
            background_gradient: bgg2,
            radial_gradient: rg2,
            conic_gradient: cg2,
            border_color: bc2,
            border_width: bw2,
            border_radius: br2,
            corner_radii: crd2,
            box_shadow: bs2,
            backdrop_blur_px: bb2,
        },
    ) = (lhs, rhs)
    else {
        return false;
    };
    (r1, c1, cr1, crs1, t1, o1, bg1, bgg1) == (r2, c2, cr2, crs2, t2, o2, bg2, bgg2)
        && (rg1, cg1, bc1, bw1, br1, crd1, bs1, bb1) == (rg2, cg2, bc2, bw2, br2, crd2, bs2, bb2)
}

impl DrawPrimitive {
    /// Returns the ancestor clip rectangle in logical window coordinates, if any.
    #[must_use]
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
    #[must_use]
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

impl RenderBackendPreference {
    /// Parses a `KRUI_BACKEND` token without touching process environment variables.
    #[must_use]
    pub fn parse_env_token(raw: &str) -> Option<Self> {
        const TOKENS: &[(&str, RenderBackendPreference)] = &[
            ("", RenderBackendPreference::Auto),
            ("auto", RenderBackendPreference::Auto),
            ("performance", RenderBackendPreference::Auto),
            ("perf", RenderBackendPreference::Auto),
            ("gpu", RenderBackendPreference::Auto),
            ("wgpu", RenderBackendPreference::Auto),
            ("hybrid", RenderBackendPreference::Hybrid),
            ("balanced", RenderBackendPreference::Hybrid),
            ("cpu", RenderBackendPreference::ForceTinySkia),
            ("power-save", RenderBackendPreference::ForceTinySkia),
            ("powersave", RenderBackendPreference::ForceTinySkia),
            ("eco", RenderBackendPreference::ForceTinySkia),
            ("skia", RenderBackendPreference::ForceTinySkia),
            ("tinyskia", RenderBackendPreference::ForceTinySkia),
            ("lite", RenderBackendPreference::ForceTinySkia),
            ("softbuffer", RenderBackendPreference::ForceTinySkia),
        ];
        let trimmed = raw.trim();
        TOKENS
            .iter()
            .find(|(tok, _)| trimmed.eq_ignore_ascii_case(tok))
            .map(|(_, mode)| *mode)
    }
}

/// Graphics adapter power tier injected from host entrypoints (replaces `KRUI_GPU_PREFERENCE` reads).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GpuPowerPreference {
    /// Prefer discrete / high-performance adapters.
    #[default]
    HighPerformance,
    /// Prefer integrated / low-power adapters.
    LowPower,
    /// Defer adapter power selection to the graphics driver (`wgpu::PowerPreference::None`).
    None,
}

impl GpuPowerPreference {
    /// Parses a `KRUI_GPU_PREFERENCE` token without touching process environment variables.
    #[must_use]
    pub fn parse_env_token(raw: &str) -> Option<Self> {
        const TOKENS: &[(&str, GpuPowerPreference)] = &[
            ("high", GpuPowerPreference::HighPerformance),
            ("high-performance", GpuPowerPreference::HighPerformance),
            ("discrete", GpuPowerPreference::HighPerformance),
            ("low", GpuPowerPreference::LowPower),
            ("low-power", GpuPowerPreference::LowPower),
            ("integrated", GpuPowerPreference::LowPower),
        ];
        let trimmed = raw.trim();
        TOKENS
            .iter()
            .find(|(tok, _)| trimmed.eq_ignore_ascii_case(tok))
            .map(|(_, pref)| *pref)
    }
}

/// Explicit graphics API override injected from host entrypoints (replaces `KRUI_WGPU_BACKEND` reads).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GpuApiBackend {
    /// Probe enabled OS-ordered single backends automatically.
    #[default]
    Auto,
    Vulkan,
    Dx12,
    Metal,
    Gl,
    BrowserWebGpu,
}

impl GpuApiBackend {
    /// Parses a `KRUI_WGPU_BACKEND` token without touching process environment variables.
    #[must_use]
    pub fn parse_env_token(raw: &str) -> Option<Self> {
        const TOKENS: &[(&str, GpuApiBackend)] = &[
            ("vulkan", GpuApiBackend::Vulkan),
            ("vk", GpuApiBackend::Vulkan),
            ("dx12", GpuApiBackend::Dx12),
            ("metal", GpuApiBackend::Metal),
            ("mtl", GpuApiBackend::Metal),
            ("gl", GpuApiBackend::Gl),
            ("opengl", GpuApiBackend::Gl),
            ("gles", GpuApiBackend::Gl),
            ("webgpu", GpuApiBackend::BrowserWebGpu),
            ("browser", GpuApiBackend::BrowserWebGpu),
        ];
        let trimmed = raw.trim();
        TOKENS
            .iter()
            .find(|(tok, _)| trimmed.eq_ignore_ascii_case(tok))
            .map(|(_, backend)| *backend)
    }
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
/// `ViewTree::build_paint_scene_with_damage_into`.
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

/// Aggregated Stylo, shaping, culling, retained-cache, and fast-patch counters from `ViewTree`.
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
