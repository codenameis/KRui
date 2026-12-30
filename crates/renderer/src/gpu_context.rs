//! Shared `Arc<GpuContext>` owning the `wgpu::Instance`, `Adapter`, `Device`, `Queue`,
//! compiled shader pipelines, Dual-Kawase blur pipelines, and multi-page `DualGlyphAtlas`.

mod backend_select;

use crate::blur_pass::BlurPipelineShared;
use crate::dual_atlas::{DUAL_ATLAS_SIZE, DualGlyphAtlas};
use crate::image_cache::{ExternalTextureRegistry, ImageGpuCache, MipmapBlitter};
use crate::wgpu_pipeline::{
    AtlasTextureViewSpec, FormatPipelines, compile_format_pipelines,
    create_atlas_bind_group_layout, create_aux_bind_group_layout, create_color_atlas_texture,
    create_dual_atlas_bind_group, create_dual_atlas_sampler, create_dummy_aux_bind_group,
    create_frame_uniform_bind_group_layout, create_mask_atlas_texture,
};
use backend_select::{
    candidate_single_backends, request_adapter_device, resolve_adapter_budget,
    to_wgpu_backends_override, to_wgpu_power_preference,
};
use krui_scene::{
    GpuApiBackend, GpuPowerPreference, MemoryBudgetProfile, RendererRuntimeConfig,
    ResolvedMemoryBudget,
};
use krui_ui_types::{DecodedImage, ExternalTextureId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

static GPU_INIT_LOCK: Mutex<()> = Mutex::new(());

mod atlas_pool;
pub(crate) use self::atlas_pool::SharedGpuAtlas;

/// Shared GPU context (`Arc<GpuContext>`) reused across `WgpuRenderer`, `AdaptiveRenderer`,
/// and `WindowSurfacePresenter` so KRui never creates duplicate `wgpu::Instance`/`Device` pairs.
pub struct GpuContext {
    instance: Option<wgpu::Instance>,
    adapter: Option<wgpu::Adapter>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    effects_shader: OnceLock<wgpu::ShaderModule>,
    lean_pipeline_layout: wgpu::PipelineLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pub(crate) atlas_bgl: wgpu::BindGroupLayout,
    pub(crate) frame_bgl: wgpu::BindGroupLayout,
    budget: ResolvedMemoryBudget,
    verify_damage_parity: bool,
    pub(crate) aux_bgl: wgpu::BindGroupLayout,
    pub(crate) _dummy_aux_tex: wgpu::Texture,
    pub(crate) dummy_aux_bg: wgpu::BindGroup,
    pub(crate) blur_uniform_align: u32,
    blur: OnceLock<BlurPipelineShared>,
    mipmap_blitter: OnceLock<MipmapBlitter>,
    pub(crate) atlas: Mutex<SharedGpuAtlas>,
    pub(crate) image_cache: Mutex<ImageGpuCache>,
    pub(crate) external_textures: Mutex<ExternalTextureRegistry>,
    format_pipelines: Mutex<HashMap<wgpu::TextureFormat, Arc<FormatPipelines>>>,
}

impl GpuContext {
    /// Probes the system for a `wgpu` adapter using default [`RendererRuntimeConfig`].
    pub fn try_new() -> Option<Arc<Self>> {
        Self::try_new_with_config(RendererRuntimeConfig::default())
    }

    /// Probes the system for a `wgpu` adapter using an explicit injected [`RendererRuntimeConfig`].
    pub fn try_new_with_config(config: RendererRuntimeConfig) -> Option<Arc<Self>> {
        let _guard = GPU_INIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let resolved_pref = to_wgpu_power_preference(config.power_preference);
        for backend in candidate_single_backends(config.api_backend) {
            if let Some(ctx) = Self::probe_headless_backends(
                backend,
                resolved_pref,
                config.memory_budget,
                config.verify_damage_parity,
            ) {
                return Some(ctx);
            }
        }
        None
    }

    /// Probes the system for a `wgpu` adapter with an explicit [`wgpu::PowerPreference`].
    pub fn try_new_with_power_preference(
        power_preference: wgpu::PowerPreference,
    ) -> Option<Arc<Self>> {
        Self::try_new_with_memory_budget(power_preference, MemoryBudgetProfile::Auto)
    }

    /// Probes the system sequentially per single backend (OS default order).
    pub fn try_new_with_memory_budget(
        power_preference: wgpu::PowerPreference,
        profile: MemoryBudgetProfile,
    ) -> Option<Arc<Self>> {
        let mapped_pref = match power_preference {
            wgpu::PowerPreference::LowPower => GpuPowerPreference::LowPower,
            wgpu::PowerPreference::HighPerformance => GpuPowerPreference::HighPerformance,
            wgpu::PowerPreference::None => GpuPowerPreference::None,
        };
        Self::try_new_with_config(RendererRuntimeConfig {
            power_preference: mapped_pref,
            memory_budget: profile,
            ..RendererRuntimeConfig::default()
        })
    }

    fn probe_headless_backends(
        backends: wgpu::Backends,
        power_preference: wgpu::PowerPreference,
        profile: MemoryBudgetProfile,
        verify_damage_parity: bool,
    ) -> Option<Arc<Self>> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .ok()?;
        let (device, queue) = request_adapter_device(&adapter)?;
        Some(Self::build(
            Some(instance),
            Some(adapter),
            device,
            queue,
            profile,
            verify_damage_parity,
        ))
    }

    /// Creates a `GpuContext` + `wgpu::Surface` compatible with `window_target`.
    pub(crate) fn try_new_for_surface_with_config(
        window_target: impl Into<wgpu::SurfaceTarget<'static>>,
        config: RendererRuntimeConfig,
    ) -> Option<(Arc<Self>, wgpu::Surface<'static>)> {
        let _guard = GPU_INIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let enabled = wgpu::Instance::enabled_backend_features();
        if enabled.is_empty() {
            return None;
        }
        let backend = match to_wgpu_backends_override(config.api_backend) {
            Some(explicit) => {
                let filtered = explicit.intersection(enabled);
                if filtered.is_empty() {
                    return None;
                }
                filtered
            }
            None => (wgpu::Backends::PRIMARY | wgpu::Backends::GL).intersection(enabled),
        };
        let resolved_pref = to_wgpu_power_preference(config.power_preference);
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: backend,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance.create_surface(window_target).ok()?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: resolved_pref,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .ok()?;
        let (device, queue) = request_adapter_device(&adapter)?;
        let ctx = Self::build(
            Some(instance),
            Some(adapter),
            device,
            queue,
            config.memory_budget,
            config.verify_damage_parity,
        );
        Some((ctx, surface))
    }

    /// Creates a `GpuContext` + `wgpu::Surface` guaranteed compatible with `window_target`.
    pub(crate) fn try_new_for_surface(
        window_target: impl Into<wgpu::SurfaceTarget<'static>>,
        power_preference: wgpu::PowerPreference,
    ) -> Option<(Arc<Self>, wgpu::Surface<'static>)> {
        let mapped_pref = match power_preference {
            wgpu::PowerPreference::LowPower => GpuPowerPreference::LowPower,
            wgpu::PowerPreference::HighPerformance => GpuPowerPreference::HighPerformance,
            wgpu::PowerPreference::None => GpuPowerPreference::None,
        };
        Self::try_new_for_surface_with_config(
            window_target,
            RendererRuntimeConfig {
                power_preference: mapped_pref,
                api_backend: GpuApiBackend::Auto,
                ..RendererRuntimeConfig::default()
            },
        )
    }

    /// Wraps an external host's `wgpu::Device` and `wgpu::Queue` in a shared `Arc<GpuContext>`.
    pub fn from_device(device: wgpu::Device, queue: wgpu::Queue) -> Arc<Self> {
        Self::from_device_with_memory_budget(device, queue, MemoryBudgetProfile::Auto)
    }

    /// Wraps an external host's `wgpu::Device` and `wgpu::Queue` with an explicit [`MemoryBudgetProfile`].
    pub fn from_device_with_memory_budget(
        device: wgpu::Device,
        queue: wgpu::Queue,
        profile: MemoryBudgetProfile,
    ) -> Arc<Self> {
        Self::build(None, None, device, queue, profile, false)
    }

    pub(crate) const fn verify_damage_parity(&self) -> bool {
        self.verify_damage_parity
    }

    fn build(
        instance: Option<wgpu::Instance>,
        adapter: Option<wgpu::Adapter>,
        device: wgpu::Device,
        queue: wgpu::Queue,
        profile: MemoryBudgetProfile,
        verify_damage_parity: bool,
    ) -> Arc<Self> {
        let budget = resolve_adapter_budget(profile, adapter.as_ref());
        let atlas_bgl = create_atlas_bind_group_layout(&device);
        let aux_bgl = create_aux_bind_group_layout(&device);
        let frame_bgl = create_frame_uniform_bind_group_layout(&device);
        let mut packer = DualGlyphAtlas::with_caps_and_dim(
            budget.max_mask_atlas_layers,
            budget.max_color_atlas_layers,
            budget.initial_mask_atlas_dim,
        );
        let mask_gpu_layers = packer.active_mask_layers();
        let color_gpu_layers = packer.active_color_layers();
        let mask_tex = create_mask_atlas_texture(&device, mask_gpu_layers, packer.mask_dim());
        let color_tex = create_color_atlas_texture(&device, color_gpu_layers, packer.color_dim());
        let sampler = create_dual_atlas_sampler(&device);
        let atlas_bg = Arc::new(create_dual_atlas_bind_group(
            &device,
            &atlas_bgl,
            AtlasTextureViewSpec {
                texture: &mask_tex,
                layers: mask_gpu_layers,
            },
            AtlasTextureViewSpec {
                texture: &color_tex,
                layers: color_gpu_layers,
            },
            &sampler,
        ));
        packer.upload_dirty_pages(&queue, &mask_tex, &color_tex);
        let (dummy_tex, dummy_bg) = create_dummy_aux_bind_group(&device, &aux_bgl);
        let lean_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("KRui Lean SDF PipelineLayout"),
            bind_group_layouts: &[Some(&atlas_bgl), Some(&frame_bgl)],
            immediate_size: 0,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("KRui SDF PipelineLayout"),
            bind_group_layouts: &[Some(&atlas_bgl), Some(&aux_bgl)],
            immediate_size: 0,
        });
        let blur_uniform_align = device.limits().min_uniform_buffer_offset_alignment.max(256);
        let map = HashMap::with_capacity(2);

        Arc::new(Self {
            instance,
            adapter,
            device,
            queue,
            effects_shader: OnceLock::new(),
            lean_pipeline_layout,
            pipeline_layout,
            atlas_bgl,
            frame_bgl,
            budget,
            verify_damage_parity,
            aux_bgl,
            _dummy_aux_tex: dummy_tex,
            dummy_aux_bg: dummy_bg,
            blur_uniform_align,
            blur: OnceLock::new(),
            mipmap_blitter: OnceLock::new(),
            atlas: Mutex::new(SharedGpuAtlas {
                packer,
                mask_tex,
                mask_gpu_layers,
                color_tex,
                color_gpu_layers,
                sampler,
                bind_group: atlas_bg,
            }),
            image_cache: Mutex::new(ImageGpuCache::with_max_bytes(budget.max_image_cache_bytes)),
            external_textures: Mutex::new(ExternalTextureRegistry::default()),
            format_pipelines: Mutex::new(map),
        })
    }

    /// Returns the resolved [`ResolvedMemoryBudget`] active on this GPU context.
    pub const fn memory_budget(&self) -> ResolvedMemoryBudget {
        self.budget
    }

    /// Returns the `wgpu::Instance` if owned by this context.
    pub fn instance(&self) -> Option<&wgpu::Instance> {
        self.instance.as_ref()
    }

    /// Returns the `wgpu::Adapter` if owned by this context.
    pub fn adapter(&self) -> Option<&wgpu::Adapter> {
        self.adapter.as_ref()
    }

    /// Returns a reference to the shared `wgpu::Device`.
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// Returns a reference to the shared `wgpu::Queue`.
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    pub(crate) fn atlas_dims(&self) -> (u32, u32) {
        (self.budget.initial_mask_atlas_dim, DUAL_ATLAS_SIZE)
    }

    pub(crate) fn effects_shader(&self) -> &wgpu::ShaderModule {
        self.effects_shader.get_or_init(|| {
            self.device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("KRui Phase4 SDF Uber-Shader"),
                    source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
                })
        })
    }

    pub(crate) fn shader(&self) -> &wgpu::ShaderModule {
        self.effects_shader()
    }

    pub(crate) fn pipeline_layout(&self) -> &wgpu::PipelineLayout {
        &self.pipeline_layout
    }

    pub(crate) fn blur(&self) -> &BlurPipelineShared {
        self.blur
            .get_or_init(|| BlurPipelineShared::new(&self.device))
    }

    pub(crate) fn mipmap_blitter(&self) -> &MipmapBlitter {
        self.mipmap_blitter
            .get_or_init(|| MipmapBlitter::new(&self.device))
    }

    /// Returns `(cached_glyph_count, eviction_count)` from the shared `DualGlyphAtlas`.
    pub fn atlas_stats(&self) -> (usize, u64) {
        let guard = lock_unpoisoned(&self.atlas);
        (
            guard.packer.cached_glyph_count(),
            guard.packer.eviction_count(),
        )
    }

    pub(crate) fn pipelines_for(&self, format: wgpu::TextureFormat) -> Arc<FormatPipelines> {
        let mut guard = lock_unpoisoned(&self.format_pipelines);
        if let Some(p) = guard.get(&format) {
            return Arc::clone(p);
        }
        let compiled = Arc::new(compile_format_pipelines(
            &self.device,
            &self.lean_pipeline_layout,
            format,
        ));
        guard.insert(format, Arc::clone(&compiled));
        compiled
    }

    /// Compiles all shader modules, blur pipelines, and format pipelines (for both
    /// `surface_format` and offscreen `Rgba8Unorm`) ahead of the hot path (H3, I7).
    pub fn prewarm(&self, surface_format: wgpu::TextureFormat) {
        let fx_shader = self.effects_shader();
        let _ = self.blur();
        let _ = self.mipmap_blitter();
        for fmt in [surface_format, wgpu::TextureFormat::Rgba8Unorm] {
            let pipes = self.pipelines_for(fmt);
            let _ = pipes.effects_pipeline(&self.device, fx_shader, &self.pipeline_layout);
            let _ = pipes.canvas_pipeline(&self.device, fx_shader, &self.pipeline_layout);
            let _ = pipes.stencil_pipelines(&self.device, fx_shader, &self.pipeline_layout);
        }
        drop(lock_unpoisoned(&self.atlas).sync_and_upload(
            &self.device,
            &self.queue,
            &self.atlas_bgl,
        ));
    }

    /// Registers an external host `wgpu::TextureView`, returning `false` when the registry cap is reached.
    pub fn try_register_external_texture(
        &self,
        id: ExternalTextureId,
        view: &wgpu::TextureView,
    ) -> bool {
        lock_unpoisoned(&self.external_textures).register(&self.device, &self.aux_bgl, id, view)
    }

    /// Registers an external host `wgpu::TextureView` for [`ExternalTextureId`] slots (`<img>`/`ExternalTexture`).
    pub fn register_external_texture(&self, id: ExternalTextureId, view: &wgpu::TextureView) {
        let _ = self.try_register_external_texture(id, view);
    }

    pub(crate) fn register_external_texture_with_uv(
        &self,
        id: ExternalTextureId,
        view: &wgpu::TextureView,
        uv_rect: [f32; 4],
    ) {
        let _ = lock_unpoisoned(&self.external_textures).register_with_uv(
            &self.device,
            &self.aux_bgl,
            id,
            view,
            uv_rect,
        );
    }

    pub(crate) fn set_external_texture_uv(&self, id: ExternalTextureId, uv_rect: [f32; 4]) {
        lock_unpoisoned(&self.external_textures).set_uv_rect(id, uv_rect);
    }

    /// Returns `(registered_count, rejected_count)` for external host textures.
    pub fn external_texture_stats(&self) -> (usize, u64) {
        lock_unpoisoned(&self.external_textures).stats()
    }

    /// Removes a previously registered [`ExternalTextureId`] binding.
    pub fn unregister_external_texture(&self, id: ExternalTextureId) {
        lock_unpoisoned(&self.external_textures).unregister(id);
    }

    pub(crate) fn begin_image_frame(&self) {
        lock_unpoisoned(&self.image_cache).begin_frame();
    }

    /// Returns `(entry_count, total_gpu_bytes)` tracked by the shared image texture cache.
    pub fn image_cache_stats(&self) -> (usize, usize) {
        lock_unpoisoned(&self.image_cache).stats()
    }

    /// Evicts cached GPU image textures not referenced during the latest full frame render.
    pub fn trim_idle_caches(&self) {
        let evicted = lock_unpoisoned(&self.image_cache).trim_stale_idle();
        if evicted > 0 {
            poll_device_maintenance(&self.device);
        }
    }

    pub(crate) fn resolve_image_aux_bg(
        &self,
        img: &DecodedImage,
        desired_max_dim: u32,
    ) -> Arc<wgpu::BindGroup> {
        lock_unpoisoned(&self.image_cache).get_or_upload(
            (&self.device, &self.queue),
            &self.aux_bgl,
            self.mipmap_blitter(),
            img,
            desired_max_dim,
        )
    }

    pub(crate) fn resolve_external_aux_bg(
        &self,
        id: ExternalTextureId,
    ) -> Option<(Arc<wgpu::BindGroup>, [f32; 4])> {
        lock_unpoisoned(&self.external_textures).get(id)
    }
}

