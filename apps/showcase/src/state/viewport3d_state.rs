//! Pure 3D viewport state holder (`Raw wgpu Direct` vs `Bevy 0.15 ECS` + camera parameters).
//! Drag/wheel coordinate math and turntable angle integration live in `orbit_camera.rs`.

#[path = "../orbit_camera.rs"]
pub(crate) mod orbit_camera;

use super::app_state::{EngineMode3d, ShowcaseAppState};
use krui::*;
use orbit_camera::{
    build_orbit_handlers, DEFAULT_MODEL_SCALE, DEFAULT_ORBIT_DIST, DEFAULT_ORBIT_PITCH_DEG,
    DEFAULT_ORBIT_YAW_DEG,
};

const MIN_MODEL_SCALE: f32 = 0.5;
const MAX_MODEL_SCALE: f32 = 2.0;
const MODEL_SCALE_STEP: f32 = 0.1;

/// Track 1 state holder powering the showcase `3D` viewport page.
#[state_holder]
#[derive(Clone)]
pub struct Viewport3dState {
    /// Active 3D rendering backend (`RawWgpu` | `BevyEcs`).
    pub engine_mode: Signal<EngineMode3d>,
    /// Orbit yaw angle in degrees.
    pub orbit_yaw: Signal<f32>,
    /// Orbit pitch angle in degrees.
    pub orbit_pitch: Signal<f32>,
    /// Camera distance from model center.
    pub orbit_dist: Signal<f32>,
    /// Uniform model scale factor.
    pub model_scale: Signal<f32>,
    /// Continuous turntable auto-spin flag.
    pub auto_spin: Signal<bool>,
    /// Loaded mesh statistics banner.
    pub model_stats: Signal<String>,
    /// Live engine / Bevy ECS telemetry readout.
    pub ecs_telemetry: Signal<String>,
    /// Formatted orbit camera readout string.
    pub camera_readout: Computed<String>,
    /// Pointer drag orbit handlers + scroll wheel zoom handler.
    pub on_3d_down: PointerHandler,
    pub on_3d_move: PointerHandler,
    pub on_3d_up: PointerHandler,
    pub on_3d_wheel: WheelHandler,
    dragging_flag: Signal<bool>,
}

impl FromAppState<ShowcaseAppState> for Viewport3dState {
    fn from_app_state(_app: &ShowcaseAppState) -> Self {
        let engine_mode = Signal::new(EngineMode3d::RawWgpu);
        let orbit_yaw = Signal::new(DEFAULT_ORBIT_YAW_DEG);
        let orbit_pitch = Signal::new(DEFAULT_ORBIT_PITCH_DEG);
        let orbit_dist = Signal::new(DEFAULT_ORBIT_DIST);
        let model_scale = Signal::new(DEFAULT_MODEL_SCALE);
        let dragging_flag = Signal::new(false);

        let camera_readout = Computed::new(move || {
            format!(
                "Yaw {:.0}° · Pitch {:.0}° · Zoom {:.2} · Scale {:.2}x (드래그 회전 / 휠 줌)",
                orbit_yaw.get(),
                orbit_pitch.get(),
                orbit_dist.get(),
                model_scale.get()
            )
        });
        let (on_3d_down, on_3d_move, on_3d_up, on_3d_wheel) =
            build_orbit_handlers(orbit_yaw, orbit_pitch, orbit_dist, dragging_flag);

        Self {
            engine_mode,
            orbit_yaw,
            orbit_pitch,
            orbit_dist,
            model_scale,
            auto_spin: Signal::new(true),
            model_stats: Signal::new(
                "Model: open_teapot.obj (Utah Teapot · 1,044v / 1,860 tris)".to_string(),
            ),
            ecs_telemetry: Signal::new(
                "Raw wgpu Direct (4x MSAA + Depth32Float) · GPU 대기 중".to_string(),
            ),
            camera_readout,
            on_3d_down,
            on_3d_move,
            on_3d_up,
            on_3d_wheel,
            dragging_flag,
        }
    }
}

#[state_holder]
impl Viewport3dState {
    /// Selects active 3D rendering backend (`RawWgpu` | `BevyEcs`).
    pub fn set_engine_mode(&self, mode: EngineMode3d) {
        self.engine_mode.set(mode);
    }

    /// Toggles automatic turntable rotation.
    pub fn toggle_auto_spin(&self) {
        self.auto_spin.update(|v| *v = !*v);
    }

    /// Resets 3D orbit angles, zoom distance, and model scale to defaults.
    pub fn reset_camera(&self) {
        let this = self.clone();
        batch(move || {
            this.orbit_yaw.set(DEFAULT_ORBIT_YAW_DEG);
            this.orbit_pitch.set(DEFAULT_ORBIT_PITCH_DEG);
            this.orbit_dist.set(DEFAULT_ORBIT_DIST);
            this.model_scale.set(DEFAULT_MODEL_SCALE);
        });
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
}

impl Viewport3dState {
    /// Returns numeric backend code (`0` = Raw wgpu, `1` = Bevy ECS) for `Gallery3dHost`.
    #[must_use]
    pub fn engine_mode_code(&self) -> i32 {
        self.engine_mode.get_untracked().as_code()
    }

    /// Returns `true` while auto-spin is enabled and not paused by pointer drag.
    #[must_use]
    pub fn is_auto_spinning(&self) -> bool {
        self.auto_spin.get_untracked() && !self.dragging_flag.get_untracked()
    }
}
