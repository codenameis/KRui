//! Desktop `winit` window event loop (`EventLoop::<KruiWinitEvent>`), `UiWaker` registration,
//! `softbuffer` CPU fallback presenter, and live `accesskit_winit::Adapter` integration.

mod app_handler;
pub(crate) mod host;
mod redraw_ops;
use redraw_ops::{present_scene_and_check_upgrade, refresh_window_title, sync_a11y_tree_if_ready};

pub use crate::frame_pacing::{
    AnimationActivity, CARET_BLINK_IDLE_TIMEOUT, CaretBlinkState, IdlePacingInput, KruiWinitEvent,
    ResizeCoalescer, WindowEventHooks, compute_idle_control_flow, compute_paced_idle_control_flow,
    compute_window_idle_control_flow, key_info_from_logical_key, key_info_from_winit,
    monitor_refresh_interval, touch_phase_from_winit,
};
use crate::frame_pacing::{
    absorb_deferred_redraw, merge_deadline_control_flow, merge_resize_control_flow,
};
use crate::softbuffer_presenter::DesktopWindowPresenter;
pub(crate) use crate::tray_host::ActiveTrayHost;
pub(crate) use host::{RepaintMode, StandardWindowHost, apply_window_command_to_host};
use krui_host_api::{
    ClipboardRequest, HostInputEvent, HostedApp, InputOutcome, NextFrame, PlatformOutput,
    PollOutcome,
};
use krui_scene::GpuResourceLimits;
use krui_style::FramePacingMode;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::event::KeyEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

impl<A: HostedApp, H: WindowEventHooks<A>> StandardWindowHost<A, H> {
    pub(crate) fn apply_hook_effect(&mut self, effect: Option<Option<String>>) {
        if effect.is_some() {
            self.sync_and_redraw();
        }
    }

    pub(crate) fn absorb_platform_output(&mut self, platform: PlatformOutput) -> bool {
        let (a11y_dirty, title) = self.session.drain_platform_side_effects(platform);
        let prev_a11y = self.a11y_dirty;
        self.a11y_dirty |= a11y_dirty;
        if let Some(t) = title {
            self.apply_platform_window_title(t);
        }
        a11y_dirty && !prev_a11y
    }

    pub(crate) fn absorb_next_frame(
        &mut self,
        next: NextFrame,
        now_ts: krui_ui_types::Timestamp,
        now: Instant,
    ) -> bool {
        self.last_next_frame = next;
        let deferred_delay = match next {
            NextFrame::WakeAt(ts) => {
                Some(Duration::from_micros(ts.saturating_duration_since(now_ts)))
            }
            NextFrame::Idle | NextFrame::Immediate => None,
            _ => None,
        };
        absorb_deferred_redraw(&mut self.deferred_redraw_at, deferred_delay, now)
    }

    pub(crate) fn poll_and_absorb(&mut self, now: Instant) -> PollOutcome {
        let now_ts = self.now_ts();
        let mut poll = self.session.app_mut().poll(now_ts);
        let platform = std::mem::take(&mut poll.platform);
        let newly_a11y = self.absorb_platform_output(platform);
        let deferred_due = self.absorb_next_frame(poll.next_frame, now_ts, now);
        poll.needs_frame |= newly_a11y || deferred_due;
        poll
    }

    pub(crate) fn dispatch_app_input(&mut self, event: HostInputEvent) -> InputOutcome {
        let mut outcome = self.session.app_mut().input(event);
        let had_clipboard = !matches!(outcome.platform.clipboard, ClipboardRequest::None);
        let platform = std::mem::take(&mut outcome.platform);
        let newly_a11y = self.absorb_platform_output(platform);
        if newly_a11y || had_clipboard {
            outcome.needs_frame = true;
        }
        outcome
    }