pub(crate) fn poll_device_maintenance(device: &wgpu::Device) {
    if device.poll(wgpu::PollType::Poll).is_err() {
        // Device lost or submission index invalidated; surface recovery handles the next frame.
    }
}

pub(crate) fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_resident_dual_atlas_releases_cpu_backing_after_upload() {
        let gpu = GpuContext::try_new().expect("wgpu adapter required");
        {
            let mut atlas = lock_unpoisoned(&gpu.atlas);
            assert_eq!(atlas.packer.active_mask_layers(), 1);
            assert_eq!(atlas.packer.allocated_cpu_bytes(), 0);
            atlas
                .packer
                .try_pack_glyph(9001, 4, 4, false, &[200_u8; 16])
                .expect("pack mask glyph");
            assert_eq!(atlas.packer.allocated_cpu_bytes(), 16);
            drop(atlas.sync_and_upload(gpu.device(), gpu.queue(), &gpu.atlas_bgl));
            assert_eq!(atlas.packer.allocated_cpu_bytes(), 0);
            assert_eq!(atlas.packer.active_mask_layers(), 1);

            atlas
                .packer
                .try_pack_glyph(9002, 4, 4, true, &[255_u8; 64])
                .expect("pack first color glyph");
            assert_eq!(atlas.packer.active_color_layers(), 1);
            drop(atlas.sync_and_upload(gpu.device(), gpu.queue(), &gpu.atlas_bgl));
            assert_eq!(atlas.packer.allocated_cpu_bytes(), 0);

            atlas
                .packer
                .try_pack_glyph(9003, 4, 4, true, &[180_u8; 64])
                .expect("pack second color glyph via pending tile");
            assert_eq!(atlas.packer.allocated_cpu_bytes(), 64);
            drop(atlas.sync_and_upload(gpu.device(), gpu.queue(), &gpu.atlas_bgl));
            assert_eq!(atlas.packer.allocated_cpu_bytes(), 0);
            assert_eq!(atlas.packer.active_color_layers(), 1);
        }
    }

    #[test]
    fn lean_shader_keeps_effects_shader_uninitialized_until_needed() {
        let gpu = GpuContext::try_new().expect("wgpu adapter required");
        assert!(gpu.effects_shader.get().is_none());
        let _pipes = gpu.pipelines_for(wgpu::TextureFormat::Rgba8Unorm);
        assert!(gpu.effects_shader.get().is_none());
        let _fx = gpu.effects_shader();
        assert!(gpu.effects_shader.get().is_some());
    }
}
