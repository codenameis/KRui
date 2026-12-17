//! Desktop `wgpu` 4× MSAA viewport/chart orchestration helpers for `GalleryWindowHooks`.

use super::charts3d_wgpu::Charts3dWgpuHost;
use super::features::ShowcaseRuntimeBridge;
use super::services::{ChartDemoTab, ShowcasePage, ShowcaseServices};
use super::viewport3d::{Gallery3dHost, Viewport3dFrameInput};
use super::ShowcaseFrameDriver;
use krui::EngineSession;

const TEST_FRAME_DT_SECS: f32 = 1.0 / 120.0;
const ORBIT_VERIFY_FRAMES: usize = 60;
const MIN_EXPECTED_YAW_DELTA_DEG: f32 = 1.0;

fn active_viewport_mode(
    services: &ShowcaseServices,
    bridge: &ShowcaseRuntimeBridge,
) -> Option<i32> {
    if services.shell.page() != ShowcasePage::Viewport3d {
        return None;
    }
    bridge.viewport_engine_mode().map(|m| m.as_code())
}

/// Lazily initializes and advances the `3D` page `Raw wgpu` / `Bevy` viewport.
pub(crate) fn tick_studio_3d_viewport(
    slot: &mut Option<Gallery3dHost>,
    last_mode: &mut Option<i32>,
    session: &mut EngineSession,
    services: &ShowcaseServices,
    bridge: &ShowcaseRuntimeBridge,
) -> bool {
    let Some(mode) = active_viewport_mode(services, bridge) else {
        *slot = None;
        *last_mode = None;
        return false;
    };
    let Some(vp_node) = session.tree.find_by_id("dev-3d-viewport-slot") else {
        return false;
    };
    if slot.is_none() {
        if let Some(gpu) = session.ensure_gpu_context() {
            *slot = Some(Gallery3dHost::new(gpu));
        }
    }
    let mut redraw = false;
    if let Some(host) = slot.as_mut() {
        if host.ensure_bound(&mut session.tree, vp_node, mode) || *last_mode != Some(mode) {
            *last_mode = Some(mode);
            let summary = host.mode_summary(mode);
            let b = bridge.clone();
            session.reactive_session.clone().enter(|| {
                if let Some(h) = b.viewport3d_handles() {
                    if h.ecs_telemetry.is_alive() {
                        h.ecs_telemetry.set(summary);
                    }
                }
            });
            redraw = true;
        }
    }
    redraw
}

/// Renders the `3D` page viewport immediately before window presentation.
pub(crate) fn render_studio_3d_before_present(
    slot: &mut Option<Gallery3dHost>,
    session: &mut EngineSession,
    services: &ShowcaseServices,
    bridge: &ShowcaseRuntimeBridge,
) {
    let Some(mode) = active_viewport_mode(services, bridge) else {
        return;
    };
    let Some(vp_node) = session.tree.find_by_id("dev-3d-viewport-slot") else {
        return;
    };
    let Some(host) = slot.as_mut() else {
        return;
    };
    let _ = host.sync_and_render(
        &mut session.tree,
        vp_node,
        session.scale_factor as f32,
        Viewport3dFrameInput {
            engine_mode: mode,
            yaw_deg: bridge.viewport_yaw_deg(),
            pitch_deg: bridge.viewport_pitch_deg(),
            distance: bridge.viewport_dist(),
            model_scale: bridge.viewport_model_scale(),
        },
    );
}

/// Lazily mounts `CHARTS_3D_TEX_ID` when the 3D Charts demo is active on the `Chart` page.
pub(crate) fn sync_charts3d_slot(
    slot: &mut Option<Charts3dWgpuHost>,
    session: &mut EngineSession,
    services: &ShowcaseServices,
    bridge: &ShowcaseRuntimeBridge,
) -> bool {
    if services.shell.page() != ShowcasePage::Charts
        || services.shell.active_chart_tab() != ChartDemoTab::Charts3d
        || bridge.chart3d_controller().is_none()
    {
        *slot = None;
        return false;
    }
    if let Some(slot_node) = session.tree.find_by_id("charts-3d-gpu-slot") {
        if slot.is_none() {
            if let Some(gpu) = session.ensure_gpu_context() {
                *slot = Some(Charts3dWgpuHost::new(gpu));
            }
        }
        if let Some(host) = slot.as_mut() {
            return host.ensure_bound(&mut session.tree, slot_node);
        }
    }
    false
}

