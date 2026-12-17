//! Shared `Arc<GpuContext>` owning the `wgpu::Instance`, `Adapter`, `Device`, `Queue`,
//! compiled shader pipelines, Dual-Kawase blur pipelines, and multi-page `DualGlyphAtlas`.

mod backend_select;

use crate::blur_pass::BlurPipelineShared;
use crate::dual_atlas::DualGlyphAtlas;
use crate::image_cache::{ExternalTextureRegistry, ImageGpuCache};
use crate::wgpu_pipeline::{
    compile_format_pipelines, create_atlas_bind_group_layout, create_aux_bind_group_layout,
    create_color_atlas_texture, create_dual_atlas_bind_group, create_dual_atlas_sampler,
    create_dummy_aux_bind_group, create_mask_atlas_texture, AtlasTextureViewSpec, FormatPipelines,
};
use backend_select::candidate_single_backends;
pub(crate) use backend_select::resolve_gpu_power_preference;
use krui_core::{DecodedImage, ExternalTextureId, MemoryBudgetProfile, ResolvedMemoryBudget};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

static GPU_INIT_LOCK: Mutex<()> = Mutex::new(());

pub(crate) struct SharedGpuAtlas {
    pub packer: DualGlyphAtlas,
    pub mask_tex: wgpu::Texture,
    pub mask_gpu_layers: u32,
    pub color_tex: wgpu::Texture,
    pub color_gpu_layers: u32,
    pub sampler: wgpu::Sampler,
    pub bind_group: Arc<wgpu::BindGroup>,
}

impl SharedGpuAtlas {
    pub(crate) fn sync_and_upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        atlas_bgl: &wgpu::BindGroupLayout,
    ) -> Arc<wgpu::BindGroup> {
        let need_mask = self.packer.active_mask_layers();
        let need_color = self.packer.active_color_layers();
        let mut rebuilt = false;
        if need_mask > self.mask_gpu_layers {
            self.mask_tex = create_mask_atlas_texture(device, need_mask);
            self.mask_gpu_layers = need_mask;
            self.packer.mark_allocated_layers_dirty(false);
            rebuilt = true;
        }
        if need_color > self.color_gpu_layers {
            self.color_tex = create_color_atlas_texture(device, need_color);
            self.color_gpu_layers = need_color;
            self.packer.mark_allocated_layers_dirty(true);
            rebuilt = true;
        }
        if rebuilt {
            self.bind_group = Arc::new(create_dual_atlas_bind_group(
                device,
                atlas_bgl,
                AtlasTextureViewSpec {
                    texture: &self.mask_tex,
                    layers: self.mask_gpu_layers,
                },
                AtlasTextureViewSpec {
                    texture: &self.color_tex,
                    layers: self.color_gpu_layers,
                },
                &self.sampler,
            ));
        }
        self.packer
            .upload_dirty_pages(queue, &self.mask_tex, &self.color_tex);
        Arc::clone(&self.bind_group)
    }
}

/// Shared GPU context (`Arc<GpuContext>`) reused across `WgpuRenderer`, `AdaptiveRenderer`,
/// and `WindowSurfacePresenter` so KRui never creates duplicate `wgpu::Instance`/`Device` pairs.
pub struct GpuContext {
    instance: Option<wgpu::Instance>,
    adapter: Option<wgpu::Adapter>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    shader: wgpu::ShaderModule,
    pipeline_layout: wgpu::PipelineLayout,
    pub(crate) atlas_bgl: wgpu::BindGroupLayout,
    budget: ResolvedMemoryBudget,
    pub(crate) aux_bgl: wgpu::BindGroupLayout,
    pub(crate) _dummy_aux_tex: wgpu::Texture,
    pub(crate) dummy_aux_bg: wgpu::BindGroup,
    pub(crate) blur_uniform_align: u32,
    blur: OnceLock<BlurPipelineShared>,
    pub(crate) atlas: Mutex<SharedGpuAtlas>,
    pub(crate) image_cache: Mutex<ImageGpuCache>,
    pub(crate) external_textures: Mutex<ExternalTextureRegistry>,
    format_pipelines: Mutex<HashMap<wgpu::TextureFormat, Arc<FormatPipelines>>>,
}

impl GpuContext {
    /// Probes the system for a `wgpu` adapter (defaulting to `PowerPreference::HighPerformance`,
    /// overridable via `KRUI_GPU_PREFERENCE`).
    pub fn try_new() -> Option<Arc<Self>> {
        Self::try_new_with_power_preference(resolve_gpu_power_preference(
            wgpu::PowerPreference::HighPerformance,
        ))
    }

    /// Probes the system for a `wgpu` adapter with an explicit [`wgpu::PowerPreference`].
    pub fn try_new_with_power_preference(
        power_preference: wgpu::PowerPreference,
    ) -> Option<Arc<Self>> {
        Self::try_new_with_memory_budget(power_preference, MemoryBudgetProfile::Auto)
    }

