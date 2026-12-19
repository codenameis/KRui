//! Hardware-accelerated `wgpu::Surface` presenter sharing `Arc<GpuContext>`.

use crate::blur_pass::OffscreenLayerTarget;
use crate::gpu_context::{resolve_gpu_power_preference, GpuContext};
use crate::wgpu_compositor::WgpuFrameResources;
use crate::wgpu_compositor_exec::blit_aux_to_view;
use crate::wgpu_damage::{plan_damage_render, DamagePlan};
use crate::wgpu_damage_exec::{composite_scene_damaged, DamagedRenderTarget};
use crate::wgpu_pipeline::create_sampleable_target;
use krui_core::{
    ActiveBackendKind, ExternalTextureId, FrameRenderStats, GpuResourceLimits, PaintScene,
    ScrollShiftHint,
};
use krui_style::{Color, DamageRect, FramePacingMode};
use std::sync::Arc;

const DIRECT_PRESENT_FULL_REPAINT_THRESHOLD: u32 = 2;

/// Hardware-accelerated `wgpu::Surface` presenter for desktop windows (`winit::window::Window`).
pub struct WindowSurfacePresenter {
    surface: wgpu::Surface<'static>,
    context: Arc<GpuContext>,
    config: wgpu::SurfaceConfiguration,
    resources: WgpuFrameResources,
    composed_target: Option<OffscreenLayerTarget>,
    composed_valid: bool,
    pending_surface_reconfigure: bool,
    last_composed_clear: Option<Color>,
    consecutive_full_repaints: u32,
    limits: GpuResourceLimits,
    pacing_mode: FramePacingMode,
}

/// Selects the optimal `wgpu::PresentMode` from `available` for `pacing`.
pub fn select_present_mode(
    available: &[wgpu::PresentMode],
    pacing: FramePacingMode,
) -> wgpu::PresentMode {
    let pick = |preferred: &[wgpu::PresentMode]| -> Option<wgpu::PresentMode> {
        preferred
            .iter()
            .copied()
            .find(|mode| available.contains(mode))
    };
    match pacing {
        FramePacingMode::DisplayNative => {
            pick(&[wgpu::PresentMode::AutoVsync, wgpu::PresentMode::Fifo])
        }
        FramePacingMode::LowLatency => pick(&[
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::AutoVsync,
            wgpu::PresentMode::Fifo,
        ]),
        FramePacingMode::Uncapped => pick(&[
            wgpu::PresentMode::Immediate,
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::AutoNoVsync,
            wgpu::PresentMode::AutoVsync,
            wgpu::PresentMode::Fifo,
        ]),
    }
    .or_else(|| available.first().copied())
    .unwrap_or(wgpu::PresentMode::Fifo)
}

