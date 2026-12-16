//! Hardware-accelerated `wgpu::Surface` presenter sharing `Arc<GpuContext>`.

use crate::blur_pass::OffscreenLayerTarget;
use crate::gpu_context::GpuContext;
use crate::wgpu_compositor::WgpuFrameResources;
use crate::wgpu_compositor_exec::blit_aux_to_view;
use crate::wgpu_damage::{plan_damage_render, DamagePlan};
use crate::wgpu_damage_exec::composite_scene_damaged;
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

impl WindowSurfacePresenter {
    /// Creates a new `WindowSurfacePresenter` with `wgpu::PowerPreference::HighPerformance`.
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
            wgpu::PowerPreference::HighPerformance,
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
        let (ctx, surface) =
            GpuContext::try_new_for_surface(target, wgpu::PowerPreference::HighPerformance)?;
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
        let next = select_present_mode(&caps.present_modes, pacing);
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

    /// Reconfigures the swapchain dimensions on window resize.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 && (self.config.width != width || self.config.height != height) {
            let max_dim = self.limits.max_viewport_dimension.max(1);
            self.config.width = width.clamp(1, max_dim);
            self.config.height = height.clamp(1, max_dim);
            self.surface.configure(self.context.device(), &self.config);
            self.composed_target = None;
            self.composed_valid = false;
            self.last_composed_clear = None;
            self.consecutive_full_repaints = DIRECT_PRESENT_FULL_REPAINT_THRESHOLD;
        }
    }

    fn ensure_composed_target(&mut self, vw: u32, vh: u32) {
        let format = wgpu::TextureFormat::Rgba8Unorm;
        if self
            .composed_target
            .as_ref()
            .is_none_or(|t| t.size != (vw, vh) || t.format != format)
        {
            let (tex, view, aux_bg) = create_sampleable_target(
                self.context.device(),
                &self.context.aux_bgl,
                vw,
                vh,
                format,
                wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            );
            self.composed_target = Some(OffscreenLayerTarget {
                size: (vw, vh),
                format,
                _tex: tex,
                view,
                aux_bg,
                blur_src_bg: None,
            });
            self.composed_valid = false;
            self.last_composed_clear = None;
            self.resources.invalidate_root_blur_bg();
        }
    }

    /// Incrementally updates a persistent offscreen `Rgba8Unorm` target and presents it onto the swapchain.
    pub fn present_scene_damaged(
        &mut self,
        scene: &PaintScene,
        dirty: &[DamageRect],
        scroll_shifts: &[ScrollShiftHint],
    ) -> Option<FrameRenderStats> {
        let vw = self.config.width.max(1);
        let vh = self.config.height.max(1);
        let surface_scale = scene.scale_factor.clamp(1.0, 4.0);
        let intrinsic_plan = plan_damage_render(
            scene,
            dirty,
            scroll_shifts,
            (vw, vh),
            surface_scale,
            true,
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

    #[expect(
        clippy::expect_used,
        reason = "ensure_composed_target allocates composed_target immediately before"
    )]
    fn update_composed_target(
        &mut self,
        scene: &PaintScene,
        dirty: &[DamageRect],
        scroll_shifts: &[ScrollShiftHint],
        (vw, vh): (u32, u32),
        surface_scale: f32,
    ) -> FrameRenderStats {
        self.ensure_composed_target(vw, vh);
        let plan = plan_damage_render(
            scene,
            dirty,
            scroll_shifts,
            (vw, vh),
            surface_scale,
            self.composed_valid,
            self.last_composed_clear,
        );
        let target = self
            .composed_target
            .as_ref()
            .expect("composed target allocated");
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
                    (&target._tex, &target.view, target.format),
                    (vw, vh, surface_scale),
                    (&rects, &shifts),
                    self.limits,
                );
                self.composed_valid = true;
                self.last_composed_clear = Some(scene.clear_color);
                s
            }
        }
    }

    #[expect(
        clippy::expect_used,
        reason = "composed_target is allocated before presenting"
    )]
    fn present_composed_target(&mut self, vw: u32, vh: u32) -> Option<()> {
        let frame = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(_) => {
                self.surface.configure(self.context.device(), &self.config);
                self.surface.get_current_texture().ok()?
            }
        };
        let target = self
            .composed_target
            .as_ref()
            .expect("composed target allocated");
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
                wgpu::ImageCopyTexture {
                    texture: &target._tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::ImageCopyTexture {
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
        frame.present();
        Some(())
    }

    /// Composites and presents `scene` onto the window swapchain surface.
    pub fn present_scene(&mut self, scene: &PaintScene) -> Option<FrameRenderStats> {
        self.composed_valid = false;
        let frame = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(_) => {
                self.surface.configure(self.context.device(), &self.config);
                self.surface.get_current_texture().ok()?
            }
        };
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
        frame.present();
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
        .find(|f| !f.is_srgb())
        .or_else(|| caps.formats.first().copied())?;
    let present_mode = select_present_mode(&caps.present_modes, pacing_mode);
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