/// Renders hardware 4× MSAA 3D chart once right before desktop present when visible.
pub(crate) fn render_charts3d_before_present(
    slot: &mut Option<Charts3dWgpuHost>,
    session: &mut EngineSession,
    services: &ShowcaseServices,
    bridge: &ShowcaseRuntimeBridge,
) {
    if services.shell.page() != ShowcasePage::Charts
        || services.shell.active_chart_tab() != ChartDemoTab::Charts3d
    {
        return;
    }
    let Some(ctrl) = bridge.chart3d_controller() else {
        return;
    };
    if slot.is_none() {
        if let Some(gpu) = session.ensure_gpu_context() {
            *slot = Some(Charts3dWgpuHost::new(gpu));
        }
    }
    let Some(host) = slot.as_mut() else {
        return;
    };
    let Some(slot_node) = session.tree.find_by_id("charts-3d-gpu-slot") else {
        return;
    };
    host.sync_and_render(
        &mut session.tree,
        slot_node,
        session.scale_factor as f32,
        &ctrl,
    );
}

fn step_orbit_verification_frames(session: &mut EngineSession, driver: &ShowcaseFrameDriver) {
    for _ in 0..ORBIT_VERIFY_FRAMES {
        let ticked = session
            .reactive_session
            .clone()
            .enter(|| driver.tick(TEST_FRAME_DT_SECS));
        assert!(
            ticked,
            "ShowcaseFrameDriver::tick must advance active 3D chart frame"
        );
        let _ = super::step_showcase_frame(session, TEST_FRAME_DT_SECS);
    }
}

/// Verifies 60 frames of simultaneous 3D Live Wave + Auto Orbit incur 0 layout passes via `#[on_frame]`.
pub(crate) fn verify_3d_live_orbit_zero_relayout(
    session: &mut EngineSession,
    services: &ShowcaseServices,
    bridge: &ShowcaseRuntimeBridge,
    driver: &ShowcaseFrameDriver,
) -> Result<(), String> {
    services.shell.select_page(ShowcasePage::Charts);
    services.shell.select_chart_tab(ChartDemoTab::Charts3d);
    let _ = super::step_showcase_frame(session, TEST_FRAME_DT_SECS);

    let ctrl_opt = bridge.chart3d_controller();
    assert!(
        ctrl_opt.is_some(),
        "Chart3dControl must register controller on ShowcaseRuntimeBridge"
    );
    let Some(ctrl) = ctrl_opt else {
        return Ok(());
    };
    if !ctrl.auto_orbit.get_untracked() {
        super::dom_probe::click_id(session, "chart3d-auto-orbit")?;
    }
    if !ctrl.live_wave.get_untracked() {
        super::dom_probe::click_id(session, "chart3d-live-wave")?;
    }

    let yaw_0 = ctrl.camera.get_untracked().yaw_deg;
    let rev_0 = ctrl.scene_revision.get_untracked();
    let relayout_0 = session.tree.relayout_passes();
    step_orbit_verification_frames(session, driver);
    assert_eq!(
        session.tree.relayout_passes() - relayout_0,
        0,
        "3D Live Wave + Auto Orbit 60프레임 동안 Taffy relayout은 0회여야 합니다"
    );
    let yaw_1 = ctrl.camera.get_untracked().yaw_deg;
    let rev_1 = ctrl.scene_revision.get_untracked();
    assert!(
        (yaw_1 - yaw_0).abs() > MIN_EXPECTED_YAW_DELTA_DEG,
        "3D Auto Orbit가 회전해야 합니다"
    );
    assert!(
        rev_1 >= rev_0 + ORBIT_VERIFY_FRAMES as u64,
        "Live Wave 데이터 revision이 갱신되어야 합니다"
    );
    if ctrl.auto_orbit.get_untracked() {
        super::dom_probe::click_id(session, "chart3d-auto-orbit")?;
    }
    if ctrl.live_wave.get_untracked() {
        super::dom_probe::click_id(session, "chart3d-live-wave")?;
    }
    services.shell.select_page(ShowcasePage::Components);
    let _ = super::step_showcase_frame(session, TEST_FRAME_DT_SECS);
    Ok(())
}
