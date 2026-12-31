//! CPU fallback desktop window presenter backed by `softbuffer` and `TinySkiaRenderer`.

use krui_renderer::AdaptiveRenderer;
#[cfg(feature = "gpu")]
use krui_renderer::WindowSurfacePresenter;
#[cfg(feature = "cpu-fallback")]
use krui_renderer::{RendererBackend, TinySkiaRenderer};
#[cfg(feature = "gpu")]
use krui_scene::ActiveBackendKind;
#[cfg(feature = "cpu-fallback")]
use krui_scene::{FrameRenderStats, PaintScene};
use krui_scene::{GpuResourceLimits, ScrollShiftHint};
use krui_ui_types::DamageRect;
#[cfg(feature = "cpu-fallback")]
use std::num::NonZeroU32;
use std::sync::Arc;
use winit::window::Window;

/// Converts premultiplied RGBA8 pixels (`[r, g, b, a]` bytes from `TinySkiaRenderer`) into
/// `softbuffer`'s `0x00RRGGBB` `u32` surface format, vectorizing 4-pixel opaque batches.
#[cfg(feature = "cpu-fallback")]
pub fn pack_premultiplied_rgba_to_softbuffer_u32(rgba: &[u8], dst: &mut [u32]) {
    let px_count = dst.len().min(rgba.len() / 4);
    let rgba = &rgba[..px_count * 4];
    let dst = &mut dst[..px_count];
    let (src_chunks, src_rem) = rgba.as_chunks::<16>();
    let (dst_chunks, dst_rem) = dst.as_chunks_mut::<4>();
    for (src, out) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        if (src[3] & src[7] & src[11] & src[15]) == 255 {
            out[0] = ((src[0] as u32) << 16) | ((src[1] as u32) << 8) | (src[2] as u32);
            out[1] = ((src[4] as u32) << 16) | ((src[5] as u32) << 8) | (src[6] as u32);
            out[2] = ((src[8] as u32) << 16) | ((src[9] as u32) << 8) | (src[10] as u32);
            out[3] = ((src[12] as u32) << 16) | ((src[13] as u32) << 8) | (src[14] as u32);
        } else {
            out[0] = rgba_bytes_to_u32(src[0], src[1], src[2], src[3]);
            out[1] = rgba_bytes_to_u32(src[4], src[5], src[6], src[7]);
            out[2] = rgba_bytes_to_u32(src[8], src[9], src[10], src[11]);
            out[3] = rgba_bytes_to_u32(src[12], src[13], src[14], src[15]);
        }
    }
    for (&[r, g, b, a], out_px) in src_rem.as_chunks::<4>().0.iter().zip(dst_rem.iter_mut()) {
        *out_px = rgba_bytes_to_u32(r, g, b, a);
    }
}

#[cfg(feature = "cpu-fallback")]
const fn build_unpremul_recip() -> [u32; 256] {
    let mut table = [0_u32; 256];
    let mut a = 1_usize;
    while a < 256 {
        table[a] = (255_u32 << 20).div_ceil(a as u32);
        a += 1;
    }
    table
}

#[cfg(feature = "cpu-fallback")]
const UNPREMUL_RECIP: [u32; 256] = build_unpremul_recip();

#[cfg(feature = "cpu-fallback")]
#[inline]
fn rgba_bytes_to_u32(r: u8, g: u8, b: u8, a: u8) -> u32 {
    match a {
        255 => ((r as u32) << 16) | ((g as u32) << 8) | (b as u32),
        0 => 0,
        alpha => {
            let recip = u64::from(UNPREMUL_RECIP[alpha as usize]);
            let ur = (((u64::from(r) * recip + (1 << 19)) >> 20) as u32).min(255);
            let ug = (((u64::from(g) * recip + (1 << 19)) >> 20) as u32).min(255);
            let ub = (((u64::from(b) * recip + (1 << 19)) >> 20) as u32).min(255);
            (ur << 16) | (ug << 8) | ub
        }
    }
}

#[cfg(feature = "cpu-fallback")]
const SOFTBUFFER_FULL_REDRAW_PCT: u64 = 65;