pub(crate) fn select_present_mode_for_backend(
    available: &[wgpu::PresentMode],
    pacing: FramePacingMode,
    backend: wgpu::Backend,
) -> wgpu::PresentMode {
    // [Perf Why]: On Windows, Vulkan FIFO triggers NVIDIA's DXGI interop layer,
    // loading D3D12+DComp DLLs alongside Vulkan (+50..84 MB WS). Mailbox keeps
    // native Vulkan WSI while winit WaitUntil(monitor_interval) paces DisplayNative.
    #[cfg(target_os = "windows")]
    if backend == wgpu::Backend::Vulkan && pacing == FramePacingMode::DisplayNative {
        let pick = [
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::AutoVsync,
            wgpu::PresentMode::Fifo,
        ]
        .into_iter()
        .find(|mode| available.contains(mode));
        if let Some(mode) = pick {
            return mode;
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = backend;
    select_present_mode(available, pacing)
}

impl WindowSurfacePresenter {
    /// Creates a new `WindowSurfacePresenter` (default `PowerPreference::HighPerformance`, overridable via `KRUI_GPU_PREFERENCE`).
    pub fn try_new(
        window_target: impl Into<wgpu::SurfaceTarget<'static>>,
        width: u32,
        height: u32,
        limits: GpuResourceLimits,
    ) -> Option<Self> {
        Self::try_new_with_power_preference(
            window_target,
            width,
            height,
            limits,
            resolve_gpu_power_preference(wgpu::PowerPreference::HighPerformance),
        )
    }

    /// Creates a `WindowSurfacePresenter` reusing an existing `Arc<GpuContext>` when surface-compatible
    /// (avoiding duplicate `wgpu::Instance`/`Device`/`Queue` creation).
    pub fn try_new_with_context(
        window_target: impl Into<wgpu::SurfaceTarget<'static>>,
        shared_context: Option<Arc<GpuContext>>,
        width: u32,
        height: u32,
        limits: GpuResourceLimits,
    ) -> Option<Self> {
        Self::try_new_with_pacing(
            window_target,
            shared_context,
            width,
            height,
            limits,
            FramePacingMode::default(),
        )
    }

    /// Creates a `WindowSurfacePresenter` reusing `shared_context` (when surface-compatible) with an
    /// explicit [`FramePacingMode`].
    pub fn try_new_with_pacing(
        window_target: impl Into<wgpu::SurfaceTarget<'static>>,
        shared_context: Option<Arc<GpuContext>>,
        width: u32,
        height: u32,
        limits: GpuResourceLimits,
        pacing: FramePacingMode,
    ) -> Option<Self> {
        let target: wgpu::SurfaceTarget<'static> = window_target.into();
        if let Some(ctx) = shared_context {
            if let (Some(inst), Some(adapter)) = (ctx.instance(), ctx.adapter()) {
                if let Ok(surface) = inst.create_surface(target) {
                    if adapter.is_surface_supported(&surface) {
                        return Self::configure_from_parts(
                            surface, ctx, width, height, limits, pacing,
                        );
                    }
                }
                return None;
            }
        }
        let (ctx, surface) = GpuContext::try_new_for_surface(
            target,
            resolve_gpu_power_preference(wgpu::PowerPreference::HighPerformance),
        )?;
        Self::configure_from_parts(surface, ctx, width, height, limits, pacing)
    }

    /// Creates a new `WindowSurfacePresenter` with an explicit [`wgpu::PowerPreference`].
    pub fn try_new_with_power_preference(
        window_target: impl Into<wgpu::SurfaceTarget<'static>>,
        width: u32,
        height: u32,
        limits: GpuResourceLimits,
        power_preference: wgpu::PowerPreference,
    ) -> Option<Self> {
        let (ctx, surface) = GpuContext::try_new_for_surface(window_target, power_preference)?;
        Self::configure_from_parts(
            surface,
            ctx,
            width,
            height,
            limits,
            FramePacingMode::default(),
        )
    }

    fn configure_from_parts(
        surface: wgpu::Surface<'static>,
        context: Arc<GpuContext>,
        width: u32,
        height: u32,
        limits: GpuResourceLimits,
        pacing_mode: FramePacingMode,
    ) -> Option<Self> {
        let limits = limits.normalized();
        let adapter = context.adapter()?;
        let config = build_surface_config(&surface, adapter, width, height, limits, pacing_mode)?;
        surface.configure(context.device(), &config);
        let _ = context.pipelines_for(config.format);
        let resources = WgpuFrameResources::new(context.device());
        Some(Self {
            surface,
            context,
            config,
            resources,
            composed_target: None,
            composed_valid: false,
            pending_surface_reconfigure: false,
            last_composed_clear: None,
            consecutive_full_repaints: 0,
            limits,
            pacing_mode,
        })
    }

    /// Updates the swapchain `PresentMode` to match `pacing` if capabilities differ.
    pub fn set_pacing_mode(&mut self, pacing: FramePacingMode) {
        self.pacing_mode = pacing;
        let Some(adapter) = self.context.adapter() else {
            return;
        };
        let caps = self.surface.get_capabilities(adapter);
        let next = select_present_mode_for_backend(
            &caps.present_modes,
            pacing,
            adapter.get_info().backend,
        );
        if self.config.present_mode != next {
            self.config.present_mode = next;
            self.surface.configure(self.context.device(), &self.config);
        }
    }

    /// Returns `true` when the active swapchain present mode synchronizes to display VSync.
    #[must_use]
    pub fn is_vsync_paced(&self) -> bool {
        matches!(
            self.config.present_mode,
            wgpu::PresentMode::Fifo | wgpu::PresentMode::FifoRelaxed | wgpu::PresentMode::AutoVsync
        )
    }

    /// Returns the shared `Arc<GpuContext>` backing this window presenter.
    pub fn gpu_context(&self) -> &Arc<GpuContext> {
        &self.context
    }

    /// Registers an external host `wgpu::TextureView` for [`ExternalTextureId`] rendering.
    pub fn register_external_texture(&self, id: ExternalTextureId, view: &wgpu::TextureView) {
        self.context.register_external_texture(id, view);
    }

    /// Unregisters a previously registered [`ExternalTextureId`].
    pub fn unregister_external_texture(&self, id: ExternalTextureId) {
        self.context.unregister_external_texture(id);
    }

    /// Updates target swapchain dimensions and defers `surface.configure` until next present.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 && (self.config.width != width || self.config.height != height) {
            let max_dim = self.limits.max_viewport_dimension.max(1);
            self.config.width = width.clamp(1, max_dim);
            self.config.height = height.clamp(1, max_dim);
            self.pending_surface_reconfigure = true;
            if let Some(old) = self.composed_target.take() {
                old.destroy();
                let _ = self.context.device().poll(wgpu::PollType::Poll);
            }
            self.composed_valid = false;
            self.last_composed_clear = None;
            self.consecutive_full_repaints = DIRECT_PRESENT_FULL_REPAINT_THRESHOLD;
        }
    }

    fn flush_pending_surface_configure(&mut self) {
        if self.pending_surface_reconfigure {
            self.pending_surface_reconfigure = false;
            self.surface.configure(self.context.device(), &self.config);
        }
    }

    /// Releases transient offscreen targets and pooled scratch buffers while idle.
    pub fn trim_idle_resources(&mut self) {
        self.resources.trim_idle_resources(self.context.device());
        if let Some(old) = self.composed_target.take() {
            old.destroy();
            let _ = self.context.device().poll(wgpu::PollType::Poll);
        }
        self.composed_valid = false;
        self.last_composed_clear = None;
    }

    fn ensure_composed_target_ref<'t>(
        composed_target: &'t mut Option<OffscreenLayerTarget>,
        (composed_valid, last_composed_clear): (&mut bool, &mut Option<Color>),
        resources: &mut WgpuFrameResources,
        context: &GpuContext,
        (vw, vh, target_format): (u32, u32, wgpu::TextureFormat),
    ) -> &'t OffscreenLayerTarget {
        let format = target_format.remove_srgb_suffix();
        if composed_target
            .as_ref()
            .is_some_and(|t| t.size != (vw, vh) || t.format != format)
        {
            *composed_target = None;
        }
        if composed_target.is_none() {
            *composed_valid = false;
            *last_composed_clear = None;
            resources.invalidate_root_blur_bg();
        }
        composed_target.get_or_insert_with(|| {
            let (tex, view, aux_bg) = create_sampleable_target(
                context.device(),
                &context.aux_bgl,
                vw,
                vh,
                format,
                wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            );
            OffscreenLayerTarget {
                size: (vw, vh),
                format,
                _tex: tex,
                view,
                aux_bg,
                blur_src_bg: None,
            }
        })
    }

    /// Incrementally updates a persistent offscreen `Rgba8Unorm` target and presents it onto the swapchain.
    pub fn present_scene_damaged(
        &mut self,
        scene: &PaintScene,
        dirty: &[DamageRect],
        scroll_shifts: &[ScrollShiftHint],
    ) -> Option<FrameRenderStats> {
        self.flush_pending_surface_configure();
        let vw = self.config.width.max(1);
        let vh = self.config.height.max(1);
        let surface_scale = scene.scale_factor.clamp(1.0, 4.0);
        let intrinsic_plan = plan_damage_render(
            scene,
            dirty,
            scroll_shifts,
            (vw, vh),
            surface_scale,
            Some(scene.clear_color),
        );
        if matches!(intrinsic_plan, DamagePlan::FullRepaint) {
            self.consecutive_full_repaints = self.consecutive_full_repaints.saturating_add(1);
            if self.consecutive_full_repaints >= DIRECT_PRESENT_FULL_REPAINT_THRESHOLD {
                return self.present_scene(scene);
            }
        } else {
            self.consecutive_full_repaints = 0;
        }
        let stats =
            self.update_composed_target(scene, dirty, scroll_shifts, (vw, vh), surface_scale);
        self.present_composed_target(vw, vh)?;
        Some(stats)
    }

    fn update_composed_target(
        &mut self,
        scene: &PaintScene,
        dirty: &[DamageRect],
        scroll_shifts: &[ScrollShiftHint],
        (vw, vh): (u32, u32),
        surface_scale: f32,
    ) -> FrameRenderStats {
        let target = Self::ensure_composed_target_ref(
            &mut self.composed_target,
            (&mut self.composed_valid, &mut self.last_composed_clear),
            &mut self.resources,
            &self.context,
            (vw, vh, self.config.format),
        );
        let plan = plan_damage_render(
            scene,
            dirty,
            scroll_shifts,
            (vw, vh),
            surface_scale,
            self.composed_valid
                .then_some(self.last_composed_clear)
                .flatten(),
        );
        match plan {
            DamagePlan::NoOp => FrameRenderStats {
                backend_kind: ActiveBackendKind::Wgpu,
                draw_primitives_submitted: 0,
                draw_primitives_clamped: 0,
                vertices_generated: 0,
                indices_generated: 0,
            },
            DamagePlan::FullRepaint => {
                let s = self.resources.composite_scene(
                    &self.context,
                    scene,
                    &target.view,
                    target.format,
                    true,
                    (vw, vh),
                    surface_scale,
                    self.limits,
                );
                self.composed_valid = true;
                self.last_composed_clear = Some(scene.clear_color);
                s
            }
            DamagePlan::Partial { rects, shifts } => {
                let s = composite_scene_damaged(
                    &mut self.resources,
                    &self.context,
                    scene,
                    DamagedRenderTarget {
                        texture: &target._tex,
                        view: &target.view,
                        format: target.format,
                        vp_size: (vw, vh),
                        surface_scale,
                    },
                    (&rects, &shifts),
                    self.limits,
                );
                self.composed_valid = true;
                self.last_composed_clear = Some(scene.clear_color);
                s
            }
        }
    }

    fn present_composed_target(&mut self, vw: u32, vh: u32) -> Option<()> {
        let frame = acquire_surface_texture(&self.surface, self.context.device(), &self.config)?;
        let target = self.composed_target.as_ref()?;
        if self.config.format == target.format
            && self.config.usage.contains(wgpu::TextureUsages::COPY_DST)
        {
            let mut encoder =
                self.context
                    .device()
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("KRui Swapchain Copy Present"),
                    });
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &target._tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &frame.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width: vw,
                    height: vh,
                    depth_or_array_layers: 1,
                },
            );
            self.context
                .queue()
                .submit(std::iter::once(encoder.finish()));
        } else {
            let view = frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            blit_aux_to_view(
                &mut self.resources,
                &self.context,
                &target.aux_bg,
                &view,
                self.config.format,
                (vw, vh),
            );
        }
        self.context.queue().present(frame);
        Some(())
    }

    /// Composites and presents `scene` onto the window swapchain surface.
    pub fn present_scene(&mut self, scene: &PaintScene) -> Option<FrameRenderStats> {
        self.flush_pending_surface_configure();
        self.composed_valid = false;
        let frame = acquire_surface_texture(&self.surface, self.context.device(), &self.config)?;
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let surface_scale = if self.config.width > 0 && self.config.height > 0 {
            scene.scale_factor.clamp(1.0, 4.0)
        } else {
            1.0
        };
        let sampleable = self
            .config
            .usage
            .contains(wgpu::TextureUsages::TEXTURE_BINDING);
        let stats = self.resources.composite_scene(
            &self.context,
            scene,
            &view,
            self.config.format,
            sampleable,
            (self.config.width, self.config.height),
            surface_scale,
            self.limits,
        );
        self.context.queue().present(frame);
        Some(stats)
    }
}

