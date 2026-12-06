//! Desktop `wgpu` 4× MSAA viewport/chart orchestration helpers for `GalleryWindowHooks`.

use super::charts3d_wgpu::Charts3dWgpuHost;
use super::state::app_state::{ChartDemoTab, ShowcasePage};
use super::state::{ShowcaseState, Viewport3dState};
use super::viewport3d::{Gallery3dHost, Viewport3dFrameInput};
use super::ShowcaseFrameDriver;
use krui::*;

const TEST_FRAME_DT_SECS: f32 = 1.0 / 120.0;
const ORBIT_VERIFY_FRAMES: usize = 60;
const MIN_EXPECTED_YAW_DELTA_DEG: f32 = 1.0;

fn viewport3d_active(state: &ShowcaseState) -> Option<(Viewport3dState, i32)> {
    if state.nav.page.get_untracked() != ShowcasePage::Viewport3d {
        return None;
    }
    Some((
        state.viewport3d.clone(),
        state.viewport3d.engine_mode_code(),
    ))
}

/// Lazily initializes and advances the `3D` page `Raw wgpu` / `Bevy` viewport.
pub(crate) fn tick_studio_3d_viewport(
    slot: &mut Option<Gallery3dHost>,
    last_mode: &mut Option<i32>,
    session: &mut EngineSession,
    state: &ShowcaseState,
) -> bool {
    let Some((vp3d, mode)) = viewport3d_active(state) else {
        return false;
    };
    let Some(vp_node) = session.tree.find_by_id("dev-3d-viewport-slot") else {
        return false;
    };
    if slot.is_none() {
        if let Some(gpu) = session.gpu_context() {
            *slot = Some(Gallery3dHost::new(gpu));
        }
    }
    let mut redraw = false;
    if let Some(host) = slot.as_mut() {
        if host.ensure_bound(&mut session.tree, vp_node, mode) || *last_mode != Some(mode) {
            *last_mode = Some(mode);
            let summary = host.mode_summary(mode);
            session
                .reactive_session
                .clone()
                .enter(|| vp3d.ecs_telemetry.set(summary));
            redraw = true;
        }
    }
    redraw
}

/// Renders the `3D` page viewport immediately before window presentation.
pub(crate) fn render_studio_3d_before_present(
    slot: &mut Option<Gallery3dHost>,
    session: &mut EngineSession,
    state: &ShowcaseState,
) {
    let Some((vp3d, mode)) = viewport3d_active(state) else {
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
            yaw_deg: vp3d.orbit_yaw.get_untracked(),
            pitch_deg: vp3d.orbit_pitch.get_untracked(),
            distance: vp3d.orbit_dist.get_untracked(),
            model_scale: vp3d.model_scale.get_untracked(),
        },
    );
}

/// Lazily mounts `CHARTS_3D_TEX_ID` when the 3D Charts demo is active on the `Chart` page.
pub(crate) fn sync_charts3d_slot(
    slot: &mut Option<Charts3dWgpuHost>,
    session: &mut EngineSession,
    state: &ShowcaseState,
) -> bool {
    if state.nav.page.get_untracked() == ShowcasePage::Charts
        && state.charts.active_demo.get_untracked() == ChartDemoTab::Charts3d
    {
        if let Some(slot_node) = session.tree.find_by_id("charts-3d-gpu-slot") {
            if slot.is_none() {
                if let Some(gpu) = session.gpu_context() {
                    *slot = Some(Charts3dWgpuHost::new(gpu));
                }
            }
            if let Some(host) = slot.as_mut() {
                return host.ensure_bound(&mut session.tree, slot_node);
            }
        }
    }
    false
}

/// Renders hardware 4× MSAA 3D chart once right before desktop present when visible.
pub(crate) fn render_charts3d_before_present(
    slot: &mut Option<Charts3dWgpuHost>,
    session: &mut EngineSession,
    state: &ShowcaseState,
) {
    if state.nav.page.get_untracked() != ShowcasePage::Charts
        || state.charts.active_demo.get_untracked() != ChartDemoTab::Charts3d
    {
        return;
    }
    if slot.is_none() {
        if let Some(gpu) = session.gpu_context() {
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
        &state.charts.chart3d.controller,
    );
}

/// Verifies 60 frames of simultaneous 3D Live Wave + Auto Orbit incur 0 layout passes via `#[on_frame]`.
pub(crate) fn verify_3d_live_orbit_zero_relayout(
    session: &mut EngineSession,
    state: &ShowcaseState,
    driver: &ShowcaseFrameDriver,
) {
    session.reactive_session.clone().enter(|| {
        state.nav.select_page(ShowcasePage::Charts);
        state.charts.set_tab(ChartDemoTab::Charts3d);
        if !state.charts.chart3d.auto_orbit.get_untracked() {
            state.charts.chart3d.toggle_orbit();
        }
        if !state.charts.chart3d.live_wave.get_untracked() {
            state.charts.chart3d.toggle_live_wave();
        }
    });
    let _ = session.step_frame(TEST_FRAME_DT_SECS);

    let yaw_0 = state
        .charts
        .chart3d
        .controller
        .camera
        .get_untracked()
        .yaw_deg;
    let rev_0 = state
        .charts
        .chart3d
        .controller
        .scene_revision
        .get_untracked();
    let relayout_0 = session.tree.relayout_passes();
    for _ in 0..ORBIT_VERIFY_FRAMES {
        let ticked = session
            .reactive_session
            .clone()
            .enter(|| driver.tick(TEST_FRAME_DT_SECS));
        assert!(
            ticked,
            "ShowcaseFrameDriver::tick must advance active 3D chart frame"
        );
        let _ = session.step_frame(TEST_FRAME_DT_SECS);
    }
    assert_eq!(
        session.tree.relayout_passes() - relayout_0,
        0,
        "3D Live Wave + Auto Orbit 60프레임 동안 Taffy relayout은 0회여야 합니다"
    );
    let yaw_1 = state
        .charts
        .chart3d
        .controller
        .camera
        .get_untracked()
        .yaw_deg;
    let rev_1 = state
        .charts
        .chart3d
        .controller
        .scene_revision
        .get_untracked();
    assert!(
        (yaw_1 - yaw_0).abs() > MIN_EXPECTED_YAW_DELTA_DEG,
        "3D Auto Orbit가 회전해야 합니다"
    );
    assert!(
        rev_1 >= rev_0 + ORBIT_VERIFY_FRAMES as u64,
        "Live Wave 데이터 revision이 갱신되어야 합니다"
    );
    session.reactive_session.clone().enter(|| {
        if state.charts.chart3d.auto_orbit.get_untracked() {
            state.charts.chart3d.toggle_orbit();
        }
        if state.charts.chart3d.live_wave.get_untracked() {
            state.charts.chart3d.toggle_live_wave();
        }
        state.nav.select_page(ShowcasePage::Components);
    });
}
