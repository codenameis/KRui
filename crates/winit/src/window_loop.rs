//! Desktop `winit` window event loop (`EventLoop::<KruiWinitEvent>`), `UiWaker` registration,
//! `softbuffer` CPU fallback presenter, and live `accesskit_winit::Adapter` integration.

mod app_handler;
pub(crate) mod host;
mod pointer_dispatch;
#[cfg(test)]
mod tests;

use crate::EngineSession;
pub use crate::frame_pacing::{
    AnimationActivity, CARET_BLINK_IDLE_TIMEOUT, CaretBlinkState, IdlePacingInput, KruiWinitEvent,
    ResizeCoalescer, WindowEventHooks, compute_paced_idle_control_flow, key_info_from_logical_key,
    key_info_from_winit, monitor_refresh_interval, touch_phase_from_winit,
};
use crate::frame_pacing::{
    IdleRedrawQuery, RetryBackoff, decide_idle_redraw, merge_deadline_control_flow,
    merge_resize_control_flow,
};
use crate::softbuffer_presenter::DesktopWindowPresenter;
pub(crate) use host::StandardWindowHost;
use krui_host_api::{
    ClipboardRequest, ColdBudget, HostInputEvent, HostedApp, InputOutcome, NextFrame,
    PlatformOutput, PollOutcome,
};
use krui_ui_types::Timestamp;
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
            NextFrame::Idle | NextFrame::Active => None,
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
        if poll.needs_frame || matches!(poll.next_frame, NextFrame::Active) {
            self.pacing.mark_needs_ui_commit();
        }
        poll
    }

    pub(crate) fn dispatch_app_input(&mut self, event: HostInputEvent) -> InputOutcome {
        let presented_at = self.session.last_compose.presented_at;
        self.session.app_mut().note_presented(presented_at);
        let mut outcome = self.session.app_mut().input(event);
        let had_clipboard = !matches!(outcome.platform.clipboard, ClipboardRequest::None);
        let platform = std::mem::take(&mut outcome.platform);
        let newly_a11y = self.absorb_platform_output(platform);
        if newly_a11y || had_clipboard {
            outcome.needs_frame = true;
        }
        if outcome.handled || outcome.needs_frame {
            self.pacing.mark_needs_ui_commit();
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
            self.pacing.mark_needs_ui_commit();
        }
        let dt = self.pacing.step_frame_dt(now);
        let frame_start = Instant::now();
        let force_full = self.pacing.take_force_full_repaint();
        let hook_anim = self.hooks.has_active_animations(&self.session);
        let compose_only = !force_full
            && !hook_anim
            && !self.pacing.needs_ui_commit()
            && (self.session.last_compose.active_anims
                || self.session.last_compose.pending_glyphs
                || self.session.last_compose.needs_retry());
        if compose_only {
            let now_ts = self.now_ts();
            let was_active_anims = self.session.last_compose.active_anims;
            let _ = self.platform.compose_only_frame(&mut self.session, now_ts);
            if self.session.last_compose.was_presented() {
                self.pacing.mark_present_activity(
                    Instant::now(),
                    self.platform.has_reported_refresh_rate(),
                );
                if was_active_anims || self.session.last_compose.active_anims {
                    self.session.last_platform.ime = self.session.app().ime_output();
                    self.sync_ime_only();
                    self.ime_focus.a11y_dirty = true;
                    let pending_resize = self.pacing.has_pending_resize();
                    self.platform.sync_a11y_if_ready(
                        &mut self.session,
                        &mut self.ime_focus.a11y_dirty,
                        pending_resize,
                    );
                }
            }
            self.platform.refresh_title(
                &mut self.hooks,
                &self.session,
                self.pacing.last_resize_event(),
                frame_start.elapsed().as_micros(),
            );
            return;
        }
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
        let (next_frame, deferred_due) = self.present_and_sync_frame(frame_start);
        if deferred_due {
            self.pacing.mark_needs_ui_commit();
            self.platform.request_redraw();
        } else if self.session.last_compose.was_presented()
            && !matches!(next_frame, NextFrame::Active)
        {
            self.pacing.clear_needs_ui_commit();
        }
    }

    fn present_and_sync_frame(&mut self, frame_start: Instant) -> (NextFrame, bool) {
        let now_ts = self.now_ts();
        let now = Instant::now();
        let (need_upgrade, next_frame, platform) =
            self.platform.present_frame(&mut self.session, now_ts);
        let _ = self.absorb_platform_output(platform);
        let deferred_due = self.absorb_next_frame(next_frame, now_ts, now);
        #[cfg(feature = "gpu")]
        if need_upgrade {
            self.upgrade_presenter_to_wgpu();
        }
        #[cfg(not(feature = "gpu"))]
        let _ = need_upgrade;
        if self.session.last_compose.was_presented() {
            self.pacing
                .mark_present_activity(now, self.platform.has_reported_refresh_rate());
        }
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
        (next_frame, deferred_due)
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
            && (matches!(poll.next_frame, NextFrame::Active)
                || self.session.last_compose.pending_glyphs
                || self.session.last_compose.active_anims
                || self.session.last_compose.needs_retry()
                || self.hooks.has_active_animations(&self.session));
        let mut cold_pending = false;
        if !occluded && !has_anim && !poll.needs_frame {
            let cold = self.session.app_mut().run_cold(ColdBudget::idle());
            cold_pending = cold.has_pending;
            if cold.needs_frame {
                self.pacing.mark_needs_ui_commit();
                self.platform.request_redraw();
            }
        }
        let pacing = self.options().pacing_mode;
        let vsync_paced = self.platform.is_vsync_paced();
        let last_frame = self.pacing.last_frame();
        let retrying = self.session.last_compose.needs_retry();
        let eff_interval = if retrying {
            self.session.retry_interval(interval)
        } else {
            interval
        };
        let decision = decide_idle_redraw(IdleRedrawQuery {
            poll_needs_frame: poll.needs_frame,
            vsync_paced,
            animation: if has_anim {
                AnimationActivity::Active
            } else {
                AnimationActivity::Idle
            },
            retry: if retrying {
                RetryBackoff::Active
            } else {
                RetryBackoff::Inactive
            },
            pacing,
            elapsed_since_last: now.duration_since(last_frame),
            eff_interval,
        });
        if !tick_requested && !occluded && decision.request_redraw {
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
                pacing: decision.effective_pacing,
                monitor_interval: eff_interval,
                now,
            }),
            decision.effective_pacing,
            has_anim,
            last_frame,
            eff_interval,
            now,
        );
        let flow = merge_resize_control_flow(base_flow, self.pacing.resize_coalescer(), interval);
        let flow = merge_deadline_control_flow(
            flow,
            (!occluded)
                .then_some(self.pacing.deferred_redraw_at())
                .flatten(),
        );
        let flow = merge_deadline_control_flow(
            flow,
            (!occluded && cold_pending).then_some(now + interval),
        );
        let flow = merge_deadline_control_flow(flow, self.pacing.idle_trim_deadline());
        event_loop.set_control_flow(flow);
    }
}

