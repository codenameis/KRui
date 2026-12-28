//! Pointer routing helpers for `StandardWindowHost` (pointer capture bezel mapping,
//! `CursorLeft`, multi-click timestamps, mouse wheel, and drag release).

mod pointer_dispatch;
#[cfg(test)]
use pointer_dispatch::button_capture_bit;
use pointer_dispatch::is_same_logical_pos;

use crate::frame_pacing::apply_window_cursor;
use crate::ime_adapter::sync_window_ime_cursor_area_cached_with_offset;
use crate::window_loop::{StandardWindowHost, WindowEventHooks};
use krui_host_api::{HostInputEvent, HostedApp};
use std::time::Instant;
use winit::event::MouseScrollDelta;
use winit::window::CursorGrabMode;

pub(crate) const WHEEL_LINE_STEP_PX: f32 = 40.0;

#[inline]
pub(crate) fn wheel_delta_to_logical(
    delta: MouseScrollDelta,
    scale_factor: f64,
) -> Option<(f32, f32)> {
    if !scale_factor.is_finite() || scale_factor <= 0.0 {
        return None;
    }
    let (dx, dy) = match delta {
        MouseScrollDelta::LineDelta(x, y) => (x * WHEEL_LINE_STEP_PX, y * WHEEL_LINE_STEP_PX),
        MouseScrollDelta::PixelDelta(pos) => {
            let l = pos.to_logical::<f32>(scale_factor);
            (l.x, l.y)
        }
    };
    (dx.is_finite() && dy.is_finite()).then_some((dx, dy))
}

#[inline]
pub(crate) fn accumulate_wheel_delta(pending: Option<(f32, f32)>, next: (f32, f32)) -> (f32, f32) {
    match pending {
        Some((px, py)) => (px + next.0, py + next.1),
        None => next,
    }
}

#[inline]
pub(crate) fn should_skip_redundant_cursor_move(
    pointer_captured: bool,
    prev_pos: (f32, f32),
    cur_pos: (f32, f32),
) -> bool {
    !pointer_captured && is_same_logical_pos(prev_pos, cur_pos)
}

impl<A: HostedApp, H: WindowEventHooks<A>> StandardWindowHost<A, H> {
    fn current_ime_content_origin(&self) -> (f32, f32) {
        (0.0, 0.0)
    }

    pub(crate) fn sync_ime_only(&mut self) {
        let offset = self.current_ime_content_origin();
        if let Some(win) = &self.window {
            sync_window_ime_cursor_area_cached_with_offset(
                win,
                &self.session.last_platform.ime,
                &mut self.ime_cache,
                offset,
            );
        }
    }

    pub(crate) fn sync_and_redraw(&mut self) {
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
        if let Some(win) = &self.window {
            win.request_redraw();
        }
    }

