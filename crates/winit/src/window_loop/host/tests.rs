use super::*;

fn test_pacing(now: Instant) -> FramePacingState {
    FramePacingState {
        epoch: now,
        last_frame: now,
        last_present_activity: Some(now),
        last_periodic_trim: now,
        deferred_redraw_at: None,
        repaint_mode: RepaintMode::Normal,
        needs_ui_commit: false,
        resize: WindowResizeState {
            coalescer: ResizeCoalescer::new(now),
            monitor_interval: crate::frame_pacing::monitor_refresh_interval(None),
            refresh_estimator: crate::frame_pacing::RefreshRateEstimator::new(),
            last_event: None,
        },
        #[cfg(feature = "gpu")]
        wgpu_upgrade_state: WgpuUpgradeState::Idle,
    }
}

#[test]
fn idle_trim_deadline_fires_once_and_clears_for_zero_cpu_sleep() {
    let t0 = Instant::now();
    let mut pacing = test_pacing(t0);
    let deadline = pacing.idle_trim_deadline().expect("initial idle deadline");
    assert_eq!(deadline, t0 + IDLE_TRIM_DELAY);
    assert!(!pacing.take_idle_trim_due(t0 + Duration::from_secs(4)));
    assert!(pacing.take_idle_trim_due(t0 + IDLE_TRIM_DELAY));
    assert!(pacing.idle_trim_deadline().is_none());
    assert!(!pacing.take_idle_trim_due(t0 + Duration::from_secs(20)));
}

#[test]
fn periodic_trim_fires_even_when_present_activity_continues() {
    let t0 = Instant::now();
    let mut pacing = test_pacing(t0);
    pacing.mark_present_activity(t0 + Duration::from_secs(9), true);
    assert!(!pacing.take_idle_trim_due(t0 + Duration::from_secs(10)));
    assert!(pacing.take_periodic_trim_due(t0 + PERIODIC_TRIM_INTERVAL));
    assert!(!pacing.take_periodic_trim_due(t0 + Duration::from_secs(15)));
    assert!(pacing.take_periodic_trim_due(t0 + Duration::from_secs(20)));
}
