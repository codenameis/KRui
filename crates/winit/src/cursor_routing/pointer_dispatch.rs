//! Pointer, wheel, mouse button, focus, and touch event dispatch on `StandardWindowHost`.

use super::{should_skip_redundant_cursor_move, wheel_delta_to_logical};
use crate::frame_pacing::mouse_button_code;
use crate::window_loop::{StandardWindowHost, WindowEventHooks};
use krui_host_api::HostedApp;
use krui_ui_types::{PointerButton, TouchPhaseKind};
use winit::dpi::PhysicalPosition;
use winit::event::{MouseButton, MouseScrollDelta};

impl<A: HostedApp, H: WindowEventHooks<A>> StandardWindowHost<A, H> {
    pub(crate) fn queue_cursor_moved(&mut self, position: PhysicalPosition<f64>) {
        self.flush_pending_wheel();
        self.pointer.queue_cursor_pos(position);
    }

    pub(crate) fn queue_mouse_wheel(&mut self, delta: MouseScrollDelta) {
        self.flush_pending_cursor_move();
        let Some(next) = wheel_delta_to_logical(delta, self.session.scale_factor) else {
            return;
        };
        self.pointer.queue_wheel_delta(next);
    }

    pub(crate) fn flush_pending_cursor_move(&mut self) {
        if let Some(position) = self.pointer.take_pending_cursor_pos() {
            self.handle_cursor_moved(position);
        }
    }

    pub(crate) fn flush_pending_wheel(&mut self) {
        if let Some((dx, dy)) = self.pointer.take_pending_wheel_delta() {
            self.dispatch_wheel_delta(dx, dy);
        }
    }

    pub(crate) fn flush_pending_pointer_input(&mut self) {
        self.flush_pending_cursor_move();
        self.flush_pending_wheel();
    }

    pub(crate) fn handle_cursor_moved(&mut self, position: PhysicalPosition<f64>) {
        let logical = position.to_logical::<f32>(self.session.scale_factor);
        if !logical.x.is_finite() || !logical.y.is_finite() {
            return;
        }
        let cur_pos = (logical.x, logical.y);
        let (prev_pos, is_down, hook_captured) = self.pointer.begin_cursor_move(cur_pos);
        if self.pointer.is_locked() {
            return;
        }
        let pointer_captured = is_down || hook_captured;
        if should_skip_redundant_cursor_move(pointer_captured, prev_pos, cur_pos) {
            return;
        }
        let (mx, my) = cur_pos;
        let mods = self.pointer.mods;
        if hook_captured {
            if is_same_logical_pos(prev_pos, cur_pos) {
                return;
            }
            if self.hooks.on_pointer_moved(&mut self.session, mx, my, mods) {
                self.platform.request_redraw();
            }
            return;
        }
        if is_down {
            self.ime_focus.last_caret_activity = std::time::Instant::now();
        }
        let drag_changed = is_down
            && self
                .dispatch_app_input(crate::input_translate::pointer_drag(
                    crate::input_translate::PointerMoveInput { x: mx, y: my, mods },
                ))
                .handled;
        let hover_changed = self
            .dispatch_app_input(crate::input_translate::pointer_move(
                crate::input_translate::PointerMoveInput { x: mx, y: my, mods },
            ))
            .handled;
        let hook_changed = self.hooks.on_pointer_moved(&mut self.session, mx, my, mods);
        self.sync_window_cursor_and_pointer_lock();
        if drag_changed || hover_changed || hook_changed {
            self.platform.request_redraw();
        }
    }

    pub(crate) fn handle_cursor_left(&mut self) {
        self.flush_pending_pointer_input();
        if self.pointer.is_locked() {
            return;
        }
        if self
            .dispatch_app_input(crate::input_translate::pointer_leave())
            .handled
        {
            self.platform.request_redraw();
        }
        self.sync_window_cursor_and_pointer_lock();
    }

    pub(crate) fn dispatch_wheel_delta(&mut self, dx: f32, dy: f32) {
        if !dx.is_finite() || !dy.is_finite() {
            return;
        }
        let (mx, my) = self.pointer.cursor_pos;
        let mods = self.pointer.mods;
        if let Some(effect) = self
            .hooks
            .on_mouse_wheel(&mut self.session, mx, my, dy, mods)
        {
            self.drain_async_tasks_after_input();
            self.apply_hook_effect(Some(effect));
            return;
        }
        let outcome = self.dispatch_app_input(crate::input_translate::wheel(
            crate::input_translate::WheelInput {
                x: mx,
                y: my,
                dx,
                dy,
                mods,
            },
        ));
        self.drain_async_tasks_after_input();
        if outcome.handled {
            self.platform.request_redraw();
        }
    }