    fn handle_key_pressed(&mut self, event: KeyEvent) {
        self.flush_pending_pointer_input();
        self.last_caret_activity = Instant::now();
        let key_info = key_info_from_winit(&event);
        if let Some(hook_effect) = self
            .hooks
            .on_key_down(&mut self.session, &key_info, self.mods)
        {
            self.apply_hook_effect(Some(hook_effect));
            return;
        }
        drop(self.dispatch_app_input(crate::input_translate::key(
            key_info,
            self.mods,
            event.repeat,
        )));
        self.drain_async_tasks_after_input();
        self.sync_window_cursor_and_pointer_lock();
        self.request_redraw_only();
    }

    fn handle_redraw(&mut self) {
        if self.is_occluded_or_zero_sized() {
            return;
        }
        self.flush_pending_pointer_input();
        let now = Instant::now();
        if let Some((rw, rh)) = self
            .resize_coalescer
            .take_if_due(now, self.cached_monitor_interval)
        {
            self.apply_resize(rw, rh);
        }
        let dt = now
            .duration_since(self.last_frame)
            .as_secs_f32()
            .clamp(1.0 / 2000.0, 0.05);
        self.last_frame = now;
        let frame_start = Instant::now();
        let _ = self.hooks.on_turn_flush(&mut self.session);
        self.hooks.on_frame(&mut self.session, dt);
        self.hooks.on_before_present(&mut self.session, dt);
        if std::mem::replace(&mut self.repaint_mode, RepaintMode::Normal) == RepaintMode::ForceFull
        {
            self.session.app_mut().invalidate_damage();
        }
        #[cfg(feature = "gpu")]
        {
            let gpu_upgraded = self.session.renderer.poll_gpu_upgrade();
            if gpu_upgraded {
                self.wgpu_upgrade_state = crate::window_loop::host::WgpuUpgradeState::Idle;
            }
            if gpu_upgraded
                || (self.wgpu_upgrade_state
                    != crate::window_loop::host::WgpuUpgradeState::SurfaceFailed
                    && self.session.renderer.backend_kind() == krui_scene::ActiveBackendKind::Wgpu
                    && self
                        .presenter
                        .as_ref()
                        .is_some_and(DesktopWindowPresenter::is_softbuffer))
            {
                self.upgrade_presenter_to_wgpu();
            }
        }
        self.present_and_sync_frame(frame_start);
    }

    fn present_and_sync_frame(&mut self, frame_start: Instant) {
        let now_ts = self.now_ts();
        let now = Instant::now();
        let (need_upgrade, next_frame, platform) =
            present_scene_and_check_upgrade(&mut self.session, &mut self.presenter, now_ts);
        let _ = self.absorb_platform_output(platform);
        let _ = self.absorb_next_frame(next_frame, now_ts, now);
        #[cfg(feature = "gpu")]
        if need_upgrade {
            self.upgrade_presenter_to_wgpu();
        }
        #[cfg(not(feature = "gpu"))]
        let _ = need_upgrade;
        self.last_present_activity = Some(now);
        self.sync_window_cursor_and_pointer_lock();
        self.sync_ime_only();
        sync_a11y_tree_if_ready(
            &mut self.session,
            &mut self.a11y_adapter,
            &mut self.a11y_dirty,
            self.resize_coalescer.has_pending(),
        );
        self.update_window_title_after_frame(frame_start.elapsed().as_micros());
    }

    fn update_window_title_after_frame(&mut self, frame_us: u128) {
        refresh_window_title(
            &mut self.hooks,
            &self.session,
            self.window
                .as_ref()
                .map(|w| (w, &mut self.last_window_title)),
            self.last_resize_event,
            (frame_us, 0),
        );
    }
}

impl<A: HostedApp, H: WindowEventHooks<A>> StandardWindowHost<A, H> {
    fn ensure_presenter_for_window(&mut self, arc_win: &Arc<Window>) {
        if self.presenter.is_none() {
            let phys = arc_win.inner_size();
            self.presenter = DesktopWindowPresenter::try_create_with_pacing(
                arc_win.clone(),
                &self.session.renderer,
                phys.width.max(1),
                phys.height.max(1),
                GpuResourceLimits::default(),
                self.options.pacing_mode,
            );
        }
    }

