//! Hardware-accelerated `wgpu::Surface` presenter sharing `Arc<GpuContext>`.

mod fused_present;
mod swapchain;

pub use self::swapchain::select_present_mode;
pub(crate) use self::swapchain::select_present_mode_for_backend;
use self::swapchain::{AcquireOutcome, acquire_surface_texture, build_surface_config};
use crate::blur_pass::OffscreenLayerTarget;
use crate::gpu_context::GpuContext;
use crate::wgpu_damage::{DamagePlan, plan_damage_render};
use crate::wgpu_frame_resources::WgpuFrameResources;
use crate::wgpu_pipeline::create_sampleable_target;
use krui_scene::{
    FrameRenderStats, GpuResourceLimits, PaintScene, RendererRuntimeConfig, ScrollShiftHint,
};
use krui_style::Color;
use krui_ui_types::ExternalTextureId;
use krui_ui_types::{DamageRect, FramePacingMode};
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
    readiness: crate::SurfaceReadiness,
    anim_state: crate::wgpu_backend::ComposeAnimState,
    composed_scene: Option<PaintScene>,
}

struct ComposedCacheState<'a> {
    composed_valid: &'a mut bool,
    last_composed_clear: &'a mut Option<Color>,
}

struct TargetFormatSpec {
    vw: u32,
    vh: u32,
    target_format: wgpu::TextureFormat,
}

/// Configuration passed to [`WindowSurfacePresenter::try_new_with_config`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfacePresenterConfig {
    pub width: u32,
    pub height: u32,
    pub limits: GpuResourceLimits,
    pub pacing: FramePacingMode,
    pub runtime_config: RendererRuntimeConfig,
}

