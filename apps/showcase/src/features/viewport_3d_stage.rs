//! 3D Viewport GPU stage + orbit hit surface sub-slice.

mod state;

use crate::features::runtime_bridge::ShowcaseRuntimeBridge;
use crate::orbit_camera::{
    build_orbit_handlers, build_orbit_pinch_handler, DEFAULT_ORBIT_DIST, DEFAULT_ORBIT_PITCH_DEG,
    DEFAULT_ORBIT_YAW_DEG,
};
use krui::{component, include_krui, krui, try_use_service, Element, Signal};
use state::Viewport3dStageState;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/viewport_3d_stage/view.krui";

/// GPU 3D slot stage + camera/ECS telemetry strip component.
#[component]
pub fn Viewport3dStageFeature() -> Element {
    let bridge = try_use_service::<ShowcaseRuntimeBridge>().unwrap_or_default();
    let state = match bridge.viewport3d_handles() {
        Some(h) => Viewport3dStageState {
            camera_readout: h.camera_readout,
            ecs_telemetry: h.ecs_telemetry,
        },
        None => Viewport3dStageState::default(),
    };
    include_krui!("src/features/viewport_3d_stage/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(Viewport3dStageState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry() -> krui::RegistryRef {
    std::rc::Rc::new(Viewport3dStageState::default())
}

#[component]
fn Viewport3dHitSurface() -> Element {
    let bridge = try_use_service::<ShowcaseRuntimeBridge>().unwrap_or_default();
    let (yaw, pitch, dist, dragging) = bridge.viewport3d_handles().map_or_else(
        || {
            (
                Signal::new(DEFAULT_ORBIT_YAW_DEG),
                Signal::new(DEFAULT_ORBIT_PITCH_DEG),
                Signal::new(DEFAULT_ORBIT_DIST),
                Signal::new(false),
            )
        },
        |h| (h.orbit_yaw, h.orbit_pitch, h.orbit_dist, h.dragging),
    );
    let (on_down, on_move, on_up, on_wheel) = build_orbit_handlers(yaw, pitch, dist, dragging);
    let on_pinch = build_orbit_pinch_handler(yaw, pitch, dist, dragging);
    krui! {
        <div
            id="dev-3d-viewport-hit"
            class="dev-3d-hit"
            onpointerdown={on_down}
            onpointermove={on_move}
            onpointerup={on_up}
            onwheel={on_wheel}
            onpinch={on_pinch}
        ></div>
    }
}