fn build_surface_config(
    surface: &wgpu::Surface<'static>,
    adapter: &wgpu::Adapter,
    width: u32,
    height: u32,
    limits: GpuResourceLimits,
    pacing_mode: FramePacingMode,
) -> Option<wgpu::SurfaceConfiguration> {
    // CSS Color 4 blends in gamma-encoded sRGB; prefer a non-`*Srgb` surface so the
    // swapchain matches `Rgba8Unorm` offscreen targets and `TinySkiaRenderer`.
    let caps = surface.get_capabilities(adapter);
    let format = caps
        .formats
        .iter()
        .copied()
        .find(|f| !f.has_srgb_suffix())
        .or_else(|| caps.formats.first().copied())?;
    let present_mode = select_present_mode_for_backend(
        &caps.present_modes,
        pacing_mode,
        adapter.get_info().backend,
    );
    let mut usage = if caps.usages.contains(wgpu::TextureUsages::TEXTURE_BINDING) {
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING
    } else {
        wgpu::TextureUsages::RENDER_ATTACHMENT
    };
    if caps.usages.contains(wgpu::TextureUsages::COPY_DST) {
        usage |= wgpu::TextureUsages::COPY_DST;
    }
    Some(wgpu::SurfaceConfiguration {
        usage,
        format,
        color_space: wgpu::SurfaceColorSpace::Auto,
        width: width.clamp(1, limits.max_viewport_dimension),
        height: height.clamp(1, limits.max_viewport_dimension),
        present_mode,
        alpha_mode: caps
            .alpha_modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Auto),
        view_formats: vec![],
        desired_maximum_frame_latency: 1,
    })
}