    /// Probes the system sequentially per single backend (`KRUI_WGPU_BACKEND` or OS order).
    pub fn try_new_with_memory_budget(
        power_preference: wgpu::PowerPreference,
        profile: MemoryBudgetProfile,
    ) -> Option<Arc<Self>> {
        let _guard = GPU_INIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let resolved_pref = resolve_gpu_power_preference(power_preference);
        for backend in candidate_single_backends() {
            if let Some(ctx) = Self::probe_headless_backends(backend, resolved_pref, profile) {
                return Some(ctx);
            }
        }
        None
    }

    fn probe_headless_backends(
        backends: wgpu::Backends,
        power_preference: wgpu::PowerPreference,
        profile: MemoryBudgetProfile,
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
        ))
    }

    /// Creates a `GpuContext` + `wgpu::Surface` guaranteed compatible with `window_target`.
    pub(crate) fn try_new_for_surface(
        window_target: impl Into<wgpu::SurfaceTarget<'static>>,
        power_preference: wgpu::PowerPreference,
    ) -> Option<(Arc<Self>, wgpu::Surface<'static>)> {
        let _guard = GPU_INIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let backend = candidate_single_backends().into_iter().next()?;
        let resolved_pref = resolve_gpu_power_preference(power_preference);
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
            MemoryBudgetProfile::Auto,
        );
        Some((ctx, surface))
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
        Self::build(None, None, device, queue, profile)
    }

    fn build(
        instance: Option<wgpu::Instance>,
        adapter: Option<wgpu::Adapter>,
        device: wgpu::Device,
        queue: wgpu::Queue,
        profile: MemoryBudgetProfile,
    ) -> Arc<Self> {
        let budget = resolve_adapter_budget(profile, adapter.as_ref());
        let atlas_bgl = create_atlas_bind_group_layout(&device);
        let aux_bgl = create_aux_bind_group_layout(&device);
        let mut packer = DualGlyphAtlas::with_layer_caps(
            budget.max_mask_atlas_layers,
            budget.max_color_atlas_layers,
        );
        let mask_gpu_layers = packer.active_mask_layers();
        let color_gpu_layers = packer.active_color_layers();
        let mask_tex = create_mask_atlas_texture(&device, mask_gpu_layers);
        let color_tex = create_color_atlas_texture(&device, color_gpu_layers);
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
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("KRui Phase4 SDF Uber-Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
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
            shader,
            pipeline_layout,
            atlas_bgl,
            budget,
            aux_bgl,
            _dummy_aux_tex: dummy_tex,
            dummy_aux_bg: dummy_bg,
            blur_uniform_align,
            blur: OnceLock::new(),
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

    pub(crate) fn shader(&self) -> &wgpu::ShaderModule {
        &self.shader
    }

    pub(crate) fn pipeline_layout(&self) -> &wgpu::PipelineLayout {
        &self.pipeline_layout
    }

    pub(crate) fn blur(&self) -> &BlurPipelineShared {
        self.blur
            .get_or_init(|| BlurPipelineShared::new(&self.device))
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
            &self.shader,
            &self.pipeline_layout,
            format,
        ));
        guard.insert(format, Arc::clone(&compiled));
        compiled
    }

    /// Registers an external host `wgpu::TextureView` for [`ExternalTextureId`] slots (`<img>`/`ExternalTexture`).
    pub fn register_external_texture(&self, id: ExternalTextureId, view: &wgpu::TextureView) {
        lock_unpoisoned(&self.external_textures).register(&self.device, &self.aux_bgl, id, view);
    }

    /// Removes a previously registered [`ExternalTextureId`] binding.
    pub fn unregister_external_texture(&self, id: ExternalTextureId) {
        lock_unpoisoned(&self.external_textures).unregister(id);
    }

    pub(crate) fn resolve_image_aux_bg(&self, img: &DecodedImage) -> Arc<wgpu::BindGroup> {
        lock_unpoisoned(&self.image_cache).get_or_upload(
            &self.device,
            &self.queue,
            &self.aux_bgl,
            img,
        )
    }

    pub(crate) fn resolve_external_aux_bg(
        &self,
        id: ExternalTextureId,
    ) -> Option<Arc<wgpu::BindGroup>> {
        lock_unpoisoned(&self.external_textures).get(id)
    }
}

pub(crate) fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn resolve_adapter_budget(
    profile: MemoryBudgetProfile,
    adapter: Option<&wgpu::Adapter>,
) -> ResolvedMemoryBudget {
    let mut budget = profile.resolve();
    if matches!(profile, MemoryBudgetProfile::Auto)
        && MemoryBudgetProfile::env_override() != Some(false)
    {
        if let Some(ad) = adapter {
            let info = ad.get_info();
            let limits = ad.limits();
            if matches!(info.device_type, wgpu::DeviceType::Cpu)
                || limits.max_texture_array_layers < 8
            {
                budget = ResolvedMemoryBudget::LOW_MEMORY;
            }
        }
    }
    budget
}

fn request_adapter_device(adapter: &wgpu::Adapter) -> Option<(wgpu::Device, wgpu::Queue)> {
    let required_limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("KRui Shared wgpu Device"),
        required_features: wgpu::Features::empty(),
        required_limits,
        memory_hints: wgpu::MemoryHints::Manual {
            suballocated_device_memory_block_size: (2 * 1024 * 1024)..(4 * 1024 * 1024),
        },
        ..Default::default()
    }))
    .ok()
}