    #[cfg(feature = "gpu")]
    fn upgrade_presenter_to_wgpu(&mut self) {
        let Some(arc_win) = self.window.clone() else {
            return;
        };
        let phys = arc_win.inner_size();
        match krui_renderer::WindowSurfacePresenter::try_new_with_config(
            arc_win.clone(),
            self.session.renderer.gpu_context(),
            krui_renderer::SurfacePresenterConfig {
                width: phys.width.max(1),
                height: phys.height.max(1),
                limits: GpuResourceLimits::default(),
                pacing: self.options.pacing_mode,
                runtime_config: self.session.renderer.runtime_config(),
            },
        ) {
            Some(wgpu_presenter) => {
                self.presenter = Some(DesktopWindowPresenter::Wgpu(Box::new(wgpu_presenter)));
                self.wgpu_upgrade_state = crate::window_loop::host::WgpuUpgradeState::Idle;
                self.session.last_frame_damage.full_repaint = true;
                self.repaint_mode = RepaintMode::ForceFull;
                arc_win.request_redraw();
            }
            _ => {
                self.wgpu_upgrade_state = crate::window_loop::host::WgpuUpgradeState::SurfaceFailed;
                if self.presenter.is_none() {
                    self.ensure_presenter_for_window(&arc_win);
                }
            }
        }
    }

    pub(crate) fn is_occluded_or_zero_sized(&self) -> bool {
        self.visibility.is_hidden()
            || self.window.as_ref().is_some_and(|w| {
                w.is_minimized() == Some(true)
                    || w.inner_size().width == 0
                    || w.inner_size().height == 0
            })
    }

    fn update_idle_pacing(
        &mut self,
        event_loop: &ActiveEventLoop,
        tick_requested: bool,
        now: Instant,
        interval: Duration,
    ) {
        let poll = self.poll_and_absorb(now);
        let is_input_focused = self.update_caret_blink(now);
        let idle_since_input = now.duration_since(self.last_caret_activity);
        let occluded = self.is_occluded_or_zero_sized();
        let has_anim = !occluded
            && (matches!(poll.next_frame, NextFrame::Immediate)
                || self.hooks.has_active_animations(&self.session));
        let pacing = self.options.pacing_mode;
        let vsync_paced = self
            .presenter
            .as_ref()
            .is_some_and(DesktopWindowPresenter::is_vsync_paced);
        let anim_due = has_anim
            && (vsync_paced
                || pacing == FramePacingMode::Uncapped
                || now.duration_since(self.last_frame) >= interval);
        if !tick_requested
            && !occluded
            && (poll.needs_frame || anim_due)
            && let Some(win) = &self.window
        {
            win.request_redraw();
        }
        let should_blink = !occluded
            && is_input_focused
            && self.visibility.is_focused()
            && idle_since_input < CARET_BLINK_IDLE_TIMEOUT;
        let base_flow = crate::session::clamp_display_native_deadline(
            compute_paced_idle_control_flow(IdlePacingInput {
                is_visible_active: !occluded,
                animation: if has_anim {
                    AnimationActivity::Active
                } else {
                    AnimationActivity::Idle
                },
                caret: if should_blink {
                    CaretBlinkState::Blinking
                } else {
                    CaretBlinkState::Steady
                },
                pacing,
                monitor_interval: interval,
                now,
            }),
            pacing,
            has_anim,
            self.last_frame,
            interval,
            now,
        );
        let flow = merge_resize_control_flow(base_flow, &self.resize_coalescer, interval);
        let flow = merge_deadline_control_flow(
            flow,
            (!occluded).then_some(self.deferred_redraw_at).flatten(),
        );
        event_loop.set_control_flow(flow);
    }
}
