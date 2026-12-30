//! Frame pacing (`DisplayNative`/`LowLatency`/`Uncapped`), `ResizeCoalescer`, and `PresentMode` tests.

#![forbid(unsafe_code)]

use krui_ui_types::FramePacingMode;
use krui_winit::{
    AnimationActivity, CaretBlinkState, IdlePacingInput, ResizeCoalescer,
    compute_paced_idle_control_flow,
};
use std::time::{Duration, Instant};
use winit::event_loop::ControlFlow;

#[test]
fn compute_paced_idle_control_flow_respects_display_native_low_latency_and_uncapped() {
    let now = Instant::now();
    let hz144 = Duration::from_micros(6_944);
    assert_eq!(
        compute_paced_idle_control_flow(IdlePacingInput {
            is_visible_active: true,
            animation: AnimationActivity::Idle,
            caret: CaretBlinkState::Steady,
            pacing: FramePacingMode::DisplayNative,
            monitor_interval: hz144,
            now,
        }),
        ControlFlow::Wait
    );
    assert_eq!(
        compute_paced_idle_control_flow(IdlePacingInput {
            is_visible_active: true,
            animation: AnimationActivity::Active,
            caret: CaretBlinkState::Steady,
            pacing: FramePacingMode::DisplayNative,
            monitor_interval: hz144,
            now,
        }),
        ControlFlow::WaitUntil(now + hz144)
    );
    assert_eq!(
        compute_paced_idle_control_flow(IdlePacingInput {
            is_visible_active: true,
            animation: AnimationActivity::Idle,
            caret: CaretBlinkState::Steady,
            pacing: FramePacingMode::LowLatency,
            monitor_interval: hz144,
            now,
        }),
        ControlFlow::Wait
    );
    assert_eq!(
        compute_paced_idle_control_flow(IdlePacingInput {
            is_visible_active: true,
            animation: AnimationActivity::Active,
            caret: CaretBlinkState::Steady,
            pacing: FramePacingMode::LowLatency,
            monitor_interval: hz144,
            now,
        }),
        ControlFlow::WaitUntil(now + hz144)
    );
    let mut rc = ResizeCoalescer::new(now);
    rc.queue(1000, 700);
    rc.queue(1020, 720);
    assert_eq!(rc.take_if_due(now + Duration::from_millis(2), hz144), None);
    assert_eq!(rc.take_if_due(now + hz144, hz144), Some((1020, 720)));
}

#[test]
fn resize_coalescer_take_pending_flushes_immediately_for_redraw_requested() {
    let now = Instant::now();
    let hz144 = Duration::from_micros(6_944);
    let mut rc = ResizeCoalescer::new(now);
    rc.queue(1000, 700);
    rc.queue(1080, 760);
    let t1 = now + Duration::from_millis(1);
    assert_eq!(rc.take_if_due(t1, hz144), None);
    assert_eq!(rc.take_pending(t1), Some((1080, 760)));
    assert!(!rc.has_pending());
    rc.queue(1100, 780);
    assert_eq!(rc.take_if_due(t1 + Duration::from_millis(2), hz144), None);
    assert_eq!(rc.take_if_due(t1 + hz144, hz144), Some((1100, 780)));
}

#[test]
fn compute_paced_idle_control_flow_keeps_uncapped_polling_only_when_active() {
    let now = Instant::now();
    let hz144 = Duration::from_micros(6_944);
    assert_eq!(
        compute_paced_idle_control_flow(IdlePacingInput {
            is_visible_active: true,
            animation: AnimationActivity::Idle,
            caret: CaretBlinkState::Steady,
            pacing: FramePacingMode::Uncapped,
            monitor_interval: hz144,
            now,
        }),
        ControlFlow::Wait
    );
    assert_eq!(
        compute_paced_idle_control_flow(IdlePacingInput {
            is_visible_active: true,
            animation: AnimationActivity::Active,
            caret: CaretBlinkState::Steady,
            pacing: FramePacingMode::Uncapped,
            monitor_interval: hz144,
            now,
        }),
        ControlFlow::Poll
    );
    assert_eq!(
        compute_paced_idle_control_flow(IdlePacingInput {
            is_visible_active: false,
            animation: AnimationActivity::Active,
            caret: CaretBlinkState::Steady,
            pacing: FramePacingMode::Uncapped,
            monitor_interval: hz144,
            now,
        }),
        ControlFlow::Wait
    );
}

#[cfg(feature = "gpu")]
#[test]
fn present_mode_selection_matches_frame_pacing_mode() {
    use krui_renderer::select_present_mode;
    use wgpu::PresentMode;
    let all = [
        PresentMode::Fifo,
        PresentMode::AutoVsync,
        PresentMode::Mailbox,
        PresentMode::AutoNoVsync,
        PresentMode::Immediate,
    ];
    assert_eq!(
        select_present_mode(&all, FramePacingMode::DisplayNative),
        PresentMode::AutoVsync
    );
    assert_eq!(
        select_present_mode(&all, FramePacingMode::LowLatency),
        PresentMode::Mailbox
    );
    assert_eq!(
        select_present_mode(&all, FramePacingMode::Uncapped),
        PresentMode::Immediate
    );
    let vsync_only = [PresentMode::Fifo, PresentMode::AutoVsync];
    assert_eq!(
        select_present_mode(&vsync_only, FramePacingMode::LowLatency),
        PresentMode::AutoVsync
    );
    assert_eq!(
        select_present_mode(&vsync_only, FramePacingMode::Uncapped),
        PresentMode::AutoVsync
    );
}

