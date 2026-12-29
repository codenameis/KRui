//! Desktop `winit` window event loop (`EventLoop::<KruiWinitEvent>`), `UiWaker` registration,
//! `softbuffer` CPU fallback presenter, and live `accesskit_winit::Adapter` integration.

mod app_handler;
pub(crate) mod host;
mod redraw_ops;

pub use crate::frame_pacing::{
    AnimationActivity, CARET_BLINK_IDLE_TIMEOUT, CaretBlinkState, IdlePacingInput, KruiWinitEvent,
    ResizeCoalescer, WindowEventHooks, compute_idle_control_flow, compute_paced_idle_control_flow,
    compute_window_idle_control_flow, key_info_from_logical_key, key_info_from_winit,
    monitor_refresh_interval, touch_phase_from_winit,
};
use crate::frame_pacing::{merge_deadline_control_flow, merge_resize_control_flow};
pub(crate) use host::{StandardWindowHost, apply_window_command_to_host};
use krui_host_api::{
    ClipboardRequest, HostInputEvent, HostedApp, InputOutcome, NextFrame, PlatformOutput,
    PollOutcome,
};
use krui_style::FramePacingMode;
use std::time::{Duration, Instant};
use winit::event::KeyEvent;
use winit::event_loop::ActiveEventLoop;

impl<A: HostedApp, H: WindowEventHooks<A>> StandardWindowHost<A, H> {
    pub(crate) fn apply_hook_effect(&mut self, effect: Option<Option<String>>) {
        if effect.is_some() {
            self.sync_and_redraw();
        }
    }

    pub(crate) fn absorb_platform_output(&mut self, platform: PlatformOutput) -> bool {
        let (a11y_dirty, title) = self.session.drain_platform_side_effects(platform);
        let newly_a11y = self.ime_focus.record_a11y_dirty(a11y_dirty);
        if let Some(t) = title {
            self.apply_platform_window_title(t);
        }
        newly_a11y
    }

    pub(crate) fn absorb_next_frame(
        &mut self,
        next: NextFrame,
        now_ts: krui_ui_types::Timestamp,
        now: Instant,
    ) -> bool {
        let deferred_delay = match next {
            NextFrame::WakeAt(ts) => {
                Some(Duration::from_micros(ts.saturating_duration_since(now_ts)))
            }
            NextFrame::Idle | NextFrame::Immediate => None,
            _ => None,
        };
        self.pacing.absorb_deferred_delay(deferred_delay, now)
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
        self.ime_focus.last_caret_activity = Instant::now();
        let key_info = key_info_from_winit(&event);
        let mods = self.pointer.mods;
        if let Some(hook_effect) = self.hooks.on_key_down(&mut self.session, &key_info, mods) {
            self.apply_hook_effect(Some(hook_effect));
            return;
        }
        drop(self.dispatch_app_input(crate::input_translate::key(key_info, mods, event.repeat)));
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
        if let Some((rw, rh)) = self.pacing.take_due_resize(now) {
            self.apply_resize(rw, rh);
        }
        let dt = self.pacing.step_frame_dt(now);
        let frame_start = Instant::now();
        let force_full = self.pacing.take_force_full_repaint();
        let _ = self.hooks.on_turn_flush(&mut self.session);
        self.hooks.on_frame(&mut self.session, dt);
        self.hooks.on_before_present(&mut self.session, dt);
        if force_full {
            self.session.app_mut().invalidate_damage();
        }
        #[cfg(feature = "gpu")]
        {
            let gpu_upgraded = self.session.renderer.poll_gpu_upgrade();
            if gpu_upgraded {
                self.pacing.reset_wgpu_upgrade_state();
            }
            if gpu_upgraded
                || (self.pacing.can_attempt_wgpu_upgrade()
                    && self
                        .platform
                        .needs_wgpu_upgrade(self.session.renderer.backend_kind()))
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
            self.platform.present_frame(&mut self.session, now_ts);
        let _ = self.absorb_platform_output(platform);
        let _ = self.absorb_next_frame(next_frame, now_ts, now);
        #[cfg(feature = "gpu")]
        if need_upgrade {
            self.upgrade_presenter_to_wgpu();
        }
        #[cfg(not(feature = "gpu"))]
        let _ = need_upgrade;
        self.pacing.mark_present_activity(now);
        self.sync_window_cursor_and_pointer_lock();
        self.sync_ime_only();
        let pending_resize = self.pacing.has_pending_resize();
        self.platform.sync_a11y_if_ready(
            &mut self.session,
            &mut self.ime_focus.a11y_dirty,
            pending_resize,
        );
        self.platform.refresh_title(
            &mut self.hooks,
            &self.session,
            self.pacing.last_resize_event(),
            frame_start.elapsed().as_micros(),
        );
    }

    #[cfg(feature = "gpu")]
    fn upgrade_presenter_to_wgpu(&mut self) {
        match self
            .platform
            .try_upgrade_presenter_to_wgpu(&self.session, self.options().pacing_mode)
        {
            Some(true) => {
                self.pacing.reset_wgpu_upgrade_state();
                self.session.last_frame_damage.full_repaint = true;
                self.pacing.request_force_full_repaint();
            }
            Some(false) => {
                self.pacing.mark_wgpu_upgrade_failed();
            }
            None => {}
        }
    }

    pub(crate) fn is_occluded_or_zero_sized(&self) -> bool {
        self.ime_focus.visibility.is_hidden() || self.platform.is_minimized_or_zero_sized()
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
        let idle_since_input = now.duration_since(self.ime_focus.last_caret_activity);
        let occluded = self.is_occluded_or_zero_sized();
        let has_anim = !occluded
            && (matches!(poll.next_frame, NextFrame::Immediate)
                || self.hooks.has_active_animations(&self.session));
        let pacing = self.options().pacing_mode;
        let vsync_paced = self.platform.is_vsync_paced();
        let last_frame = self.pacing.last_frame();
        let anim_due = has_anim
            && (vsync_paced
                || pacing == FramePacingMode::Uncapped
                || now.duration_since(last_frame) >= interval);
        if !tick_requested && !occluded && (poll.needs_frame || anim_due) {
            self.platform.request_redraw();
        }
        let should_blink = !occluded
            && is_input_focused
            && self.ime_focus.visibility.is_focused()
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
            last_frame,
            interval,
            now,
        );
        let flow = merge_resize_control_flow(base_flow, self.pacing.resize_coalescer(), interval);
        let flow = merge_deadline_control_flow(
            flow,
            (!occluded)
                .then_some(self.pacing.deferred_redraw_at())
                .flatten(),
        );
        event_loop.set_control_flow(flow);
    }
}
