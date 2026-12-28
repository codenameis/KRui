//! GPU-first adaptive rendering policy and on-demand asynchronous GPU escalation.

use crate::gpu_context::GpuContext;
use krui_scene::{DrawPrimitive, GpuResourceLimits, PaintScene, RendererRuntimeConfig};
use std::sync::{Arc, Condvar, Mutex};

const SLOW_RASTER_THRESHOLD_US: u128 = 6_500;
const SLOW_RASTER_STREAK_TRIGGER: u8 = 2;

enum ProbeState {
    Idle,
    Running,
    Done(Option<Arc<GpuContext>>),
}

struct SharedProbeSlot {
    state: Mutex<ProbeState>,
    done: Condvar,
}

impl SharedProbeSlot {
    fn new() -> Self {
        Self {
            state: Mutex::new(ProbeState::Idle),
            done: Condvar::new(),
        }
    }

    fn ready(&self) -> Option<Arc<GpuContext>> {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match &*guard {
            ProbeState::Done(ctx) => ctx.clone(),
            ProbeState::Idle | ProbeState::Running => None,
        }
    }

    fn finish(&self, result: Option<Arc<GpuContext>>) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = ProbeState::Done(result);
        self.done.notify_all();
    }
}

struct ProbeFinishGuard(Option<Arc<SharedProbeSlot>>);

impl ProbeFinishGuard {
    fn complete(mut self, result: Option<Arc<GpuContext>>) {
        if let Some(slot) = self.0.take() {
            slot.finish(result);
        }
    }
}

impl Drop for ProbeFinishGuard {
    fn drop(&mut self) {
        if let Some(slot) = self.0.take() {
            slot.finish(None);
        }
    }
}

/// Manages lazy synchronous or non-blocking background `GpuContext` escalation for `AdaptiveRenderer`.
pub(crate) struct HybridController {
    probe: Arc<SharedProbeSlot>,
    slow_raster_streak: u8,
    upgraded: bool,
    config: RendererRuntimeConfig,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) limits: GpuResourceLimits,
}

impl HybridController {
    pub(crate) fn new_with_config(
        width: u32,
        height: u32,
        limits: GpuResourceLimits,
        config: RendererRuntimeConfig,
    ) -> Self {
        Self {
            probe: Arc::new(SharedProbeSlot::new()),
            slow_raster_streak: 0,
            upgraded: false,
            config,
            width,
            height,
            limits,
        }
    }

    /// Pure non-blocking read of an already-completed `GpuContext` probe.
    pub(crate) fn ready_gpu(&self) -> Option<Arc<GpuContext>> {
        self.probe.ready()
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
                matches!(source, krui_ui_types::ImageSource::External { .. })
            }
            DrawPrimitive::TextGlyphs { .. }
            | DrawPrimitive::CanvasBatch { .. }
            | DrawPrimitive::PopLayer => false,
        })
    }

    /// Synchronously resolves and caches `Arc<GpuContext>`, coordinating with any active probe thread.
    pub(crate) fn ensure_gpu_sync(&self) -> Option<Arc<GpuContext>> {
        let should_run = {
            let mut guard = self
                .probe
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match &*guard {
                ProbeState::Done(ctx) => return ctx.clone(),
                ProbeState::Idle => {
                    *guard = ProbeState::Running;
                    true
                }
                ProbeState::Running => false,
            }
        };
        if should_run {
            let guard = ProbeFinishGuard(Some(Arc::clone(&self.probe)));
            let res = GpuContext::try_new_with_config(self.config);
            guard.complete(res.clone());
            return res;
        }
        let mut guard = self
            .probe
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            match &*guard {
                ProbeState::Done(ctx) => return ctx.clone(),
                ProbeState::Idle | ProbeState::Running => {
                    guard = self
                        .probe
                        .done
                        .wait(guard)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            }
        }
    }

    /// Starts at most one background probe thread for `GpuContext::try_new`.
    pub(crate) fn trigger_async_probe(&mut self) {
        if self.upgraded {
            return;
        }
        {
            let mut guard = self
                .probe
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !matches!(*guard, ProbeState::Idle) {
                return;
            }
            *guard = ProbeState::Running;
        }
        let slot = Arc::clone(&self.probe);
        let cfg = self.config;
        let spawned = std::thread::Builder::new()
            .name("krui-gpu-probe".to_string())
            .spawn(move || {
                let guard = ProbeFinishGuard(Some(slot));
                guard.complete(GpuContext::try_new_with_config(cfg));
            });
        if spawned.is_err() {
            let guard = ProbeFinishGuard(Some(Arc::clone(&self.probe)));
            guard.complete(GpuContext::try_new_with_config(cfg));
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
        let ctx = self.probe.ready()?;
        self.upgraded = true;
        Some(ctx)
    }

    pub(crate) fn mark_upgraded(&mut self) {
        self.upgraded = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_style::LayoutRect;
    use krui_style::{Color, CssFilterEffect};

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
