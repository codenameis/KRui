//! Swapchain `PresentMode` selection, surface configuration, and texture acquisition.

use krui_scene::GpuResourceLimits;
use krui_ui_types::FramePacingMode;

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

pub(super) fn build_surface_config(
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
    let gpu_max = adapter.limits().max_texture_dimension_2d.max(1);
    let max_dim = limits.max_viewport_dimension.max(1).min(gpu_max);
    Some(wgpu::SurfaceConfiguration {
        usage,
        format,
        color_space: wgpu::SurfaceColorSpace::Auto,
        width: width.clamp(1, max_dim),
        height: height.clamp(1, max_dim),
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

pub(super) enum AcquireOutcome {
    Ready(wgpu::SurfaceTexture),
    Suboptimal(wgpu::SurfaceTexture),
    RetryLater,
    Lost,
}

pub(super) fn acquire_surface_texture(
    surface: &wgpu::Surface<'static>,
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
) -> AcquireOutcome {
    match surface.get_current_texture() {
        wgpu::CurrentSurfaceTexture::Success(frame) => AcquireOutcome::Ready(frame),
        wgpu::CurrentSurfaceTexture::Suboptimal(frame) => AcquireOutcome::Suboptimal(frame),
        wgpu::CurrentSurfaceTexture::Lost => {
            surface.configure(device, config);
            AcquireOutcome::Lost
        }
        wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Validation => {
            surface.configure(device, config);
            match surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(frame) => AcquireOutcome::Ready(frame),
                wgpu::CurrentSurfaceTexture::Suboptimal(frame) => AcquireOutcome::Suboptimal(frame),
                wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                    AcquireOutcome::RetryLater
                }
                wgpu::CurrentSurfaceTexture::Outdated
                | wgpu::CurrentSurfaceTexture::Lost
                | wgpu::CurrentSurfaceTexture::Validation => AcquireOutcome::Lost,
            }
        }
        wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
            AcquireOutcome::RetryLater
        }
    }
}
