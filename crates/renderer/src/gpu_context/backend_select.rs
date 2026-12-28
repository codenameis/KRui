//! Single-backend selection, memory budget resolution, and `wgpu::Device` creation.

use krui_scene::{GpuApiBackend, GpuPowerPreference, MemoryBudgetProfile, ResolvedMemoryBudget};

/// Converts a pure [`GpuPowerPreference`] into `wgpu::PowerPreference`.
pub(crate) const fn to_wgpu_power_preference(pref: GpuPowerPreference) -> wgpu::PowerPreference {
    match pref {
        GpuPowerPreference::HighPerformance => wgpu::PowerPreference::HighPerformance,
        GpuPowerPreference::LowPower => wgpu::PowerPreference::LowPower,
        GpuPowerPreference::None => wgpu::PowerPreference::None,
    }
}

/// Converts an explicit [`GpuApiBackend`] override into `wgpu::Backends`.
pub(crate) const fn to_wgpu_backends_override(api: GpuApiBackend) -> Option<wgpu::Backends> {
    match api {
        GpuApiBackend::Auto => None,
        GpuApiBackend::Vulkan => Some(wgpu::Backends::VULKAN),
        GpuApiBackend::Dx12 => Some(wgpu::Backends::DX12),
        GpuApiBackend::Metal => Some(wgpu::Backends::METAL),
        GpuApiBackend::Gl => Some(wgpu::Backends::GL),
        GpuApiBackend::BrowserWebGpu => Some(wgpu::Backends::BROWSER_WEBGPU),
    }
}

/// Returns ordered single-backend bitflags (`wgpu::Backends`) filtered against compile-time
/// enabled `wgpu` backend features so initialization never probes multiple drivers simultaneously.
pub(super) fn candidate_single_backends(api_backend: GpuApiBackend) -> Vec<wgpu::Backends> {
    let enabled = wgpu::Instance::enabled_backend_features();
    if enabled.is_empty() {
        return Vec::new();
    }
    if let Some(explicit) = to_wgpu_backends_override(api_backend) {
        let filtered = explicit.intersection(enabled);
        return if filtered.is_empty() {
            Vec::new()
        } else {
            vec![filtered]
        };
    }
    os_default_backend_order()
        .iter()
        .copied()
        .filter(|b| enabled.contains(*b))
        .collect()
}

fn os_default_backend_order() -> &'static [wgpu::Backends] {
    #[cfg(target_os = "windows")]
    {
        &[wgpu::Backends::VULKAN, wgpu::Backends::DX12]
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        &[wgpu::Backends::METAL]
    }
    #[cfg(target_arch = "wasm32")]
    {
        &[wgpu::Backends::BROWSER_WEBGPU, wgpu::Backends::GL]
    }
    #[cfg(all(
        not(target_os = "windows"),
        not(target_os = "macos"),
        not(target_os = "ios"),
        not(target_arch = "wasm32")
    ))]
    {
        &[wgpu::Backends::VULKAN, wgpu::Backends::GL]
    }
}

pub(super) fn resolve_adapter_budget(
    profile: MemoryBudgetProfile,
    adapter: Option<&wgpu::Adapter>,
) -> ResolvedMemoryBudget {
    let mut budget = profile.resolve_with_override(None);
    if matches!(profile, MemoryBudgetProfile::Auto) {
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

const MAX_NON_SAMPLER_BINDINGS_CAP: u32 = 16_384;

fn build_required_limits(adapter_limits: wgpu::Limits) -> wgpu::Limits {
    // [Perf Why]: wgpu-hal DX12 pre-commits max_non_sampler_bindings * 32B upfront;
    // clamping downlevel_defaults's 1_000_000 (~32 MB) to 16_384 (512 KB) saves ~31.5 MB.
    let mut required = wgpu::Limits::downlevel_defaults().using_resolution(adapter_limits.clone());
    required.max_non_sampler_bindings = adapter_limits
        .max_non_sampler_bindings
        .min(MAX_NON_SAMPLER_BINDINGS_CAP);
    required
}

pub(super) fn request_adapter_device(
    adapter: &wgpu::Adapter,
) -> Option<(wgpu::Device, wgpu::Queue)> {
    let required_limits = build_required_limits(adapter.limits());
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("KRui Shared wgpu Device"),
        required_features: wgpu::Features::empty(),
        required_limits,
        memory_hints: wgpu::MemoryHints::Manual {
            suballocated_device_memory_block_size: (4 * 1024 * 1024)..(4 * 1024 * 1024),
        },
        ..Default::default()
    }))
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_backends_are_single_bits_within_enabled_features() {
        let enabled = wgpu::Instance::enabled_backend_features();
        for b in candidate_single_backends(GpuApiBackend::Auto) {
            assert!(enabled.contains(b));
            assert_eq!(b.bits().count_ones(), 1);
        }
    }

    #[test]
    fn required_limits_clamps_non_sampler_bindings_cap() {
        let high = wgpu::Limits {
            max_non_sampler_bindings: 1_000_000,
            ..wgpu::Limits::downlevel_defaults()
        };
        assert_eq!(
            build_required_limits(high).max_non_sampler_bindings,
            MAX_NON_SAMPLER_BINDINGS_CAP
        );
        let low = wgpu::Limits {
            max_non_sampler_bindings: 4_096,
            ..wgpu::Limits::downlevel_defaults()
        };
        assert_eq!(build_required_limits(low).max_non_sampler_bindings, 4_096);
    }
}
