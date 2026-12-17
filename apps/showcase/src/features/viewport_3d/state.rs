//! Slim `#[state_holder]` for the 3D Viewport backend mode and scale toolbar.

use crate::orbit_camera::DEFAULT_MODEL_SCALE;
use crate::services::{EngineMode3d, ShowcaseShellService};
use krui::{state_holder, Signal};
use std::sync::Arc;

const MIN_MODEL_SCALE: f32 = 0.5;
const MAX_MODEL_SCALE: f32 = 2.0;
const MODEL_SCALE_STEP: f32 = 0.1;

#[state_holder]
pub struct Viewport3dState {
    pub engine_mode: Signal<EngineMode3d>,
    pub auto_spin: Signal<bool>,
    pub model_stats: Signal<String>,
    pub model_scale: Signal<f32>,
    pub reset_seq: Signal<u64>,
    service: Arc<dyn ShowcaseShellService>,
}

impl Viewport3dState {
    /// Creates [`Viewport3dState`] bound to shared host camera signals.
    pub fn new(
        service: Arc<dyn ShowcaseShellService>,
        engine_mode: Signal<EngineMode3d>,
        auto_spin: Signal<bool>,
        model_stats: Signal<String>,
        model_scale: Signal<f32>,
    ) -> Self {
        Self {
            engine_mode,
            auto_spin,
            model_stats,
            model_scale,
            reset_seq: Signal::new(0),
            service,
        }
    }

    /// Switches active 3D viewport engine (`Raw wgpu` vs `Bevy 0.15 ECS`).
    pub fn set_engine_mode(&self, mode: EngineMode3d) {
        self.engine_mode.set(mode);
        let label = match mode {
            EngineMode3d::RawWgpu => "Raw wgpu Direct (4x MSAA)",
            EngineMode3d::BevyEcs => "Bevy 0.15 ECS (krui-bevy)",
        };
        self.service
            .publish_status(format!("3D 엔진 모드 전환: {label}"));
    }

    /// Toggles automatic turntable rotation.
    pub fn toggle_auto_spin(&self) {
        self.auto_spin.update(|v| *v = !*v);
    }

    /// Decreases uniform model scale by `MODEL_SCALE_STEP`.
    pub fn scale_down(&self) {
        self.model_scale
            .update(|s| *s = (*s - MODEL_SCALE_STEP).clamp(MIN_MODEL_SCALE, MAX_MODEL_SCALE));
    }

    /// Increases uniform model scale by `MODEL_SCALE_STEP`.
    pub fn scale_up(&self) {
        self.model_scale
            .update(|s| *s = (*s + MODEL_SCALE_STEP).clamp(MIN_MODEL_SCALE, MAX_MODEL_SCALE));
    }

    /// Resets orbit yaw/pitch/distance and model scale via host effect signal.
    pub fn reset_camera(&self) {
        self.model_scale.set(DEFAULT_MODEL_SCALE);
        self.reset_seq.update(|n| *n += 1);
        self.service
            .publish_status("3D 카메라 시점 초기화".to_string());
    }
}
