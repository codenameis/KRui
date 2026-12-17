//! Slim `#[state_holder]` for the 3D Viewport stage telemetry readout lines.

use crate::orbit_camera::{
    DEFAULT_MODEL_SCALE, DEFAULT_ORBIT_DIST, DEFAULT_ORBIT_PITCH_DEG, DEFAULT_ORBIT_YAW_DEG,
};
use krui::{state_holder, Signal};

#[state_holder]
pub struct Viewport3dStageState {
    pub camera_readout: Signal<String>,
    pub ecs_telemetry: Signal<String>,
}

impl Default for Viewport3dStageState {
    fn default() -> Self {
        Self {
            camera_readout: Signal::new(format!(
                "Yaw {DEFAULT_ORBIT_YAW_DEG:.0}° · Pitch {DEFAULT_ORBIT_PITCH_DEG:.0}° · Zoom {DEFAULT_ORBIT_DIST:.2} · Scale {DEFAULT_MODEL_SCALE:.2}x (드래그 회전 / 휠 줌)"
            )),
            ecs_telemetry: Signal::new(
                "Raw wgpu Direct (4x MSAA + Depth32Float) · GPU 대기 중".to_string(),
            ),
        }
    }
}
