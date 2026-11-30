//! Desktop `wgpu` 4× MSAA viewport/chart orchestration helpers for `GalleryWindowHooks`.

use super::charts3d_wgpu::Charts3dWgpuHost;
use super::controller::viewport3d_ctrl::StudioController;
use super::controller::GalleryController;
use super::viewport3d::{Gallery3dHost, Viewport3dFrameInput};
use krui::EngineSession;

fn studio_3d_active(controller: &GalleryController) -> Option<(StudioController, i32)> {
    let studio = &controller.w4.studio;
    if controller.active_section.get_untracked() != 4
        || studio.develop_subroute.get_untracked() != 2
    {
        return None;
    }
    Some((
        studio.clone(),
        studio.engine_mode.get_untracked().clamp(0, 1),
    ))
}

/// Lazily initializes and advances the Section 4 Subroute 2 `Raw wgpu` / `Bevy` 3D viewport.
pub(crate) fn tick_studio_3d_viewport(
    slot: &mut Option<Gallery3dHost>,
    last_mode: &mut Option<i32>,
    session: &mut EngineSession,
    controller: &GalleryController,
) -> bool {
    let Some((studio, mode)) = studio_3d_active(controller) else {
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
                .enter(|| studio.ecs_telemetry.set(summary));
            redraw = true;
        }
    }
    redraw
}

/// Renders the Section 4 Subroute 2 3D viewport immediately before window presentation.
pub(crate) fn render_studio_3d_before_present(
    slot: &mut Option<Gallery3dHost>,
    session: &mut EngineSession,
    controller: &GalleryController,
) {
    let Some((studio, mode)) = studio_3d_active(controller) else {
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
            yaw_deg: studio.orbit_yaw.get_untracked(),
            pitch_deg: studio.orbit_pitch.get_untracked(),
            distance: studio.orbit_dist.get_untracked(),
            model_scale: studio.model_scale.get_untracked(),
        },
    );
}

/// Returns `true` while any active showcase 3D viewport or chart stream animates at 120Hz.
pub(crate) fn has_active_chart_or_3d_animations(controller: &GalleryController) -> bool {
    if controller.animations_paused.get_untracked()
        || controller.active_section.get_untracked() != 4
    {
        return false;
    }
    let studio = &controller.w4.studio;
    match studio.develop_subroute.get_untracked() {
        2 => studio.is_auto_spinning(),
        3 => studio.charts.has_active_stream_or_3d(),
        _ => false,
    }
}

/// Advances active showcase 3D turntable, Live Wave, and live market stream with true `dt_secs`.
pub(crate) fn on_frame_advance_animations(
    session: &mut EngineSession,
    controller: &GalleryController,
    dt_secs: f32,
) -> bool {
    let sec = controller.active_section.get_untracked();
    if controller.animations_paused.get_untracked() || sec != 4 {
        return false;
    }
    let dt = dt_secs.clamp(0.0005, 0.05);
    let studio = &controller.w4.studio;
    match studio.develop_subroute.get_untracked() {
        2 => session
            .reactive_session
            .clone()
            .enter(|| studio.tick_auto_spin(dt)),
        3 => studio.tick_charts_if_active(sec, &session.reactive_session, dt),
        _ => false,
    }
}

/// Lazily mounts `CHARTS_3D_TEX_ID` when the 3D Charts Studio demo is active.
pub(crate) fn sync_charts3d_slot(
    slot: &mut Option<Charts3dWgpuHost>,
    session: &mut EngineSession,
    controller: &GalleryController,
) -> bool {
    let sec = controller.active_section.get_untracked();
    if sec == 4
        && controller.w4.studio.develop_subroute.get_untracked() == 3
        && controller.w4.studio.charts.active_demo.get_untracked() == 3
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
    controller: &GalleryController,
) {
    if controller.active_section.get_untracked() != 4
        || controller.w4.studio.develop_subroute.get_untracked() != 3
        || controller.w4.studio.charts.active_demo.get_untracked() != 3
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
        &controller.w4.studio.charts.chart3d,
    );
}

/// Verifies 60 frames of simultaneous 3D Live Wave + Auto Orbit incur 0 layout passes.
pub(crate) fn verify_3d_live_orbit_zero_relayout(
    session: &mut EngineSession,
    controller: &GalleryController,
) {
    session.reactive_session.clone().enter(|| {
        controller.select_section(4);
        controller.w4.studio.set_develop_subroute(3);
        let charts = &controller.w4.studio.charts;
        charts.set_active_demo(3);
        if !charts.chart3d_auto_orbit.get_untracked() {
            charts.toggle_chart3d_orbit();
        }
        if !charts.chart3d_live_wave.get_untracked() {
            charts.toggle_chart3d_live_wave();
        }
    });
    let _ = session.step_frame(1.0 / 120.0);

    let yaw_0 = controller
        .w4
        .studio
        .charts
        .chart3d
        .camera
        .get_untracked()
        .yaw_deg;
    let rev_0 = controller
        .w4
        .studio
        .charts
        .chart3d
        .scene_revision
        .get_untracked();
    let relayout_0 = session.tree.relayout_passes();
    for _ in 0..60 {
        assert!(on_frame_advance_animations(
            session,
            controller,
            1.0 / 120.0
        ));
        let _ = session.step_frame(1.0 / 120.0);
    }
    assert_eq!(
        session.tree.relayout_passes() - relayout_0,
        0,
        "3D Live Wave + Auto Orbit 60프레임 동안 Taffy relayout은 0회여야 합니다"
    );
    let yaw_1 = controller
        .w4
        .studio
        .charts
        .chart3d
        .camera
        .get_untracked()
        .yaw_deg;
    let rev_1 = controller
        .w4
        .studio
        .charts
        .chart3d
        .scene_revision
        .get_untracked();
    assert!(
        (yaw_1 - yaw_0).abs() > 1.0,
        "3D Auto Orbit가 회전해야 합니다"
    );
    assert!(
        rev_1 >= rev_0 + 60,
        "Live Wave 데이터 revision이 갱신되어야 합니다"
    );
}
