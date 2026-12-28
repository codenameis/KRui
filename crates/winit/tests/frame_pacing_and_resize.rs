//! Frame pacing (`DisplayNative`/`LowLatency`/`Uncapped`), `ResizeCoalescer`, and `PresentMode` tests.

#![forbid(unsafe_code)]

use krui_style::FramePacingMode;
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