/// CPU window presenter blitting `TinySkiaRenderer` frames onto a desktop `winit::window::Window`
/// via `softbuffer`.
#[cfg(feature = "cpu-fallback")]
pub struct SoftbufferPresenter {
    _context: softbuffer::Context<Arc<Window>>,
    surface: softbuffer::Surface<Arc<Window>, Arc<Window>>,
    renderer: TinySkiaRenderer,
    width: u32,
    height: u32,
    max_viewport_dimension: u32,
    configured_size: (u32, u32),
    surface_valid: bool,
}

#[cfg(feature = "cpu-fallback")]
impl SoftbufferPresenter {
    /// Initializes a `softbuffer` CPU presenter for `window` at physical dimensions `(width, height)`.
    pub fn try_new(
        window: Arc<Window>,
        width: u32,
        height: u32,
        limits: GpuResourceLimits,
    ) -> Option<Self> {
        let context = softbuffer::Context::new(window.clone()).ok()?;
        let mut surface = softbuffer::Surface::new(&context, window).ok()?;
        let limits = limits.normalized();
        let w = width.clamp(1, limits.max_viewport_dimension);
        let h = height.clamp(1, limits.max_viewport_dimension);
        let (nz_w, nz_h) = (NonZeroU32::new(w)?, NonZeroU32::new(h)?);
        surface.resize(nz_w, nz_h).ok()?;
        let renderer = TinySkiaRenderer::new(w, h, limits);
        Some(Self {
            _context: context,
            surface,
            renderer,
            width: w,
            height: h,
            max_viewport_dimension: limits.max_viewport_dimension,
            configured_size: (w, h),
            surface_valid: false,
        })
    }

