//! GPU-first adaptive rendering policy and on-demand asynchronous GPU escalation.

use crate::gpu_context::GpuContext;
use krui_core::{DrawPrimitive, GpuResourceLimits, PaintScene};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, OnceLock};

const SLOW_RASTER_THRESHOLD_US: u128 = 6_500;
const SLOW_RASTER_STREAK_TRIGGER: u8 = 2;

/// Startup/runtime backend mode resolved from `KRUI_BACKEND` (`gpu`/performance default, `hybrid`/balanced, or `cpu`/power-save).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HybridMode {
    /// Start on zero-overhead `tiny-skia` CPU and escalate lazily to `wgpu` on GPU triggers.
    Hybrid,
    /// Eagerly initialize `wgpu` at startup (`Performance > Balanced > Power-Save` default).
    #[default]
    ForceGpu,
    /// Stay on CPU (`tiny-skia`) without probing `wgpu`.
    ForceCpu,
}

const HYBRID_MODE_TOKENS: &[(&str, HybridMode)] = &[
    ("", HybridMode::ForceGpu),
    ("auto", HybridMode::ForceGpu),
    ("performance", HybridMode::ForceGpu),
    ("perf", HybridMode::ForceGpu),
    ("gpu", HybridMode::ForceGpu),
    ("wgpu", HybridMode::ForceGpu),
    ("hybrid", HybridMode::Hybrid),
    ("balanced", HybridMode::Hybrid),
    ("cpu", HybridMode::ForceCpu),
    ("power-save", HybridMode::ForceCpu),
    ("powersave", HybridMode::ForceCpu),
    ("eco", HybridMode::ForceCpu),
    ("skia", HybridMode::ForceCpu),
    ("tinyskia", HybridMode::ForceCpu),
    ("lite", HybridMode::ForceCpu),
    ("softbuffer", HybridMode::ForceCpu),
];

impl HybridMode {
    /// Resolves [`HybridMode`] from the `KRUI_BACKEND` environment variable (defaults to `ForceGpu`).
    #[must_use]
    pub fn from_env() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(raw) = std::env::var("KRUI_BACKEND") {
            return Self::parse_str(&raw);
        }
        Self::default()
    }

    #[must_use]
    pub(crate) fn parse_str(raw: &str) -> Self {
        let trimmed = raw.trim();
        HYBRID_MODE_TOKENS
            .iter()
            .find(|(tok, _)| trimmed.eq_ignore_ascii_case(tok))
            .map_or(Self::default(), |(_, mode)| *mode)
    }
}

/// Manages lazy synchronous or non-blocking background `GpuContext` escalation for `AdaptiveRenderer`.
pub(crate) struct HybridController {
    shared_gpu: OnceLock<Option<Arc<GpuContext>>>,
    pending_probe: Option<Receiver<Option<Arc<GpuContext>>>>,
    slow_raster_streak: u8,
    upgraded: bool,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) limits: GpuResourceLimits,
}

impl HybridController {
    pub(crate) fn new(width: u32, height: u32, limits: GpuResourceLimits) -> Self {
        Self {
            shared_gpu: OnceLock::new(),
            pending_probe: None,
            slow_raster_streak: 0,
            upgraded: false,
            width,
            height,
            limits,
        }
    }

    /// Returns `true` when `scene` uses effects best accelerated by `wgpu`.
    pub(crate) fn scene_requires_gpu(scene: &PaintScene) -> bool {
        scene.primitives.iter().any(|p| match p {
            DrawPrimitive::StyledBox {
                backdrop_blur_px,
                opacity,
                ..
            } => *backdrop_blur_px > 0.5 && *opacity > 0.0,
            DrawPrimitive::PushLayer {
                filter,
                perspective,
                ..
            } => filter.blur_px > 0.5 || perspective.is_some(),
            DrawPrimitive::Image { source, .. } => {
                matches!(source, krui_core::ImageSource::External { .. })
            }
            _ => false,
        })
    }

    /// Synchronously resolves and caches `Arc<GpuContext>` (used by explicit `gpu_context()` callers).
    pub(crate) fn ensure_gpu_sync(&self) -> Option<Arc<GpuContext>> {
        self.shared_gpu.get_or_init(GpuContext::try_new).clone()
    }

