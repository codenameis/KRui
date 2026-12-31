use super::*;
use std::time::Duration;
use winit::event_loop::ControlFlow;

#[test]
fn merge_frame_damage_combines_rects_and_promotes_full_and_scroll() {
    let mut second = FrameDamageOutput {
        rects: vec![DamageRect::new(20, 20, 10, 10)],
        scroll_shift: None,
        full_repaint: false,
    };
    let first = FrameDamageOutput {
        rects: vec![DamageRect::new(0, 0, 12, 12)],
        scroll_shift: None,
        full_repaint: false,
    };
    merge_frame_damage(&mut second, first);
    assert!(!second.full_repaint);
    assert_eq!(second.rects.len(), 2);

    let mut with_full = FrameDamageOutput {
        rects: vec![DamageRect::new(5, 5, 5, 5)],
        scroll_shift: None,
        full_repaint: false,
    };
    merge_frame_damage(
        &mut with_full,
        FrameDamageOutput {
            full_repaint: true,
            ..Default::default()
        },
    );
    assert!(with_full.full_repaint);
    assert!(with_full.rects.is_empty());

    let mut with_shift = FrameDamageOutput {
        rects: vec![DamageRect::new(5, 5, 5, 5)],
        scroll_shift: None,
        full_repaint: false,
    };
    merge_frame_damage(
        &mut with_shift,
        FrameDamageOutput {
            rects: Vec::new(),
            scroll_shift: Some(ScrollShiftHint {
                clip_rect_px: DamageRect::new(0, 0, 50, 50),
                dx_px: 0,
                dy_px: -10,
            }),
            full_repaint: false,
        },
    );
    assert!(with_shift.full_repaint);
    assert!(with_shift.scroll_shift.is_none());
}

#[test]
fn clamp_display_native_deadline_caps_wait_to_last_frame_interval() {
    let interval = Duration::from_millis(8);
    let last = Instant::now();
    let now = last + Duration::from_millis(6);
    let flow = ControlFlow::WaitUntil(now + interval);
    assert_eq!(
        clamp_display_native_deadline(
            flow,
            krui_ui_types::FramePacingMode::DisplayNative,
            true,
            last,
            interval,
            now,
        ),
        ControlFlow::WaitUntil(last + interval)
    );
    assert_eq!(
        clamp_display_native_deadline(
            flow,
            krui_ui_types::FramePacingMode::Uncapped,
            true,
            last,
            interval,
            now,
        ),
        flow
    );
}

#[test]
fn clamp_display_native_deadline_caps_low_latency_too() {
    let interval = Duration::from_millis(8);
    let last = Instant::now();
    let now = last + Duration::from_millis(6);
    let flow = ControlFlow::WaitUntil(now + interval);
    assert_eq!(
        clamp_display_native_deadline(
            flow,
            krui_ui_types::FramePacingMode::LowLatency,
            true,
            last,
            interval,
            now,
        ),
        ControlFlow::WaitUntil(last + interval)
    );
}

#[test]
fn absorb_standalone_platform_preserves_prior_one_shots_across_calls() {
    let mut session = EngineSession::new(
        krui_core::CoreApp::new(),
        320,
        240,
        krui_scene::RenderBackendPreference::ForceTinySkia,
    );
    let first = PlatformOutput {
        a11y_dirty: true,
        window_title: Some("KRui Headless".into()),
        ..PlatformOutput::default()
    };
    let second = PlatformOutput {
        a11y_dirty: false,
        window_title: None,
        ..PlatformOutput::default()
    };
    session.absorb_standalone_platform(first);
    session.absorb_standalone_platform(second);
    assert!(session.last_platform.a11y_dirty);
    assert_eq!(
        session.last_platform.window_title.as_deref(),
        Some("KRui Headless")
    );
    let (drained_a11y, drained_title) =
        session.drain_platform_side_effects(PlatformOutput::default());
    assert!(drained_a11y);
    assert_eq!(drained_title.as_deref(), Some("KRui Headless"));
    assert!(!session.last_platform.a11y_dirty);
    assert_eq!(session.last_platform.window_title, None);
    assert_eq!(
        session.drain_platform_side_effects(PlatformOutput::default()),
        (false, None)
    );
}

struct CountingCommitApp {
    commits: u32,
}
impl HostedApp for CountingCommitApp {
    fn poll(&mut self, _: Timestamp) -> krui_host_api::PollOutcome {
        krui_host_api::PollOutcome::default()
    }
    fn commit(&mut self, _: Timestamp, slot: &mut FrameCommit) {
        self.commits += 1;
        slot.scene.primitives.clear();
        slot.scene.prim_layer_ids.clear();
        slot.scene
            .primitives
            .push(krui_scene::DrawPrimitive::PopLayer);
        slot.scene.prim_layer_ids.push(Some(krui_scene::LayerId(1)));
        slot.anims.clear();
        slot.anims.upsert(krui_scene::CompositorAnimSpec {
            layer_id: krui_scene::LayerId(1),
            target: krui_scene::AnimTarget::TranslateX,
            start_at: Timestamp(0),
            duration_us: 1_000_000,
            from: 0.0,
            to: 40.0,
            curve: krui_scene::AnimCurve::Linear,
        });
    }
    fn input(&mut self, _: krui_host_api::HostInputEvent) -> krui_host_api::InputOutcome {
        krui_host_api::InputOutcome::default()
    }
    fn set_waker(&mut self, _: std::sync::Arc<dyn krui_ui_types::UiWaker>) {}
    fn configure(&mut self, _: HostEnvPatch) {}
    fn invalidate_damage(&mut self) {}
    fn trim_idle_memory(&mut self) {}
    fn resize(&mut self, _: Size, _: f32) {}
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
fn compose_only_frame_skips_commit_and_tracks_active_anims() {
    let mut s = EngineSession::new(
        CountingCommitApp { commits: 0 },
        64,
        64,
        RenderBackendPreference::ForceTinySkia,
    );
    let run = |r: &mut AdaptiveRenderer, c: &FrameCommit, ts: Timestamp| {
        (
            (),
            r.compose_scene_with_anims(&c.scene, &c.layers, &c.anims, ts),
        )
    };
    drop(s.present_frame(Timestamp(0), |r, c, _, _| run(r, c, Timestamp(0))));
    assert_eq!(s.app().commits, 1);
    assert!(s.last_compose.active_anims);
    let mid = Timestamp::from_micros(500_000);
    s.compose_only_frame(mid, run);
    assert_eq!(
        (
            s.app().commits,
            s.last_compose.active_anims,
            s.last_compose.presented_at
        ),
        (1, true, mid)
    );
    s.compose_only_frame(Timestamp::from_micros(1_200_000), run);
    assert_eq!((s.app().commits, s.last_compose.active_anims), (1, false));
}