    /// Updates the target physical surface dimensions when the window resizes.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            let clamped_w = width.clamp(1, self.max_viewport_dimension);
            let clamped_h = height.clamp(1, self.max_viewport_dimension);
            if self.width != clamped_w || self.height != clamped_h {
                self.width = clamped_w;
                self.height = clamped_h;
                self.surface_valid = false;
            }
        }
    }

    /// Releases cached clip/shadow masks and excess layer buffers when idle.
    pub fn trim_idle_resources(&mut self) {
        self.renderer.trim_idle_resources();
    }

    /// Rasterizes `scene` on the CPU via `TinySkiaRenderer`, converts RGBA8 pixels into `0x00RRGGBB`,
    /// and presents the buffer to the native OS window.
    pub fn present_scene(&mut self, scene: &PaintScene) -> Option<FrameRenderStats> {
        let stats = self.renderer.render_scene(scene);
        self.surface_valid = false;
        self.upload_rendered_to_surface(scene, &[], &[])?;
        Some(stats)
    }

    /// Incrementally rasterizes `dirty` rectangles and `scroll_shifts` on CPU and presents.
    pub fn present_scene_damaged(
        &mut self,
        scene: &PaintScene,
        dirty: &[DamageRect],
        scroll_shifts: &[ScrollShiftHint],
    ) -> Option<FrameRenderStats> {
        let report =
            self.renderer
                .render_scene_damaged_with_shifts_report(scene, dirty, scroll_shifts);
        if !report.did_full_redraw
            && report.rendered_rects.is_empty()
            && scroll_shifts.is_empty()
            && self.surface_valid
        {
            return Some(report.stats);
        }
        if report.did_full_redraw {
            self.surface_valid = false;
        }
        if self
            .upload_rendered_to_surface(scene, &report.rendered_rects, scroll_shifts)
            .is_none()
        {
            self.surface_valid = false;
            return None;
        }
        Some(report.stats)
    }

    /// Evaluates closed-form compositor animations at `now` on CPU and presents without mutating `scene`.
    pub fn present_scene_with_anims(
        &mut self,
        scene: &PaintScene,
        layers: &krui_scene::LayerPropsTable,
        anims: &krui_scene::CompositorAnimBatch,
        now: krui_ui_types::Timestamp,
    ) -> krui_renderer::ComposeOutcome {
        let mut out = self
            .renderer
            .compose_scene_with_anims(scene, layers, anims, now);
        self.surface_valid = false;
        if self.upload_rendered_to_surface(scene, &[], &[]).is_none() {
            out.status = krui_renderer::PresentStatus::Deferred;
        }
        out
    }

    /// Evaluates compositor animations at `input.now`, blitting full viewport while active
    /// and incremental damaged rects once settled so settled layers never snap back.
    pub fn present_scene_with_anims_damaged(
        &mut self,
        input: krui_renderer::CompositorSceneInput<'_>,
        dirty: &[DamageRect],
        scroll_shifts: &[ScrollShiftHint],
    ) -> krui_renderer::ComposeOutcome {
        let (mut out, report) =
            self.renderer
                .render_composed_damaged_report(input, dirty, scroll_shifts);
        if !report.did_full_redraw
            && report.rendered_rects.is_empty()
            && scroll_shifts.is_empty()
            && self.surface_valid
        {
            return out;
        }
        if report.did_full_redraw {
            self.surface_valid = false;
        }
        if self
            .upload_rendered_to_surface(input.scene, &report.rendered_rects, scroll_shifts)
            .is_none()
        {
            self.surface_valid = false;
            out.status = krui_renderer::PresentStatus::Deferred;
        }
        out
    }

    fn upload_rendered_to_surface(
        &mut self,
        scene: &PaintScene,
        dirty: &[DamageRect],
        scroll_shifts: &[ScrollShiftHint],
    ) -> Option<()> {
        let src_w = self.renderer.physical_width().max(1);
        let src_h = self.renderer.physical_height().max(1);
        let dst_w = self.width.max(1);
        let dst_h = self.height.max(1);
        if self.configured_size != (dst_w, dst_h) {
            let (nz_w, nz_h) = (NonZeroU32::new(dst_w)?, NonZeroU32::new(dst_h)?);
            self.surface.resize(nz_w, nz_h).ok()?;
            self.configured_size = (dst_w, dst_h);
            self.surface_valid = false;
        }
        let rgba = self.renderer.framebuffer_rgba()?;
        let mut buffer = self.surface.buffer_mut().ok()?;
        let can_partial = self.surface_valid
            && buffer.age() == 1
            && src_w == dst_w
            && src_h == dst_h
            && (!dirty.is_empty() || !scroll_shifts.is_empty())
            && !damage_exceeds_partial_threshold(dst_w, dst_h, dirty);
        if can_partial
            && apply_scroll_shifts_u32(&mut buffer, dst_w, dst_h, scroll_shifts)
            && (dirty.is_empty()
                || blit_dirty_rects_into_surface_buffer(rgba, dst_w, dst_h, &mut buffer, dirty))
        {
            let rects = collect_softbuffer_damage_rects(dirty, scroll_shifts, dst_w, dst_h);
            if rects.is_empty() {
                buffer.present().ok()?;
            } else {
                buffer.present_with_damage(&rects).ok()?;
            }
            return Some(());
        }
        blit_rgba_into_surface_buffer(rgba, (src_w, src_h), &mut buffer, (dst_w, dst_h), scene);
        buffer.present().ok()?;
        self.surface_valid = true;
        Some(())
    }
}

#[cfg(feature = "cpu-fallback")]
fn damage_exceeds_partial_threshold(w: u32, h: u32, dirty: &[DamageRect]) -> bool {
    if w == 0 || h == 0 {
        return true;
    }
    if dirty.is_empty() {
        return false;
    }
    let fb_area = u64::from(w) * u64::from(h);
    let dmg_area: u64 = dirty.iter().map(|r| r.clamp_to(w, h).area()).sum();
    dmg_area.saturating_mul(100) >= fb_area.saturating_mul(SOFTBUFFER_FULL_REDRAW_PCT)
}