    fn try_route_button_to_hook(&mut self, code: u8, pressed: bool) -> ((f32, f32), bool) {
        let bit = button_capture_bit(code);
        let pos = self.pointer.cursor_pos;
        let (mx, my) = pos;
        let mods = self.pointer.mods;
        if pressed {
            if let Some(effect) =
                self.hooks
                    .on_pointer_button(&mut self.session, (mx, my), code, true, mods)
            {
                self.pointer.capture_hook_button(bit);
                self.apply_hook_effect(Some(effect));
                return (pos, true);
            }
            return (pos, false);
        }
        if !self.pointer.try_release_hook_button(bit) {
            return (pos, false);
        }
        if let Some(effect) =
            self.hooks
                .on_pointer_button(&mut self.session, (mx, my), code, false, mods)
        {
            self.apply_hook_effect(Some(effect));
            return (pos, true);
        }
        (pos, true)
    }

    pub(crate) fn handle_mouse_button(&mut self, button: MouseButton, pressed: bool) {
        self.flush_pending_pointer_input();
        let Some(code) = mouse_button_code(button) else {
            return;
        };
        let Some(ptr_btn) = PointerButton::from_code(code) else {
            return;
        };
        if pressed {
            self.ime_focus.last_caret_activity = std::time::Instant::now();
        }
        let ((mx, my), consumed) = self.try_route_button_to_hook(code, pressed);
        if consumed {
            self.drain_async_tasks_after_input();
            return;
        }
        if code == 0 {
            if pressed {
                self.handle_left_mouse_pressed();
            } else {
                self.handle_left_mouse_released();
            }
            self.sync_window_cursor_and_pointer_lock();
            return;
        }
        let now = self.now_ts();
        let mods = self.pointer.mods;
        drop(
            self.dispatch_app_input(crate::input_translate::pointer_button(
                crate::input_translate::PointerButtonInput {
                    x: mx,
                    y: my,
                    button: ptr_btn,
                    pressed,
                    mods,
                    now,
                },
            )),
        );
        self.drain_async_tasks_after_input();
        drop(self.hooks.on_tick(&mut self.session));
        self.sync_window_cursor_and_pointer_lock();
        self.sync_and_redraw();
    }

    pub(crate) fn handle_left_mouse_pressed(&mut self) {
        self.pointer.is_left_mouse_down = true;
        self.ime_focus.last_caret_activity = std::time::Instant::now();
        let now = self.now_ts();
        let (mx, my) = self.pointer.cursor_pos;
        let mods = self.pointer.mods;
        drop(
            self.dispatch_app_input(crate::input_translate::pointer_button(
                crate::input_translate::PointerButtonInput {
                    x: mx,
                    y: my,
                    button: PointerButton::Primary,
                    pressed: true,
                    mods,
                    now,
                },
            )),
        );
        self.drain_async_tasks_after_input();
        drop(self.hooks.on_tick(&mut self.session));
        self.sync_and_redraw();
    }

    pub(crate) fn handle_left_mouse_released(&mut self) {
        self.pointer.is_left_mouse_down = false;
        let (mx, my) = self.pointer.cursor_pos;
        let mods = self.pointer.mods;
        let now = self.now_ts();
        drop(
            self.dispatch_app_input(crate::input_translate::pointer_button(
                crate::input_translate::PointerButtonInput {
                    x: mx,
                    y: my,
                    button: PointerButton::Primary,
                    pressed: false,
                    mods,
                    now,
                },
            )),
        );
        self.drain_async_tasks_after_input();
        drop(self.hooks.on_tick(&mut self.session));
        self.sync_and_redraw();
    }

    pub(crate) fn handle_focus_change(&mut self, focused: bool) {
        self.flush_pending_pointer_input();
        self.ime_focus.visibility.set_focused(focused);
        if focused {
            self.ime_focus.last_caret_activity = std::time::Instant::now();
        } else if self.pointer.on_focus_lost() {
            drop(self.hooks.on_pointer_cancel(&mut self.session));
        }
        drop(self.dispatch_app_input(crate::input_translate::window_focus_changed(focused)));
        self.drain_async_tasks_after_input();
        self.sync_window_cursor_and_pointer_lock();
        self.sync_and_redraw();
    }