#[test]
fn resize_coalescer_is_due_throttles_bursts_and_preserves_latest_size() {
    let t0 = Instant::now();
    let hz144 = Duration::from_micros(6_944);
    let mut rc = ResizeCoalescer::new(t0);
    assert!(!rc.is_due(t0 + hz144, hz144));

    rc.queue(1000, 700);
    assert!(!rc.is_due(t0 + Duration::from_millis(1), hz144));
    rc.queue(1060, 740);
    assert!(!rc.is_due(t0 + Duration::from_millis(2), hz144));
    rc.queue(1120, 790);
    assert!(!rc.is_due(t0 + Duration::from_millis(3), hz144));

    assert!(rc.is_due(t0 + hz144, hz144));
    assert_eq!(rc.take_pending(t0 + hz144), Some((1120, 790)));
    assert!(!rc.is_due(t0 + hz144, hz144));
}

struct AnimClearApp {
    clear_anims: bool,
}

impl krui_host_api::HostedApp for AnimClearApp {
    fn poll(&mut self, _: krui_ui_types::Timestamp) -> krui_host_api::PollOutcome {
        krui_host_api::PollOutcome::default()
    }
    fn commit(&mut self, _: krui_ui_types::Timestamp, slot: &mut krui_host_api::FrameCommit) {
        slot.scene.width = 64;
        slot.scene.height = 64;
        slot.scene.clear_color = krui_style::Color::BLACK;
        slot.scene.primitives.clear();
        slot.scene.prim_layer_ids.clear();
        slot.scene
            .primitives
            .push(krui_scene::DrawPrimitive::StyledBox {
                rect: krui_style::LayoutRect {
                    x: 0.0,
                    y: 0.0,
                    width: 10.0,
                    height: 10.0,
                },
                clip: None,
                transform: krui_style::Affine2::IDENTITY,
                opacity: 1.0,
                background_color: krui_style::Color::WHITE,
                border_color: krui_style::Color::TRANSPARENT,
                border_width: 0.0,
                corner_radii: [0.0; 4],
                effects: None,
            });
        slot.scene.prim_layer_ids.push(Some(krui_scene::LayerId(1)));
        slot.anims.clear();
        slot.damage.rects.clear();
        slot.damage.scroll_shift = None;
        slot.damage.full_repaint = false;
        if !self.clear_anims {
            slot.anims.upsert(krui_scene::CompositorAnimSpec {
                layer_id: krui_scene::LayerId(1),
                target: krui_scene::AnimTarget::TranslateX,
                start_at: krui_ui_types::Timestamp(0),
                duration_us: 1_000_000,
                from: 0.0,
                to: 40.0,
                curve: krui_scene::AnimCurve::Linear,
            });
        }
    }
    fn input(&mut self, _: krui_host_api::HostInputEvent) -> krui_host_api::InputOutcome {
        krui_host_api::InputOutcome::default()
    }
    fn set_waker(&mut self, _: std::sync::Arc<dyn krui_ui_types::UiWaker>) {}
    fn configure(&mut self, _: krui_host_api::HostEnvPatch) {}
    fn invalidate_damage(&mut self) {}
    fn trim_idle_memory(&mut self) {}
    fn resize(&mut self, _: krui_ui_types::Size, _: f32) {}
    fn semantics(&mut self) -> krui_a11y::AccessTree {
        krui_a11y::AccessTree {
            root_id: 0,
            focus_id: 0,
            nodes: Vec::new(),
        }
    }
    fn ime_output(&self) -> krui_host_api::ImeOutput {
        krui_host_api::ImeOutput::default()
    }
}

#[test]
fn step_frame_clearing_anim_with_empty_damage_repaints_unanimated_pixels() {
    let mut session = krui_winit::EngineSession::new(
        AnimClearApp { clear_anims: false },
        64,
        64,
        krui_scene::RenderBackendPreference::ForceTinySkia,
    );
    let _ = session.step_frame(0.0);
    let _ = session.step_frame(0.1);
    let _ = session.step_frame(0.1);
    let _ = session.step_frame(0.1);
    let _ = session.step_frame(0.1);
    let t1 = session.step_frame(0.1);
    assert!(t1.render_stats.draw_primitives_submitted >= 1);
    let px = |fb: &[u8], x: usize, y: usize| fb[(y * 64 + x) * 4];
    let fb1 = session.framebuffer_rgba().expect("fb1");
    assert!(px(fb1, 25, 5) > 200);
    assert_eq!(px(fb1, 5, 5), 0);

    session.app_mut().clear_anims = true;
    let t2 = session.step_frame(0.016);
    assert!(t2.render_stats.draw_primitives_submitted >= 1);
    let fb2 = session.framebuffer_rgba().expect("fb2");
    assert!(px(fb2, 5, 5) > 200);
    assert_eq!(px(fb2, 25, 5), 0);
}