#[cfg(feature = "cpu-fallback")]
pub(crate) fn apply_scroll_shifts_u32(
    dst: &mut [u32],
    w: u32,
    h: u32,
    shifts: &[ScrollShiftHint],
) -> bool {
    if shifts.is_empty() {
        return true;
    }
    let stride = w as usize;
    if dst.len() < stride.saturating_mul(h as usize) {
        return false;
    }
    for &hint in shifts {
        if hint.dx_px != 0 && hint.dy_px != 0 {
            return false;
        }
        let clip = hint.clip_rect_px.clamp_to(w, h);
        if clip.is_empty() || (hint.dx_px == 0 && hint.dy_px == 0) {
            continue;
        }
        let abs_dx = hint.dx_px.unsigned_abs();
        let abs_dy = hint.dy_px.unsigned_abs();
        if abs_dx >= clip.width || abs_dy >= clip.height {
            return false;
        }
        let (src_x, dst_x) = if hint.dx_px < 0 {
            (clip.x + abs_dx, clip.x)
        } else {
            (clip.x, clip.x + abs_dx)
        };
        let (src_y, dst_y) = if hint.dy_px < 0 {
            (clip.y + abs_dy, clip.y)
        } else {
            (clip.y, clip.y + abs_dy)
        };
        let copy_w = (clip.width - abs_dx) as usize;
        let copy_h = clip.height - abs_dy;
        if dst_y <= src_y {
            for row in 0..copy_h {
                let s = (src_y + row) as usize * stride + src_x as usize;
                let d = (dst_y + row) as usize * stride + dst_x as usize;
                dst.copy_within(s..s + copy_w, d);
            }
        } else {
            for row in (0..copy_h).rev() {
                let s = (src_y + row) as usize * stride + src_x as usize;
                let d = (dst_y + row) as usize * stride + dst_x as usize;
                dst.copy_within(s..s + copy_w, d);
            }
        }
    }
    true
}

#[cfg(feature = "cpu-fallback")]
pub(crate) fn blit_dirty_rects_into_surface_buffer(
    rgba: &[u8],
    w: u32,
    h: u32,
    dst: &mut [u32],
    dirty: &[DamageRect],
) -> bool {
    if w == 0 || h == 0 || dirty.is_empty() {
        return false;
    }
    let total_px = (w as usize).saturating_mul(h as usize);
    if rgba.len() < total_px.saturating_mul(4) || dst.len() < total_px {
        return false;
    }
    let fb_area = (w as u64) * (h as u64);
    let dmg_area: u64 = dirty.iter().map(|r| r.clamp_to(w, h).area()).sum();
    if dmg_area == 0
        || dmg_area.saturating_mul(100) >= fb_area.saturating_mul(SOFTBUFFER_FULL_REDRAW_PCT)
    {
        return false;
    }
    for &raw in dirty {
        let r = raw.clamp_to(w, h);
        if r.is_empty() {
            continue;
        }
        for row in r.y..r.bottom() {
            let px0 = (row as usize) * (w as usize) + (r.x as usize);
            let px1 = px0 + (r.width as usize);
            pack_premultiplied_rgba_to_softbuffer_u32(&rgba[px0 * 4..px1 * 4], &mut dst[px0..px1]);
        }
    }
    true
}

#[cfg(feature = "cpu-fallback")]
fn collect_softbuffer_damage_rects(
    dirty: &[DamageRect],
    scroll_shifts: &[ScrollShiftHint],
    w: u32,
    h: u32,
) -> Vec<softbuffer::Rect> {
    dirty
        .iter()
        .copied()
        .chain(scroll_shifts.iter().map(|s| s.clip_rect_px))
        .filter_map(|raw| {
            let r = raw.clamp_to(w, h);
            let width = NonZeroU32::new(r.width)?;
            let height = NonZeroU32::new(r.height)?;
            Some(softbuffer::Rect {
                x: r.x,
                y: r.y,
                width,
                height,
            })
        })
        .collect()
}

#[cfg(feature = "cpu-fallback")]
fn blit_rgba_into_surface_buffer(
    rgba: &[u8],
    src_size: (u32, u32),
    dst: &mut [u32],
    dst_size: (u32, u32),
    scene: &PaintScene,
) {
    let (src_w, src_h) = src_size;
    let (dst_w, dst_h) = dst_size;
    if src_w == dst_w && src_h == dst_h {
        pack_premultiplied_rgba_to_softbuffer_u32(rgba, dst);
        return;
    }
    let fill = rgba_bytes_to_u32(
        scene.clear_color.r,
        scene.clear_color.g,
        scene.clear_color.b,
        255,
    );
    dst.fill(fill);
    let copy_w = src_w.min(dst_w) as usize;
    let copy_h = src_h.min(dst_h) as usize;
    for row in 0..copy_h {
        let src_start = (row * src_w as usize) * 4;
        let src_end = src_start + copy_w * 4;
        let dst_start = row * dst_w as usize;
        let dst_end = dst_start + copy_w;
        if src_end <= rgba.len() && dst_end <= dst.len() {
            pack_premultiplied_rgba_to_softbuffer_u32(
                &rgba[src_start..src_end],
                &mut dst[dst_start..dst_end],
            );
        }
    }
}