    pub(crate) fn handle_touch_event(&mut self, touch: winit::event::Touch) {
        self.flush_pending_pointer_input();
        let now = std::time::Instant::now();
        let dt = self.pointer.step_touch_dt(now);
        if !touch.location.x.is_finite() || !touch.location.y.is_finite() {
            return;
        }
        let scale = crate::session::sanitize_scale_f64(self.session.scale_factor);
        let mx = (touch.location.x / scale) as f32;
        let my = (touch.location.y / scale) as f32;
        if !mx.is_finite() || !my.is_finite() {
            return;
        }
        let phase = crate::frame_pacing::touch_phase_from_winit(touch.phase);
        if phase == TouchPhaseKind::Started {
            self.ime_focus.last_caret_activity = now;
        }
        drop(self.dispatch_app_input(crate::input_translate::touch(
            crate::input_translate::TouchInput {
                id: touch.id,
                phase,
                x: mx,
                y: my,
                dt_secs: dt,
            },
        )));
        self.drain_async_tasks_after_input();
        let tick_some = self.hooks.on_tick(&mut self.session).is_some();
        if tick_some {
            self.sync_and_redraw();
        } else {
            self.request_redraw_only();
        }
    }
}

#[inline]
pub(super) const fn button_capture_bit(code: u8) -> u8 {
    if code < 8 { 1u8 << code } else { 0 }
}

#[inline]
pub(super) fn is_same_logical_pos(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;
    use crate::frame_pacing::KruiWinitEvent;
    use crate::session::EngineSession;
    use crate::tray::WindowOptions;
    use krui_host_api::{
        FrameCommit, HostEnvPatch, HostInputEvent, ImeOutput, InputOutcome, PollOutcome,
    };
    use krui_scene::RenderBackendPreference;
    use krui_ui_types::{Size, Timestamp};
    use std::sync::{Arc, Mutex};
    use winit::event_loop::EventLoop;
    use winit::platform::windows::EventLoopBuilderExtWindows;

    struct NoopHooks;
    impl<A: HostedApp> WindowEventHooks<A> for NoopHooks {}

    type WheelLog = Arc<Mutex<Vec<(f32, f32, f32, f32)>>>;

    struct WheelRecordApp {
        wheels: WheelLog,
    }

    impl HostedApp for WheelRecordApp {
        fn set_waker(&mut self, _: Arc<dyn krui_ui_types::UiWaker>) {}
        fn resize(&mut self, _: Size, _: f32) {}
        fn configure(&mut self, _: HostEnvPatch) {}
        fn invalidate_damage(&mut self) {}
        fn trim_idle_memory(&mut self) {}
        fn poll(&mut self, _: Timestamp) -> PollOutcome {
            PollOutcome::default()
        }
        fn commit(&mut self, _: Timestamp, _: &mut FrameCommit) {}
        fn input(&mut self, event: HostInputEvent) -> InputOutcome {
            if let HostInputEvent::Wheel { x, y, dx, dy, .. } = event {
                self.wheels
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push((x, y, dx, dy));
            }
            InputOutcome::default()
        }
        fn semantics(&mut self) -> krui_a11y::AccessTree {
            krui_a11y::AccessTree {
                root_id: 0,
                focus_id: 0,
                nodes: Vec::new(),
            }
        }
        fn ime_output(&self) -> ImeOutput {
            ImeOutput::default()
        }
    }

    #[test]
    fn queued_wheel_flushes_at_prior_cursor_position_before_later_move() {
        let el = EventLoop::<KruiWinitEvent>::with_user_event()
            .with_any_thread(true)
            .build()
            .expect("test event loop");
        let wheels = Arc::new(Mutex::new(Vec::new()));
        let session = EngineSession::new(
            WheelRecordApp {
                wheels: Arc::clone(&wheels),
            },
            640,
            480,
            RenderBackendPreference::ForceTinySkia,
        );
        let mut host = StandardWindowHost::new(
            "wheel-order-test",
            session,
            NoopHooks,
            WindowOptions::default(),
            el.create_proxy(),
            std::time::Instant::now(),
        );
        host.queue_cursor_moved(PhysicalPosition::new(100.0, 100.0));
        host.queue_mouse_wheel(MouseScrollDelta::LineDelta(0.0, -1.0));
        host.queue_cursor_moved(PhysicalPosition::new(500.0, 500.0));
        host.flush_pending_pointer_input();

        let recorded = wheels.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert_eq!(recorded, vec![(100.0, 100.0, 0.0, -40.0)]);
    }
}
