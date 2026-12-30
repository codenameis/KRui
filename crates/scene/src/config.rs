//! Renderer backend configuration, telemetry, scroll-shift hints, and damage output descriptors.

use krui_ui_types::DamageRect;

/// Telemetry returned after rendering a frame (used for CI frame-budget regression gating).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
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
    pub clip_rect_px: DamageRect,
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
    pub rects: Vec<DamageRect>,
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