#[cfg(any(feature = "gpu", feature = "cpu-fallback"))]
pub(crate) enum DesktopWindowPresenter {
    #[cfg(feature = "gpu")]
    Wgpu(Box<WindowSurfacePresenter>),
    #[cfg(feature = "cpu-fallback")]
    Softbuffer(Box<SoftbufferPresenter>),
}

#[cfg(not(any(feature = "gpu", feature = "cpu-fallback")))]
pub(crate) enum DesktopWindowPresenter {}

impl DesktopWindowPresenter {
    pub(crate) fn try_create_with_pacing(
        window: Arc<Window>,
        renderer: &AdaptiveRenderer,
        width: u32,
        height: u32,
        limits: GpuResourceLimits,
        pacing: krui_ui_types::FramePacingMode,
    ) -> Option<Self> {
        #[cfg(feature = "gpu")]
        if renderer.backend_kind() == ActiveBackendKind::Wgpu
            && let Some(mut wgpu_presenter) = WindowSurfacePresenter::try_new_with_config(
                window.clone(),
                renderer.gpu_context(),
                krui_renderer::SurfacePresenterConfig {
                    width,
                    height,
                    limits,
                    pacing,
                    runtime_config: renderer.runtime_config(),
                },
            )
        {
            wgpu_presenter.prewarm();
            return Some(Self::Wgpu(Box::new(wgpu_presenter)));
        }
        #[cfg(not(feature = "gpu"))]
        let _ = (renderer, pacing);
        #[cfg(feature = "cpu-fallback")]
        {
            SoftbufferPresenter::try_new(window, width, height, limits)
                .map(|p| Self::Softbuffer(Box::new(p)))
        }
        #[cfg(not(feature = "cpu-fallback"))]
        {
            drop((window, width, height, limits));
            None
        }
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        #[cfg(not(any(feature = "gpu", feature = "cpu-fallback")))]
        {
            let _ = (width, height);
            match *self {}
        }
        #[cfg(any(feature = "gpu", feature = "cpu-fallback"))]
        match self {
            #[cfg(feature = "gpu")]
            Self::Wgpu(p) => p.resize(width, height),
            #[cfg(feature = "cpu-fallback")]
            Self::Softbuffer(p) => p.resize(width, height),
        }
    }