impl<A: HostedApp, H: WindowEventHooks<A>> StandardWindowHost<A, H> {
    pub(crate) fn sync_and_redraw(&mut self) {
        self.pacing.mark_needs_ui_commit();
        self.sync_ime_only();
        self.request_redraw_only();
    }

    pub(crate) fn drain_async_tasks_after_input(&mut self) {
        drop(self.poll_and_absorb(Instant::now()));
        let _ = self.hooks.on_turn_flush(&mut self.session);
    }

    #[inline]
    pub(crate) fn request_redraw_only(&self) {
        if self.is_occluded_or_zero_sized() {
            return;
        }
        self.platform.request_redraw();
    }

    pub(crate) fn apply_resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            #[cfg(feature = "gpu")]
            self.pacing.reset_wgpu_upgrade_state();
            self.session
                .set_physical_size(width, height, self.session.scale_factor);
            self.pacing.mark_needs_ui_commit();
            self.platform.resize_presenter(width, height);
        }
    }

    pub(crate) fn update_caret_blink(&mut self, now: Instant) -> bool {
        if !self.session.last_platform.focused_input_present {
            return false;
        }
        let idle = now.duration_since(self.ime_focus.last_caret_activity);
        let focused = self.ime_focus.visibility.is_focused();
        let blink_on = if focused && idle < crate::CARET_BLINK_IDLE_TIMEOUT {
            (idle.as_millis() / 500).is_multiple_of(2)
        } else {
            focused
        };
        if self
            .dispatch_app_input(crate::input_translate::set_caret_visible(blink_on))
            .handled
            && !self.session.last_compose.needs_retry()
        {
            self.platform.request_redraw();
        }
        true
    }

    pub(crate) fn handle_coalesced_resize(&mut self, width: u32, height: u32) {
        if self.pacing.queue_resize(width, height, Instant::now()) {
            self.request_redraw_only();
        }
    }

    pub(crate) fn sync_window_cursor_and_pointer_lock(&mut self) {
        let focused = self.ime_focus.visibility.is_focused();
        let want_lock = focused && self.session.last_platform.pointer_state.is_locked();
        let next_cursor = self.session.last_platform.cursor;
        self.platform.sync_cursor_and_pointer_lock(
            &mut self.pointer,
            crate::window_loop::host::CursorLockSyncSpec {
                focused,
                want_lock,
                next_cursor,
            },
        );
    }

    pub(crate) fn handle_device_mouse_motion(&mut self, dx: f64, dy: f64) {
        if !self.ime_focus.visibility.is_focused() || !self.pointer.is_locked() {
            return;
        }
        let (fx, fy) = (dx as f32, dy as f32);
        if !fx.is_finite() || !fy.is_finite() {
            return;
        }
        let mods = self.pointer.mods;
        let outcome = self.dispatch_app_input(crate::input_translate::relative_pointer_motion(
            fx, fy, mods,
        ));
        if outcome.needs_frame {
            self.platform.request_redraw();
        }
    }
}