impl WindowSurfacePresenter {
    /// Creates a new `WindowSurfacePresenter` with default [`RendererRuntimeConfig`].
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
        Self::try_new_with_config(
            window_target,
            shared_context,
            SurfacePresenterConfig {
                width,
                height,
                limits,
                pacing,
                runtime_config: RendererRuntimeConfig::default(),
            },
        )
    }

    /// Creates a `WindowSurfacePresenter` reusing `shared_context` (when surface-compatible) with an
    /// explicit [`SurfacePresenterConfig`].
    pub fn try_new_with_config(
        window_target: impl Into<wgpu::SurfaceTarget<'static>>,
        shared_context: Option<Arc<GpuContext>>,
        spec: SurfacePresenterConfig,
    ) -> Option<Self> {
        let target: wgpu::SurfaceTarget<'static> = window_target.into();
        if let Some(ctx) = shared_context
            && let (Some(inst), Some(adapter)) = (ctx.instance(), ctx.adapter())
        {
            if let Ok(surface) = inst.create_surface(target)
                && adapter.is_surface_supported(&surface)
            {
                return Self::configure_from_parts(
                    surface,
                    ctx,
                    spec.width,
                    spec.height,
                    spec.limits,
                    spec.pacing,
                );
            }
            return None;
        }
        let (ctx, surface) =
            GpuContext::try_new_for_surface_with_config(target, spec.runtime_config)?;
        Self::configure_from_parts(
            surface,
            ctx,
            spec.width,
            spec.height,
            spec.limits,
            spec.pacing,
        )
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
        drop(context.pipelines_for(config.format));
        let resources = WgpuFrameResources::new(context.device(), &context.frame_bgl);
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
            readiness: crate::SurfaceReadiness::Ready,
            anim_state: crate::wgpu_backend::ComposeAnimState::Idle,
            composed_scene: None,
        })
    }

    /// Prewarms all shader pipelines, blur pipelines/targets, and initial atlas pages for this surface (H3, H4, I7).
    pub fn prewarm(&mut self) {
        self.context.prewarm(self.config.format);
        if !self.context.memory_budget().is_low_memory {
            let vp = (self.config.width.max(1), self.config.height.max(1));
            let _ = self.resources.blur_targets.ensure(
                self.context.device(),
                self.context.blur(),
                &self.context.aux_bgl,
                vp,
                16,
            );
        }
        self.composed_valid = false;
        self.last_composed_clear = None;
        self.readiness = crate::SurfaceReadiness::Ready;
    }

    /// Returns `true` when surface/device loss requires re-running [`Self::prewarm`] before resuming (I7).
    #[must_use]
    pub const fn needs_prewarm(&self) -> bool {
        self.readiness.needs_prewarm()
    }

    /// Configures the per-frame deferred glyph rasterization budget (I1).
    pub fn set_glyph_raster_budget(&mut self, budget: u32) {
        self.resources.glyph_raster_budget = budget;
    }

    /// Returns `true` if the most recent compose pass left glyphs pending for the next frame (I1).
    #[must_use]
    pub fn pending_glyphs(&self) -> bool {
        self.resources.pending_glyphs
    }

    /// Evaluates closed-form compositor animations at `now` and presents without mutating `scene` (I2, I12).
    pub fn present_scene_with_anims(
        &mut self,
        scene: &PaintScene,
        layers: &krui_scene::LayerPropsTable,
        anims: &krui_scene::CompositorAnimBatch,
        now: krui_ui_types::Timestamp,
    ) -> crate::ComposeOutcome {
        self.present_scene_anims_internal(
            crate::CompositorSceneInput {
                scene,
                layers,
                anims,
                now,
            },
            None,
        )
    }

    /// Evaluates compositor animations at `input.now`, rendering full viewport while active
    /// and incremental damaged rects once settled so settled layers never snap back.
    pub fn present_scene_with_anims_damaged(
        &mut self,
        input: crate::CompositorSceneInput<'_>,
        dirty: &[DamageRect],
        scroll_shifts: &[ScrollShiftHint],
    ) -> crate::ComposeOutcome {
        self.present_scene_anims_internal(input, Some((dirty, scroll_shifts)))
    }

    fn present_scene_anims_internal(
        &mut self,
        input: crate::CompositorSceneInput<'_>,
        partial: Option<(&[DamageRect], &[ScrollShiftHint])>,
    ) -> crate::ComposeOutcome {
        let had_active = self.anim_state == crate::wgpu_backend::ComposeAnimState::Active;
        let (active_anims, stats_opt) =
            if input.anims.is_empty() || input.scene.prim_layer_ids.is_empty() {
                let stats_opt = match partial {
                    Some((dirty, shifts)) if !had_active => {
                        self.present_scene_damaged(input.scene, dirty, shifts)
                    }
                    _ => self.present_scene(input.scene),
                };
                (false, stats_opt)
            } else {
                let mut scratch = self.composed_scene.take().unwrap_or_else(|| {
                    PaintScene::new(
                        input.scene.width,
                        input.scene.height,
                        input.scene.clear_color,
                    )
                });
                let active = krui_scene::apply_compositor_anims_to_scene(
                    input.scene,
                    &mut scratch,
                    input.layers,
                    input.anims,
                    input.now,
                );
                let stats_opt = match partial {
                    Some((dirty, shifts)) if !active && !had_active => {
                        self.present_scene_damaged(&scratch, dirty, shifts)
                    }
                    _ => self.present_scene(&scratch),
                };
                self.composed_scene = Some(scratch);
                (active, stats_opt)
            };
        let presented = stats_opt.is_some();
        let keep_active = if presented {
            active_anims
        } else {
            had_active || active_anims
        };
        self.anim_state = if keep_active {
            crate::wgpu_backend::ComposeAnimState::Active
        } else {
            crate::wgpu_backend::ComposeAnimState::Idle
        };
        crate::ComposeOutcome {
            presented_at: input.now,
            pending_glyphs: self.resources.pending_glyphs,
            active_anims,
            readiness: self.readiness,
            status: if presented {
                crate::PresentStatus::Presented
            } else {
                crate::PresentStatus::Deferred
            },
            stats: stats_opt.unwrap_or_default(),
        }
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

    /// Returns the number of `queue.submit()` calls executed during the most recent presented frame.
    #[must_use]
    pub fn last_frame_submit_count(&self) -> u32 {
        self.resources.last_frame_submit_count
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
            let gpu_max = self
                .context
                .device()
                .limits()
                .max_texture_dimension_2d
                .max(1);
            let max_dim = self.limits.max_viewport_dimension.max(1).min(gpu_max);
            self.config.width = width.clamp(1, max_dim);
            self.config.height = height.clamp(1, max_dim);
            self.pending_surface_reconfigure = true;
            if let Some(old) = self.composed_target.take() {
                old.destroy();
                crate::gpu_context::poll_device_maintenance(self.context.device());
            }
            self.composed_valid = false;
            self.last_composed_clear = None;
            self.consecutive_full_repaints = DIRECT_PRESENT_FULL_REPAINT_THRESHOLD;
        }
    }

    fn flush_pending_surface_configure(&mut self) -> bool {
        let reconfigured = std::mem::take(&mut self.pending_surface_reconfigure);
        if reconfigured {
            self.surface.configure(self.context.device(), &self.config);
        }
        reconfigured
    }

    fn should_fallback_direct_present(&mut self, force_direct: bool) -> bool {
        if force_direct {
            self.consecutive_full_repaints = self.consecutive_full_repaints.saturating_add(1);
            self.consecutive_full_repaints >= DIRECT_PRESENT_FULL_REPAINT_THRESHOLD
        } else {
            self.consecutive_full_repaints = 0;
            false
        }
    }

    /// Releases transient offscreen scratch pools and stale image textures while preserving
    /// prewarmed pipelines, recently used blur targets (non-low-memory), and the composed target (I13).
    pub fn trim_idle_resources(&mut self) {
        let used_blur = self.resources.take_used_blur_since_last_trim();
        let keep_blur = !self.context.memory_budget().is_low_memory && used_blur;
        self.composed_scene = None;
        self.resources
            .trim_idle_resources(self.context.device(), keep_blur);
        self.context.trim_idle_caches();
    }

    /// Lightweight periodic cache maintenance safe to run while animations stay active.
    pub fn prune_dead_caches(&mut self) {
        let used_blur = self.resources.take_used_blur_since_last_trim();
        let keep_blur = !self.context.memory_budget().is_low_memory && used_blur;
        let _ = self
            .resources
            .prune_dead_caches(self.context.device(), keep_blur);
        self.context.trim_idle_caches();
    }

    fn ensure_composed_target_ref<'t>(
        composed_target: &'t mut Option<OffscreenLayerTarget>,
        cache: ComposedCacheState<'_>,
        resources: &mut WgpuFrameResources,
        context: &GpuContext,
        spec: TargetFormatSpec,
    ) -> &'t OffscreenLayerTarget {
        let format = spec.target_format.remove_srgb_suffix();
        if composed_target
            .as_ref()
            .is_some_and(|t| t.size != (spec.vw, spec.vh) || t.format != format)
            && let Some(old) = composed_target.take()
        {
            old.destroy();
        }
        if composed_target.is_none() {
            *cache.composed_valid = false;
            *cache.last_composed_clear = None;
            resources.invalidate_root_blur_bg();
        }
        composed_target.get_or_insert_with(|| {
            let (tex, view, aux_bg) = create_sampleable_target(
                context.device(),
                &context.aux_bgl,
                spec.vw,
                spec.vh,
                format,
                wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            );
            OffscreenLayerTarget {
                cache_key: crate::blur_pass::next_offscreen_target_key(),
                size: (spec.vw, spec.vh),
                format,
                _tex: tex,
                view,
                aux_bg,
                blur_src_bg: None,
            }
        })
    }

    /// Incrementally updates a persistent offscreen `Rgba8Unorm` target and presents it onto the swapchain
    /// in a single `CommandEncoder` and `queue.submit()` in steady state (splitting only on glyph atlas eviction).
    pub fn present_scene_damaged(
        &mut self,
        scene: &PaintScene,
        dirty: &[DamageRect],
        scroll_shifts: &[ScrollShiftHint],
    ) -> Option<FrameRenderStats> {
        if self.readiness.needs_prewarm() {
            return None;
        }
        let reconfigured = self.flush_pending_surface_configure();
        if self
            .context
            .memory_budget()
            .direct_present_without_composed_target
        {
            return self.present_scene(scene);
        }
        let vw = self.config.width.max(1);
        let vh = self.config.height.max(1);
        let surface_scale = crate::radii::sanitize_scale(scene.scale_factor);
        if self.anim_state == crate::wgpu_backend::ComposeAnimState::Active
            || (self.resources.pending_glyphs && !scroll_shifts.is_empty())
        {
            return self.present_scene(scene);
        }
        let merged_dirty = crate::merge_pending_damage(dirty, &self.resources.pending_glyph_damage);
        let eff_dirty = merged_dirty.as_deref().unwrap_or(dirty);
        let prev_valid_clear = self
            .composed_valid
            .then_some(self.last_composed_clear)
            .flatten();
        let plan = plan_damage_render(
            scene,
            eff_dirty,
            scroll_shifts,
            (vw, vh, self.limits.max_draw_commands_per_frame),
            surface_scale,
            prev_valid_clear,
        );
        if matches!(plan, DamagePlan::NoOp) {
            if self.resources.pending_glyphs {
                return self.present_scene(scene);
            }
            self.consecutive_full_repaints = 0;
            self.resources.last_frame_submit_count = 0;
            return Some(fused_present::empty_wgpu_stats());
        }
        let full_damage = prev_valid_clear == Some(scene.clear_color)
            && matches!(plan, DamagePlan::FullRepaint)
            || (prev_valid_clear != Some(scene.clear_color)
                && matches!(
                    plan_damage_render(
                        scene,
                        eff_dirty,
                        scroll_shifts,
                        (vw, vh, self.limits.max_draw_commands_per_frame),
                        surface_scale,
                        Some(scene.clear_color),
                    ),
                    DamagePlan::FullRepaint
                ));
        let force_direct = full_damage
            || (reconfigured
                && self.consecutive_full_repaints >= DIRECT_PRESENT_FULL_REPAINT_THRESHOLD);
        if self.should_fallback_direct_present(force_direct) {
            return self.present_scene(scene);
        }
        let frame =
            match acquire_surface_texture(&self.surface, self.context.device(), &self.config) {
                AcquireOutcome::Ready(f) => f,
                AcquireOutcome::Suboptimal(f) => {
                    self.pending_surface_reconfigure = true;
                    self.consecutive_full_repaints = DIRECT_PRESENT_FULL_REPAINT_THRESHOLD;
                    f
                }
                AcquireOutcome::Lost => {
                    self.readiness = crate::SurfaceReadiness::NeedsPrewarm;
                    return None;
                }
                AcquireOutcome::RetryLater => {
                    self.composed_valid = false;
                    return None;
                }
            };
        let can_copy = self.config.format == self.config.format.remove_srgb_suffix()
            && self.config.usage.contains(wgpu::TextureUsages::COPY_DST);
        let target = Self::ensure_composed_target_ref(
            &mut self.composed_target,
            ComposedCacheState {
                composed_valid: &mut self.composed_valid,
                last_composed_clear: &mut self.last_composed_clear,
            },
            &mut self.resources,
            &self.context,
            TargetFormatSpec {
                vw,
                vh,
                target_format: self.config.format,
            },
        );
        let stats = fused_present::update_and_present_composed_target(
            fused_present::FusedPresentState {
                context: &self.context,
                resources: &mut self.resources,
                target,
                composed_valid: &mut self.composed_valid,
                last_composed_clear: &mut self.last_composed_clear,
                config_format: self.config.format,
                limits: self.limits,
            },
            &frame,
            scene,
            plan,
            fused_present::PresentFrameSpec {
                vw,
                vh,
                surface_scale,
                can_copy,
            },
        );
        self.context.queue().present(frame);
        Some(stats)
    }

    /// Composites and presents `scene` onto the window swapchain surface.
    pub fn present_scene(&mut self, scene: &PaintScene) -> Option<FrameRenderStats> {
        if self.readiness.needs_prewarm() {
            return None;
        }
        self.flush_pending_surface_configure();
        self.composed_valid = false;
        let frame =
            match acquire_surface_texture(&self.surface, self.context.device(), &self.config) {
                AcquireOutcome::Ready(f) => f,
                AcquireOutcome::Suboptimal(f) => {
                    self.pending_surface_reconfigure = true;
                    f
                }
                AcquireOutcome::Lost => {
                    self.readiness = crate::SurfaceReadiness::NeedsPrewarm;
                    return None;
                }
                AcquireOutcome::RetryLater => return None,
            };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let surface_scale = if self.config.width > 0 && self.config.height > 0 {
            crate::radii::sanitize_scale(scene.scale_factor)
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
            crate::wgpu_compositor::CompositeTarget {
                out_view: &view,
                out_format: self.config.format,
                out_is_sampleable: sampleable,
                vp_size: (self.config.width, self.config.height),
                surface_scale,
                limits: self.limits,
            },
        );
        self.context.queue().present(frame);
        self.anim_state = crate::wgpu_backend::ComposeAnimState::Idle;
        Some(stats)
    }
}

impl Drop for WindowSurfacePresenter {
    fn drop(&mut self) {
        if let Some(old) = self.composed_target.take() {
            old.destroy();
        }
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