fn acquire_surface_texture(
    surface: &wgpu::Surface<'static>,
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
) -> Option<wgpu::SurfaceTexture> {
    match surface.get_current_texture() {
        wgpu::CurrentSurfaceTexture::Success(frame)
        | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => Some(frame),
        wgpu::CurrentSurfaceTexture::Outdated
        | wgpu::CurrentSurfaceTexture::Lost
        | wgpu::CurrentSurfaceTexture::Validation => {
            surface.configure(device, config);
            match surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(frame)
                | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => Some(frame),
                wgpu::CurrentSurfaceTexture::Timeout
                | wgpu::CurrentSurfaceTexture::Occluded
                | wgpu::CurrentSurfaceTexture::Outdated
                | wgpu::CurrentSurfaceTexture::Lost
                | wgpu::CurrentSurfaceTexture::Validation => None,
            }
        }
        wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_present_mode_uses_mailbox_for_windows_vulkan_display_native() {
        let all = [
            wgpu::PresentMode::Fifo,
            wgpu::PresentMode::AutoVsync,
            wgpu::PresentMode::Mailbox,
        ];
        #[cfg(target_os = "windows")]
        assert_eq!(
            select_present_mode_for_backend(
                &all,
                FramePacingMode::DisplayNative,
                wgpu::Backend::Vulkan
            ),
            wgpu::PresentMode::Mailbox
        );
        #[cfg(not(target_os = "windows"))]
        assert_eq!(
            select_present_mode_for_backend(
                &all,
                FramePacingMode::DisplayNative,
                wgpu::Backend::Vulkan
            ),
            wgpu::PresentMode::AutoVsync
        );
        assert_eq!(
            select_present_mode_for_backend(
                &all,
                FramePacingMode::DisplayNative,
                wgpu::Backend::Dx12
            ),
            wgpu::PresentMode::AutoVsync
        );
        let vsync_only = [wgpu::PresentMode::Fifo, wgpu::PresentMode::AutoVsync];
        assert_eq!(
            select_present_mode_for_backend(
                &vsync_only,
                FramePacingMode::DisplayNative,
                wgpu::Backend::Vulkan
            ),
            wgpu::PresentMode::AutoVsync
        );
    }
}
