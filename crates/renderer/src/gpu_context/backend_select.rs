//! Single-backend selection, memory budget resolution, and `wgpu::Device` creation.

use krui_scene::{MemoryBudgetProfile, ResolvedMemoryBudget};

const GPU_PREF_TOKENS: &[(&str, wgpu::PowerPreference)] = &[
    ("high", wgpu::PowerPreference::HighPerformance),
    ("high-performance", wgpu::PowerPreference::HighPerformance),
    ("discrete", wgpu::PowerPreference::HighPerformance),
    ("low", wgpu::PowerPreference::LowPower),
    ("low-power", wgpu::PowerPreference::LowPower),
    ("integrated", wgpu::PowerPreference::LowPower),
];

const WGPU_BACKEND_TOKENS: &[(&str, wgpu::Backends)] = &[
    ("dx12", wgpu::Backends::DX12),
    ("vulkan", wgpu::Backends::VULKAN),
    ("vk", wgpu::Backends::VULKAN),
    ("metal", wgpu::Backends::METAL),
    ("mtl", wgpu::Backends::METAL),
    ("gl", wgpu::Backends::GL),
    ("opengl", wgpu::Backends::GL),
    ("gles", wgpu::Backends::GL),
    ("webgpu", wgpu::Backends::BROWSER_WEBGPU),
    ("browser", wgpu::Backends::BROWSER_WEBGPU),
];

/// Resolves the active [`wgpu::PowerPreference`] from `KRUI_GPU_PREFERENCE` (`high` / `low`),
/// falling back to `default` (`HighPerformance` for default desktop usage).
pub(crate) fn resolve_gpu_power_preference(
    default: wgpu::PowerPreference,
) -> wgpu::PowerPreference {
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(raw) = std::env::var("KRUI_GPU_PREFERENCE") {
        let trimmed = raw.trim();
        if let Some((_, pref)) = GPU_PREF_TOKENS
            .iter()
            .find(|(tok, _)| trimmed.eq_ignore_ascii_case(tok))
        {
            return *pref;
        }
    }
    default
}

/// Returns ordered single-backend bitflags (`wgpu::Backends`) filtered against compile-time
/// enabled `wgpu` backend features so initialization never probes multiple drivers simultaneously.
pub(super) fn candidate_single_backends() -> Vec<wgpu::Backends> {
    let enabled = wgpu::Instance::enabled_backend_features();
    if enabled.is_empty() {
        return Vec::new();
    }
    if let Some(explicit) = env_backend_override() {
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

fn env_backend_override() -> Option<wgpu::Backends> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(raw) = std::env::var("KRUI_WGPU_BACKEND") {
        let trimmed = raw.trim();
        return WGPU_BACKEND_TOKENS
            .iter()
            .find(|(tok, _)| trimmed.eq_ignore_ascii_case(tok))
            .map(|(_, backend)| *backend);
    }
    None
}

#[cfg(not(target_arch = "wasm32"))]
const LOW_MEMORY_ENV_VAR: &str = "KRUI_LOW_MEMORY";
#[cfg(not(target_arch = "wasm32"))]
const LOW_MEMORY_TRUTHY_TOKENS: &[&str] = &["1", "true", "yes", "on"];
#[cfg(not(target_arch = "wasm32"))]
const LOW_MEMORY_FALSY_TOKENS: &[&str] = &["0", "false", "no", "off"];

fn env_low_memory_override() -> Option<bool> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let val = std::env::var(LOW_MEMORY_ENV_VAR).ok()?;
        let trimmed = val.trim();
        if LOW_MEMORY_TRUTHY_TOKENS
            .iter()
            .any(|token| trimmed.eq_ignore_ascii_case(token))
        {
            return Some(true);
        }
        if LOW_MEMORY_FALSY_TOKENS
            .iter()
            .any(|token| trimmed.eq_ignore_ascii_case(token))
        {
            return Some(false);
        }
    }
    None
}

pub(super) fn resolve_adapter_budget(
    profile: MemoryBudgetProfile,
    adapter: Option<&wgpu::Adapter>,
) -> ResolvedMemoryBudget {
    let env_override = env_low_memory_override();
    let mut budget = profile.resolve_with_override(env_override);
    if matches!(profile, MemoryBudgetProfile::Auto) && env_override != Some(false) {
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
        for b in candidate_single_backends() {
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