    pub(crate) fn present_scene_with_anims_damaged(
        &mut self,
        input: krui_renderer::CompositorSceneInput<'_>,
        dirty: &[DamageRect],
        scroll_shifts: &[ScrollShiftHint],
    ) -> krui_renderer::ComposeOutcome {
        #[cfg(not(any(feature = "gpu", feature = "cpu-fallback")))]
        {
            let _ = (input, dirty, scroll_shifts);
            match *self {}
        }
        #[cfg(any(feature = "gpu", feature = "cpu-fallback"))]
        match self {
            #[cfg(feature = "gpu")]
            Self::Wgpu(p) => p.present_scene_with_anims_damaged(input, dirty, scroll_shifts),
            #[cfg(feature = "cpu-fallback")]
            Self::Softbuffer(p) => p.present_scene_with_anims_damaged(input, dirty, scroll_shifts),
        }
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn is_softbuffer(&self) -> bool {
        #[cfg(feature = "cpu-fallback")]
        {
            matches!(self, Self::Softbuffer(_))
        }
        #[cfg(not(feature = "cpu-fallback"))]
        {
            false
        }
    }

    pub(crate) fn trim_idle_resources(&mut self) {
        #[cfg(not(any(feature = "gpu", feature = "cpu-fallback")))]
        match *self {}
        #[cfg(any(feature = "gpu", feature = "cpu-fallback"))]
        match self {
            #[cfg(feature = "gpu")]
            Self::Wgpu(p) => p.trim_idle_resources(),
            #[cfg(feature = "cpu-fallback")]
            Self::Softbuffer(p) => p.trim_idle_resources(),
        }
    }

    pub(crate) fn prune_dead_caches(&mut self) {
        #[cfg(not(any(feature = "gpu", feature = "cpu-fallback")))]
        match *self {}
        #[cfg(any(feature = "gpu", feature = "cpu-fallback"))]
        match self {
            #[cfg(feature = "gpu")]
            Self::Wgpu(p) => p.prune_dead_caches(),
            #[cfg(feature = "cpu-fallback")]
            Self::Softbuffer(p) => p.trim_idle_resources(),
        }
    }

    pub(crate) fn needs_prewarm(&self) -> bool {
        #[cfg(feature = "gpu")]
        {
            matches!(self, Self::Wgpu(p) if p.needs_prewarm())
        }
        #[cfg(not(feature = "gpu"))]
        {
            false
        }
    }

    pub(crate) fn prewarm(&mut self) {
        #[cfg(feature = "gpu")]
        match self {
            Self::Wgpu(p) => p.prewarm(),
            #[cfg(feature = "cpu-fallback")]
            Self::Softbuffer(_) => {}
        }
    }

    pub(crate) fn is_vsync_paced(&self) -> bool {
        #[cfg(feature = "gpu")]
        {
            matches!(self, Self::Wgpu(p) if p.is_vsync_paced())
        }
        #[cfg(not(feature = "gpu"))]
        {
            false
        }
    }
}

#[cfg(all(test, feature = "cpu-fallback"))]
mod tests {
    use super::*;

    #[test]
    fn partial_dirty_blit_matches_full_frame_blit_pixel_for_pixel() {
        let (w, h) = (32_u32, 24_u32);
        let px_count = (w * h) as usize;
        let mut prev_rgba = vec![0_u8; px_count * 4];
        for (idx, chunk) in prev_rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            chunk.copy_from_slice(&[(idx as u8), (idx.wrapping_mul(3)) as u8, 40, 255]);
        }
        let mut next_rgba = prev_rgba.clone();
        let dirty = [DamageRect::new(2, 3, 6, 4), DamageRect::new(18, 12, 5, 5)];
        for r in dirty {
            for y in r.y..r.bottom() {
                for x in r.x..r.right() {
                    let off = ((y * w + x) as usize) * 4;
                    next_rgba[off] = 240;
                    next_rgba[off + 1] = 80;
                    next_rgba[off + 2] = 160;
                    next_rgba[off + 3] = 255;
                }
            }
        }
        let mut partial_dst = vec![0_u32; px_count];
        pack_premultiplied_rgba_to_softbuffer_u32(&prev_rgba, &mut partial_dst);
        assert!(blit_dirty_rects_into_surface_buffer(
            &next_rgba,
            w,
            h,
            &mut partial_dst,
            &dirty
        ));

        let mut full_dst = vec![0_u32; px_count];
        pack_premultiplied_rgba_to_softbuffer_u32(&next_rgba, &mut full_dst);
        assert_eq!(partial_dst, full_dst);
    }

    #[test]
    fn unpremul_recip_is_bit_exact_and_scroll_shift_moves_pixels() {
        for a in 1_u32..=255 {
            let half = a / 2;
            for c in 0..=a {
                let exact = ((c * 255 + half) / a).min(255);
                let fast = (((u64::from(c) * u64::from(UNPREMUL_RECIP[a as usize]) + (1 << 19))
                    >> 20) as u32)
                    .min(255);
                assert_eq!(fast, exact, "a={a} c={c}");
            }
        }
        let (w, h) = (8_u32, 6_u32);
        let mut buf: Vec<u32> = (0..(w * h)).collect();
        let shift = ScrollShiftHint {
            clip_rect_px: DamageRect::new(1, 1, 6, 4),
            dx_px: 0,
            dy_px: -1,
        };
        assert!(apply_scroll_shifts_u32(&mut buf, w, h, &[shift]));
        assert_eq!(buf[(w + 2) as usize], 2 * w + 2);
        assert_eq!(buf[(3 * w + 2) as usize], 4 * w + 2);
        assert_eq!(buf[2], 2);
    }
}