    pub(crate) fn apply_resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            #[cfg(feature = "gpu")]
            {
                self.wgpu_upgrade_state = crate::window_loop::host::WgpuUpgradeState::Idle;
            }
            self.session
                .set_physical_size(width, height, self.session.scale_factor);
            if let Some(presenter) = &mut self.presenter {
                presenter.resize(width, height);
            }
        }
    }

    pub(crate) fn update_caret_blink(&mut self, now: Instant) -> bool {
        let is_input_focused = self.session.last_platform.focused_input_present;
        if !is_input_focused {
            return false;
        }
        let idle = now.duration_since(self.last_caret_activity);
        let blink_on = if self.visibility.is_focused() && idle < crate::CARET_BLINK_IDLE_TIMEOUT {
            (idle.as_millis() / 500).is_multiple_of(2)
        } else {
            self.visibility.is_focused()
        };
        if self
            .dispatch_app_input(HostInputEvent::SetCaretVisible(blink_on))
            .handled
        {
            if let Some(win) = &self.window {
                win.request_redraw();
            }
        }
        true
    }

    pub(crate) fn handle_coalesced_resize(&mut self, width: u32, height: u32) {
        let now = Instant::now();
        self.resize_coalescer.queue(width, height);
        self.last_resize_event = Some(now);
        if self
            .resize_coalescer
            .is_due(now, self.cached_monitor_interval)
        {
            self.request_redraw_only();
        }
    }

    pub(crate) fn sync_window_cursor_and_pointer_lock(&mut self) {
        let want_lock =
            self.visibility.is_focused() && self.session.last_platform.pointer_state.is_locked();
        if self.pointer_lock == crate::window_loop::host::PointerLockState::PendingUngrab
            && !want_lock
            && self.visibility.is_focused()
        {
            if let Some(win) = &self.window {
                if win.set_cursor_grab(CursorGrabMode::None).is_ok() {
                    self.pointer_lock = crate::window_loop::host::PointerLockState::Inactive;
                }
            }
        }
        if want_lock != self.pointer_lock.is_locked() {
            if let Some(win) = &self.window {
                if want_lock {
                    let grab_ok = win
                        .set_cursor_grab(CursorGrabMode::Locked)
                        .or_else(|_| win.set_cursor_grab(CursorGrabMode::Confined))
                        .is_ok();
                    self.pointer_lock = if grab_ok {
                        crate::window_loop::host::PointerLockState::Locked
                    } else {
                        crate::window_loop::host::PointerLockState::Inactive
                    };
                    win.set_cursor_visible(!grab_ok);
                } else {
                    let ok = win.set_cursor_grab(CursorGrabMode::None).is_ok();
                    self.pointer_lock = if ok {
                        crate::window_loop::host::PointerLockState::Inactive
                    } else {
                        crate::window_loop::host::PointerLockState::PendingUngrab
                    };
                    win.set_cursor_visible(true);
                }
            }
        }
        let next_cursor = self.session.last_platform.cursor;
        if !self.pointer_lock.is_locked() && next_cursor != self.current_cursor_style {
            self.current_cursor_style = next_cursor;
            if let Some(win) = &self.window {
                apply_window_cursor(win, next_cursor, false);
            }
        }
    }

    pub(crate) fn handle_device_mouse_motion(&mut self, dx: f64, dy: f64) {
        if !self.visibility.is_focused() || !self.pointer_lock.is_locked() {
            return;
        }
        let (fx, fy) = (dx as f32, dy as f32);
        if !fx.is_finite() || !fy.is_finite() {
            return;
        }
        let outcome = self.dispatch_app_input(HostInputEvent::RelativePointerMotion {
            dx: fx,
            dy: fy,
            mods: self.mods,
        });
        if outcome.needs_frame {
            if let Some(win) = &self.window {
                win.request_redraw();
            }
        }
    }

    pub(crate) fn map_logical_point_to_tree(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        Some((x, y))
    }

    pub(crate) fn map_cursor_to_tree(&self) -> Option<(f32, f32)> {
        self.map_logical_point_to_tree(self.cursor_pos.0, self.cursor_pos.1)
    }

    #[inline]
    pub(crate) fn hook_has_pointer_capture(&self) -> bool {
        self.hook_pointer_buttons != 0
    }

    pub(crate) fn map_cursor_for_capture_state(&self, hook_captured: bool) -> Option<(f32, f32)> {
        if hook_captured || self.session.last_platform.pointer_state.is_captured() {
            return Some(self.cursor_pos);
        }
        self.map_cursor_to_tree()
    }

    pub(crate) fn map_cursor_for_capture_or_hover(&self) -> Option<(f32, f32)> {
        self.map_cursor_for_capture_state(self.hook_has_pointer_capture())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        accumulate_wheel_delta, button_capture_bit, is_same_logical_pos,
        should_skip_redundant_cursor_move, wheel_delta_to_logical, WHEEL_LINE_STEP_PX,
    };
    use crate::frame_pacing::WindowEventHooks;
    use crate::session::EngineSession;
    use krui_core::CoreApp;
    use krui_scene::RenderBackendPreference;
    use krui_signals::{ReactiveSession, Signal};
    use winit::event::MouseScrollDelta;

    struct CancelHook(bool, Signal<i32>);

    impl WindowEventHooks<CoreApp> for CancelHook {
        fn on_pointer_cancel(
            &mut self,
            _session: &mut EngineSession<CoreApp>,
        ) -> Option<Option<String>> {
            self.0 = true;
            self.1.set(42);
            Some(None)
        }
    }

    #[test]
    fn button_capture_bit_tracks_press_and_release_independently() {
        let mut mask = 0u8;
        mask |= button_capture_bit(0);
        mask |= button_capture_bit(2);
        assert_eq!(mask, 0b101);
        mask &= !button_capture_bit(0);
        assert_eq!(mask, 0b100);
        mask &= !button_capture_bit(2);
        assert_eq!(mask, 0);
        assert_eq!(button_capture_bit(9), 0);
    }

    #[test]
    fn hook_cancel_and_reactive_session_enter_update_session_signal() {
        let core = CoreApp::new_isolated();
        let rs = core.reactive_session().clone();
        let mut session =
            EngineSession::new(core, 320, 240, RenderBackendPreference::ForceTinySkia);
        let sig = rs.enter(|| Signal::new(1));
        let outer = ReactiveSession::new();
        let mut hook = CancelHook(false, sig);
        let res = outer.enter(|| rs.enter(|| hook.on_pointer_cancel(&mut session)));
        assert_eq!(res, Some(None));
        assert!(hook.0);
        assert_eq!(rs.enter(|| sig.get()), 42);
    }

    #[test]
    fn same_logical_pos_suppresses_zero_delta_moves() {
        assert!(is_same_logical_pos((100.0, 200.0), (100.0, 200.0)));
        assert!(!is_same_logical_pos((100.0, 200.0), (100.5, 200.0)));
    }

    #[test]
    fn wheel_line_step_and_coalescing_helpers_behave_expectedly() {
        assert!((WHEEL_LINE_STEP_PX - 40.0).abs() < f32::EPSILON);
        let d1 = wheel_delta_to_logical(MouseScrollDelta::LineDelta(0.0, -3.0), 1.0)
            .expect("valid wheel delta");
        assert_eq!(d1, (0.0, -120.0));
        assert_eq!(
            wheel_delta_to_logical(MouseScrollDelta::LineDelta(f32::NAN, 1.0), 1.0),
            None
        );
        assert_eq!(
            wheel_delta_to_logical(MouseScrollDelta::LineDelta(0.0, 1.0), 0.0),
            None
        );
        assert_eq!(
            wheel_delta_to_logical(MouseScrollDelta::LineDelta(0.0, f32::INFINITY), 1.0),
            None
        );
        let d2 = accumulate_wheel_delta(Some(d1), (0.0, -40.0));
        assert_eq!(d2, (0.0, -160.0));
        assert!(should_skip_redundant_cursor_move(
            false,
            (50.0, 60.0),
            (50.0, 60.0)
        ));
        assert!(!should_skip_redundant_cursor_move(
            true,
            (50.0, 60.0),
            (50.0, 60.0)
        ));
    }
}
