//! 3D Viewport toolbar and host camera registration vertical slice.

mod state;

use crate::features::runtime_bridge::{ShowcaseRuntimeBridge, Viewport3dHostHandles};
use crate::features::viewport_3d_stage::Viewport3dStageFeature;
use crate::orbit_camera::{
    DEFAULT_MODEL_SCALE, DEFAULT_ORBIT_DIST, DEFAULT_ORBIT_PITCH_DEG, DEFAULT_ORBIT_YAW_DEG,
};
use crate::services::{EngineMode3d, ShowcaseServices};
use krui::{batch, component, include_krui, try_use_service, Effect, Element, Scope, Signal};
use state::Viewport3dState;
use std::cell::Cell;
use std::rc::Rc;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/viewport_3d/view.krui";

/// 3D Viewport showcase page component registering host camera signals onto [`ShowcaseRuntimeBridge`].
#[component]
pub fn Viewport3dFeature() -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let bridge = try_use_service::<ShowcaseRuntimeBridge>().unwrap_or_default();

    let handles = create_host_handles();
    bridge.register_viewport3d_handles(handles);
    let bridge_clean = bridge.clone();
    Scope::current().on_cleanup(move || bridge_clean.clear_viewport3d_handles());

    let state = Viewport3dState::new(
        services.shell.clone(),
        handles.engine_mode,
        handles.auto_spin,
        handles.model_stats,
        handles.model_scale,
    );
    wire_reset_and_readout(handles, state.reset_seq);

    include_krui!("src/features/viewport_3d/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(Viewport3dState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_arg, expect_unit, overlay_methods};
    let h = create_host_handles();
    let st = Viewport3dState::new(
        services.shell.clone(),
        h.engine_mode,
        h.auto_spin,
        h.model_stats,
        h.model_scale,
    );
    overlay_methods(
        st,
        &[
            ("set_engine_mode", 1),
            ("toggle_auto_spin", 0),
            ("scale_down", 0),
            ("scale_up", 0),
            ("reset_camera", 0),
        ],
        |s, name, args| match name {
            "set_engine_mode" => Some(expect_arg::<EngineMode3d>(name, args).map(|m| {
                s.set_engine_mode(m);
                krui::Value::Unit
            })),
            "toggle_auto_spin" => Some(expect_unit(name, args).map(|()| {
                s.toggle_auto_spin();
                krui::Value::Unit
            })),
            "scale_down" => Some(expect_unit(name, args).map(|()| {
                s.scale_down();
                krui::Value::Unit
            })),
            "scale_up" => Some(expect_unit(name, args).map(|()| {
                s.scale_up();
                krui::Value::Unit
            })),
            "reset_camera" => Some(expect_unit(name, args).map(|()| {
                s.reset_camera();
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}

fn create_host_handles() -> Viewport3dHostHandles {
    let init_readout = format!(
        "Yaw {DEFAULT_ORBIT_YAW_DEG:.0}° · Pitch {DEFAULT_ORBIT_PITCH_DEG:.0}° · Zoom {DEFAULT_ORBIT_DIST:.2} · Scale {DEFAULT_MODEL_SCALE:.2}x (드래그 회전 / 휠 줌)"
    );
    Viewport3dHostHandles {
        engine_mode: Signal::new(EngineMode3d::RawWgpu),
        orbit_yaw: Signal::new(DEFAULT_ORBIT_YAW_DEG),
        orbit_pitch: Signal::new(DEFAULT_ORBIT_PITCH_DEG),
        orbit_dist: Signal::new(DEFAULT_ORBIT_DIST),
        model_scale: Signal::new(DEFAULT_MODEL_SCALE),
        auto_spin: Signal::new(true),
        dragging: Signal::new(false),
        model_stats: Signal::new(
            "Model: open_teapot.obj (Utah Teapot · 1,044v / 1,860 tris)".to_string(),
        ),
        ecs_telemetry: Signal::new(
            "Raw wgpu Direct (4x MSAA + Depth32Float) · GPU 대기 중".to_string(),
        ),
        camera_readout: Signal::new(init_readout),
    }
}

fn wire_reset_and_readout(h: Viewport3dHostHandles, reset_seq: Signal<u64>) {
    let first_reset = Rc::new(Cell::new(true));
    Effect::new(move || {
        let _seq = reset_seq.get();
        if first_reset.replace(false) {
            return;
        }
        batch(move || {
            h.orbit_yaw.set(DEFAULT_ORBIT_YAW_DEG);
            h.orbit_pitch.set(DEFAULT_ORBIT_PITCH_DEG);
            h.orbit_dist.set(DEFAULT_ORBIT_DIST);
            h.model_scale.set(DEFAULT_MODEL_SCALE);
        });
    });

    Effect::new(move || {
        let yaw = h.orbit_yaw.get();
        let pitch = h.orbit_pitch.get();
        let dist = h.orbit_dist.get();
        let scale = h.model_scale.get();
        h.camera_readout.set(format!(
            "Yaw {yaw:.0}° · Pitch {pitch:.0}° · Zoom {dist:.2} · Scale {scale:.2}x (드래그 회전 / 휠 줌)"
        ));
    });
}