pub(super) fn present_scene_and_check_upgrade<A: HostedApp>(
    session: &mut EngineSession<A>,
    presenter: &mut Option<DesktopWindowPresenter>,
    now: Timestamp,
) -> (bool, NextFrame, krui_host_api::PlatformOutput) {
    session.present_frame(now, |renderer, commit, dirty, shifts| {
        let input = krui_renderer::CompositorSceneInput {
            scene: &commit.scene,
            layers: &commit.layers,
            anims: &commit.anims,
            now,
        };
        if let Some(presenter) = presenter {
            // [Domain Why]: Hold the previous presented frame until device/surface recovery finishes (I7).
            if presenter.needs_prewarm() {
                presenter.prewarm();
                return (
                    false,
                    krui_renderer::ComposeOutcome {
                        presented_at: now,
                        readiness: krui_renderer::SurfaceReadiness::NeedsPrewarm,
                        status: krui_renderer::PresentStatus::Deferred,
                        ..krui_renderer::ComposeOutcome::default()
                    },
                );
            }
            #[cfg(feature = "gpu")]
            let is_softbuffer = presenter.is_softbuffer();
            #[cfg(feature = "gpu")]
            let present_start = Instant::now();
            let outcome = presenter.present_scene_with_anims_damaged(input, dirty, shifts);
            let presented = outcome.was_presented();
            #[cfg(feature = "gpu")]
            let upgrade = if presented && is_softbuffer {
                let present_us = present_start.elapsed().as_micros();
                renderer.observe_external_cpu_frame(&commit.scene, present_us);
                renderer.poll_gpu_upgrade()
            } else {
                false
            };
            #[cfg(not(feature = "gpu"))]
            let upgrade = {
                let _ = (presented, renderer);
                false
            };
            (upgrade, outcome)
        } else {
            let outcome = renderer.compose_scene_with_anims_damaged(input, dirty, shifts);
            (false, outcome)
        }
    })
}

pub(super) fn compose_only_and_check_upgrade<A: HostedApp>(
    session: &mut EngineSession<A>,
    presenter: &mut Option<DesktopWindowPresenter>,
    now: Timestamp,
) -> bool {
    session.compose_only_frame(now, |renderer, commit, ts| {
        let input = krui_renderer::CompositorSceneInput {
            scene: &commit.scene,
            layers: &commit.layers,
            anims: &commit.anims,
            now: ts,
        };
        if let Some(presenter) = presenter {
            if presenter.needs_prewarm() {
                presenter.prewarm();
                return (
                    false,
                    krui_renderer::ComposeOutcome {
                        presented_at: ts,
                        readiness: krui_renderer::SurfaceReadiness::NeedsPrewarm,
                        status: krui_renderer::PresentStatus::Deferred,
                        ..krui_renderer::ComposeOutcome::default()
                    },
                );
            }
            (
                false,
                presenter.present_scene_with_anims_damaged(input, &[], &[]),
            )
        } else {
            (
                false,
                renderer.compose_scene_with_anims_damaged(input, &[], &[]),
            )
        }
    })
}

pub(super) fn sync_a11y_tree_if_ready<A: HostedApp>(
    session: &mut EngineSession<A>,
    a11y_adapter: &mut Option<accesskit_winit::Adapter>,
    a11y_dirty: &mut bool,
    has_pending_resize: bool,
) {
    if let Some(adapter) = a11y_adapter
        && *a11y_dirty
        && !has_pending_resize
        && !session.last_platform.ime.state.has_preedit()
    {
        adapter.update_if_active(|| session.app_mut().semantics().into_accesskit_update());
        *a11y_dirty = false;
    }
}

pub(super) fn refresh_window_title<A: HostedApp, H: WindowEventHooks<A>>(
    hooks: &mut H,
    session: &EngineSession<A>,
    title_target: Option<(&Arc<Window>, &mut String)>,
    last_resize_event: Option<Instant>,
    (frame_us, reload_count): (u128, u64),
) {
    if last_resize_event.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(120)) {
        return;
    }
    if let Some(new_title) = hooks.on_after_frame(session, frame_us, reload_count)
        && let Some((win, last_title)) = title_target
        && new_title != *last_title
    {
        win.set_title(&new_title);
        *last_title = new_title;
    }
}