    /// Starts at most one background probe thread for `GpuContext::try_new`.
    pub(crate) fn trigger_async_probe(&mut self) {
        if self.upgraded || self.shared_gpu.get().is_some() || self.pending_probe.is_some() {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let spawned = std::thread::Builder::new()
            .name("krui-gpu-probe".to_string())
            .spawn(move || {
                let _ = tx.try_send(GpuContext::try_new());
            });
        if spawned.is_ok() {
            self.pending_probe = Some(rx);
        } else {
            let _ = self.shared_gpu.set(GpuContext::try_new());
        }
    }

    /// Records pure CPU rasterization time (`us`), triggering background escalation after sustained >6.5ms frames.
    pub(crate) fn record_cpu_raster_time(&mut self, elapsed_us: u128) {
        if elapsed_us > SLOW_RASTER_THRESHOLD_US {
            self.slow_raster_streak = self.slow_raster_streak.saturating_add(1);
            if self.slow_raster_streak >= SLOW_RASTER_STREAK_TRIGGER {
                self.trigger_async_probe();
            }
        } else {
            self.slow_raster_streak = 0;
        }
    }

    /// Polls any ready `Arc<GpuContext>` (either from `ensure_gpu_sync` or finished background probe) once.
    pub(crate) fn poll_ready_gpu_upgrade(&mut self) -> Option<Arc<GpuContext>> {
        if self.upgraded {
            return None;
        }
        if let Some(rx) = &self.pending_probe {
            match rx.try_recv() {
                Ok(res) => {
                    let _ = self.shared_gpu.set(res);
                    self.pending_probe = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    let _ = self.shared_gpu.set(None);
                    self.pending_probe = None;
                }
            }
        }
        let ctx = self.shared_gpu.get()?.as_ref()?.clone();
        self.upgraded = true;
        Some(ctx)
    }

    pub(crate) fn mark_upgraded(&mut self) {
        self.upgraded = true;
        self.pending_probe = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_layout::LayoutRect;
    use krui_style::{Color, CssFilterEffect};

    #[test]
    fn hybrid_mode_parses_backend_env_tokens() {
        assert_eq!(HybridMode::parse_str(""), HybridMode::ForceGpu);
        assert_eq!(HybridMode::parse_str("auto"), HybridMode::ForceGpu);
        assert_eq!(HybridMode::parse_str("performance"), HybridMode::ForceGpu);
        assert_eq!(HybridMode::parse_str("perf"), HybridMode::ForceGpu);
        assert_eq!(HybridMode::parse_str("gpu"), HybridMode::ForceGpu);
        assert_eq!(HybridMode::parse_str("wgpu"), HybridMode::ForceGpu);
        assert_eq!(HybridMode::parse_str("hybrid"), HybridMode::Hybrid);
        assert_eq!(HybridMode::parse_str("balanced"), HybridMode::Hybrid);
        assert_eq!(HybridMode::parse_str("cpu"), HybridMode::ForceCpu);
        assert_eq!(HybridMode::parse_str("power-save"), HybridMode::ForceCpu);
        assert_eq!(HybridMode::parse_str("powersave"), HybridMode::ForceCpu);
        assert_eq!(HybridMode::parse_str("eco"), HybridMode::ForceCpu);
        assert_eq!(HybridMode::parse_str("softbuffer"), HybridMode::ForceCpu);
    }

    #[test]
    fn scene_requires_gpu_only_for_blur_perspective_or_external_texture() {
        let plain = PaintScene::new(100, 100, Color::BLACK);
        assert!(!HybridController::scene_requires_gpu(&plain));

        let mut blur_scene = PaintScene::new(100, 100, Color::BLACK);
        blur_scene.primitives.push(DrawPrimitive::PushLayer {
            bounds: LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 50.0,
                height: 50.0,
            },
            clip: None,
            clip_radius: 0.0,
            clip_radii: [0.0; 4],
            local_clip: None,
            clip_path: None,
            perspective: None,
            opacity: 1.0,
            filter: CssFilterEffect {
                blur_px: 8.0,
                ..Default::default()
            },
        });
        assert!(HybridController::scene_requires_gpu(&blur_scene));
    }
}
