//! Pointer routing helpers for `StandardWindowHost` (pointer capture bezel mapping,
//! `CursorLeft`, multi-click timestamps, mouse wheel, and drag release).

use crate::ime_adapter::sync_window_ime_cursor_area_cached_with_offset;
use crate::window_helpers::{apply_window_cursor, mouse_button_code};
use crate::window_loop::{StandardWindowHost, WindowEventHooks};
use std::time::Instant;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{MouseButton, MouseScrollDelta};
use winit::window::CursorGrabMode;

pub(crate) const WHEEL_LINE_STEP_PX: f32 = 40.0;

#[inline]
pub(crate) fn wheel_delta_to_logical(delta: MouseScrollDelta, scale_factor: f64) -> (f32, f32) {
    match delta {
        MouseScrollDelta::LineDelta(x, y) => (x * WHEEL_LINE_STEP_PX, y * WHEEL_LINE_STEP_PX),
        MouseScrollDelta::PixelDelta(pos) => {
            let l = pos.to_logical::<f32>(scale_factor);
            (l.x, l.y)
        }
    }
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

impl<H: WindowEventHooks> StandardWindowHost<H> {
    fn current_ime_content_origin(&self) -> (f32, f32) {
        #[cfg(all(feature = "preview", debug_assertions))]
        {
            self.hot_reloader
                .as_ref()
                .and_then(|w| w.device_frame())
                .map_or((0.0, 0.0), |f| f.content_origin())
        }
        #[cfg(not(all(feature = "preview", debug_assertions)))]
        {
            (0.0, 0.0)
        }
    }

    pub(crate) fn sync_ime_only(&mut self) {
        let offset = self.current_ime_content_origin();
        if let Some(win) = &self.window {
            sync_window_ime_cursor_area_cached_with_offset(
                win,
                &self.session.tree,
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
        self.session.reactive_session.enter(|| {
            let _ = krui_signals::poll_async_tasks();
        });
    }

    #[inline]
    pub(crate) fn request_redraw_only(&self) {
        if let Some(win) = &self.window {
            win.request_redraw();
        }
    }

    pub(crate) fn apply_resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            let logical =
                PhysicalSize::new(width, height).to_logical::<u32>(self.session.scale_factor);
            self.session.width = logical.width.max(1);
            self.session.height = logical.height.max(1);
            if let Some(presenter) = &mut self.presenter {
                presenter.resize(width, height);
            }
        }
    }

    pub(crate) fn update_caret_blink(&mut self, now: Instant) -> bool {
        let is_input_focused = self.session.tree.focused_input_rect().is_some();
        if !is_input_focused {
            return false;
        }
        let idle = now.duration_since(self.last_caret_activity);
        let blink_on = if self.visibility.is_focused() && idle < crate::CARET_BLINK_IDLE_TIMEOUT {
            (idle.as_millis() / 500).is_multiple_of(2)
        } else {
            self.visibility.is_focused()
        };
        if self.session.tree.set_caret_visible(blink_on) {
            if let Some(win) = &self.window {
                win.request_redraw();
            }
        }
        true
    }

    pub(crate) fn handle_coalesced_resize(&mut self, width: u32, height: u32) {
        self.resize_coalescer.queue(width, height);
        self.last_resize_event = Some(Instant::now());
        self.request_redraw_only();
    }
    pub(crate) fn sync_window_cursor_and_pointer_lock(&mut self) {
        let want_lock =
            self.visibility.is_focused() && self.session.tree.pointer_lock_node().is_some();
        if want_lock != self.pointer_lock_active {
            self.pointer_lock_active = want_lock;
            if let Some(win) = &self.window {
                if want_lock {
                    if win.set_cursor_grab(CursorGrabMode::Locked).is_err() {
                        let _ = win.set_cursor_grab(CursorGrabMode::Confined);
                    }
                    win.set_cursor_visible(false);
                } else {
                    let _ = win.set_cursor_grab(CursorGrabMode::None);
                    win.set_cursor_visible(true);
                }
            }
        }
        let next_cursor = self.session.tree.hovered_cursor_kind();
        if !self.pointer_lock_active && next_cursor != self.current_cursor_kind {
            self.current_cursor_kind = next_cursor;
            if let Some(win) = &self.window {
                apply_window_cursor(win, next_cursor, false);
            }
        }
    }

    pub(crate) fn handle_device_mouse_motion(&mut self, dx: f64, dy: f64) {
        if !self.visibility.is_focused() || !self.pointer_lock_active {
            return;
        }
        let mods = self.mods;
        let tree = &mut self.session.tree;
        if self
            .session
            .reactive_session
            .enter(|| tree.dispatch_relative_pointer_motion(dx as f32, dy as f32, mods))
        {
            if let Some(win) = &self.window {
                win.request_redraw();
            }
        }
    }
    pub(crate) fn map_logical_point_to_tree(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        #[cfg(all(feature = "preview", debug_assertions))]
        if let Some(frame) = self.hot_reloader.as_ref().and_then(|w| w.device_frame()) {
            return frame.map_window_to_screen_point(x, y);
        }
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
        if hook_captured || self.session.tree.captured_pointer_node().is_some() {
            #[cfg(all(feature = "preview", debug_assertions))]
            if let Some(frame) = self.hot_reloader.as_ref().and_then(|w| w.device_frame()) {
                return Some(
                    frame
                        .map_window_to_screen_point_unclamped(self.cursor_pos.0, self.cursor_pos.1),
                );
            }
            return Some(self.cursor_pos);
        }
        self.map_cursor_to_tree()
    }

    pub(crate) fn map_cursor_for_capture_or_hover(&self) -> Option<(f32, f32)> {
        self.map_cursor_for_capture_state(self.hook_has_pointer_capture())
    }

    pub(crate) fn queue_cursor_moved(&mut self, position: PhysicalPosition<f64>) {
        self.pending_cursor_pos = Some(position);
    }

    pub(crate) fn queue_mouse_wheel(&mut self, delta: MouseScrollDelta) {
        self.flush_pending_cursor_move();
        let next = wheel_delta_to_logical(delta, self.session.scale_factor);
        self.pending_wheel_delta = Some(accumulate_wheel_delta(self.pending_wheel_delta, next));
    }

    pub(crate) fn flush_pending_cursor_move(&mut self) {
        if let Some(position) = self.pending_cursor_pos.take() {
            self.handle_cursor_moved(position);
        }
    }

    pub(crate) fn flush_pending_wheel(&mut self) {
        if let Some((dx, dy)) = self.pending_wheel_delta.take() {
            self.dispatch_wheel_delta(dx, dy);
        }
    }

    pub(crate) fn flush_pending_pointer_input(&mut self) {
        self.flush_pending_cursor_move();
        self.flush_pending_wheel();
    }

    pub(crate) fn handle_cursor_moved(&mut self, position: PhysicalPosition<f64>) {
        let prev_pos = self.cursor_pos;
        let logical = position.to_logical::<f32>(self.session.scale_factor);
        self.cursor_pos = (logical.x, logical.y);
        if self.pointer_lock_active {
            return;
        }
        let hook_captured = self.hook_has_pointer_capture();
        let pointer_captured = self.is_left_mouse_down || hook_captured;
        if should_skip_redundant_cursor_move(pointer_captured, prev_pos, self.cursor_pos) {
            return;
        }
        let mapped = self.map_cursor_for_capture_state(hook_captured);
        let rs = self.session.reactive_session.clone();
        if hook_captured {
            if is_same_logical_pos(prev_pos, self.cursor_pos) {
                return;
            }
            let hook_changed = mapped.is_some_and(|(mx, my)| {
                rs.enter(|| {
                    self.hooks
                        .on_pointer_moved(&mut self.session, mx, my, self.mods)
                })
            });
            if hook_changed {
                if let Some(win) = &self.window {
                    win.request_redraw();
                }
            }
            return;
        }
        let is_down = self.is_left_mouse_down;
        if is_down {
            self.last_caret_activity = std::time::Instant::now();
        }
        let mods = self.mods;
        let tree = &mut self.session.tree;
        let (drag_changed, hover_changed) = rs.enter(|| {
            let drag = is_down && mapped.is_some_and(|(mx, my)| tree.dispatch_pointer_drag(mx, my));
            let hover = match mapped {
                Some((mx, my)) => tree.dispatch_pointer_move_with_mods(mx, my, mods),
                None => tree.dispatch_pointer_move_with_mods(-10_000.0, -10_000.0, mods),
            };
            (drag, hover)
        });
        let hook_changed = mapped.is_some_and(|(mx, my)| {
            rs.enter(|| {
                self.hooks
                    .on_pointer_moved(&mut self.session, mx, my, self.mods)
            })
        });
        self.sync_window_cursor_and_pointer_lock();
        if drag_changed || hover_changed || hook_changed {
            if let Some(win) = &self.window {
                win.request_redraw();
            }
        }
    }

    pub(crate) fn handle_cursor_left(&mut self) {
        self.flush_pending_pointer_input();
        if self.pointer_lock_active {
            return;
        }
        let tree = &mut self.session.tree;
        if self
            .session
            .reactive_session
            .enter(|| tree.dispatch_pointer_leave())
        {
            if let Some(win) = &self.window {
                win.request_redraw();
            }
        }
        self.sync_window_cursor_and_pointer_lock();
    }

    pub(crate) fn dispatch_wheel_delta(&mut self, dx: f32, dy: f32) {
        if let Some((mx, my)) = self.map_cursor_to_tree() {
            let rs = self.session.reactive_session.clone();
            if let Some(hook_effect) = rs.enter(|| {
                self.hooks
                    .on_mouse_wheel(&mut self.session, mx, my, dy, self.mods)
            }) {
                self.drain_async_tasks_after_input();
                self.apply_hook_effect(Some(hook_effect));
                return;
            }
            let mods = self.mods;
            let tree = &mut self.session.tree;
            let wheel_changed = rs.enter(|| tree.dispatch_wheel(mx, my, dx, dy, mods));
            self.drain_async_tasks_after_input();
            if wheel_changed {
                if let Some(win) = &self.window {
                    win.request_redraw();
                }
            }
        }
    }

    fn try_route_button_to_hook(&mut self, code: u8, pressed: bool) -> (Option<(f32, f32)>, bool) {
        let bit = button_capture_bit(code);
        let rs = self.session.reactive_session.clone();
        if pressed {
            let pos = self.map_cursor_to_tree();
            if let Some((mx, my)) = pos {
                let eff = rs.enter(|| {
                    self.hooks
                        .on_pointer_button(&mut self.session, (mx, my), code, true, self.mods)
                });
                if let Some(hook_effect) = eff {
                    self.hook_pointer_buttons |= bit;
                    self.apply_hook_effect(Some(hook_effect));
                    return (pos, true);
                }
            }
            return (pos, false);
        }
        let was_hook = (self.hook_pointer_buttons & bit) != 0;
        self.hook_pointer_buttons &= !bit;
        let release_pos = if was_hook {
            self.map_cursor_for_capture_or_hover()
                .or(Some(self.cursor_pos))
        } else {
            self.map_cursor_for_capture_or_hover()
                .or_else(|| self.map_cursor_to_tree())
        };
        if let Some((mx, my)) = release_pos {
            let eff = rs.enter(|| {
                self.hooks
                    .on_pointer_button(&mut self.session, (mx, my), code, false, self.mods)
            });
            if let Some(hook_effect) = eff {
                self.apply_hook_effect(Some(hook_effect));
                return (release_pos, true);
            }
        }
        (release_pos, was_hook)
    }

    pub(crate) fn handle_mouse_button(&mut self, button: MouseButton, pressed: bool) {
        self.flush_pending_pointer_input();
        let Some(code) = mouse_button_code(button) else {
            return;
        };
        let Some(ptr_btn) = krui_core::PointerButton::from_code(code) else {
            return;
        };
        if pressed {
            self.last_caret_activity = std::time::Instant::now();
        }
        let (hook_pos, consumed) = self.try_route_button_to_hook(code, pressed);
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
        let timestamp_ms = self.epoch.elapsed().as_millis() as u64;
        if let Some((mx, my)) = hook_pos {
            let mods = self.mods;
            let tree = &mut self.session.tree;
            self.session.reactive_session.enter(|| {
                let _ = tree.dispatch_pointer_button(mx, my, ptr_btn, pressed, mods, timestamp_ms);
            });
            self.drain_async_tasks_after_input();
            let tick_effect = self.hooks.on_tick(&mut self.session);
            self.apply_hook_effect(tick_effect);
            self.sync_window_cursor_and_pointer_lock();
            self.sync_and_redraw();
        }
    }

    pub(crate) fn handle_left_mouse_pressed(&mut self) {
        self.is_left_mouse_down = true;
        self.last_caret_activity = std::time::Instant::now();
        let timestamp_ms = self.epoch.elapsed().as_millis() as u64;
        if let Some((mx, my)) = self.map_cursor_to_tree() {
            let mods = self.mods;
            let tree = &mut self.session.tree;
            self.session.reactive_session.enter(|| {
                let _ = tree.dispatch_pointer_button(
                    mx,
                    my,
                    krui_core::PointerButton::Primary,
                    true,
                    mods,
                    timestamp_ms,
                );
            });
            self.drain_async_tasks_after_input();
            let tick_effect = self.hooks.on_tick(&mut self.session);
            self.apply_hook_effect(tick_effect);
            self.sync_and_redraw();
        }
    }

    pub(crate) fn handle_left_mouse_released(&mut self) {
        self.is_left_mouse_down = false;
        let mods = self.mods;
        let released_at = self.map_cursor_for_capture_or_hover();
        let tree = &mut self.session.tree;
        self.session.reactive_session.enter(|| {
            if let Some((mx, my)) = released_at {
                let _ = tree.dispatch_pointer_button(
                    mx,
                    my,
                    krui_core::PointerButton::Primary,
                    false,
                    mods,
                    0,
                );
            } else {
                tree.end_pointer_drag();
            }
        });
        self.drain_async_tasks_after_input();
        let tick_effect = self.hooks.on_tick(&mut self.session);
        self.apply_hook_effect(tick_effect);
        self.sync_and_redraw();
    }

    pub(crate) fn handle_focus_change(&mut self, focused: bool) {
        self.flush_pending_pointer_input();
        self.visibility.set_focused(focused);
        if focused {
            self.last_caret_activity = std::time::Instant::now();
        } else {
            self.is_left_mouse_down = false;
            self.mods = krui_core::Mods::default();
            if self.hook_pointer_buttons != 0 {
                self.hook_pointer_buttons = 0;
                let rs = self.session.reactive_session.clone();
                let cancel_effect = rs.enter(|| self.hooks.on_pointer_cancel(&mut self.session));
                self.apply_hook_effect(cancel_effect);
            }
            let tree = &mut self.session.tree;
            self.session
                .reactive_session
                .enter(|| tree.dispatch_window_focus_lost());
        }
        let _ = self.session.tree.set_caret_visible(focused);
        self.sync_window_cursor_and_pointer_lock();
        self.sync_and_redraw();
    }

    pub(crate) fn handle_touch_event(&mut self, touch: winit::event::Touch) {
        self.flush_pending_pointer_input();
        let now = std::time::Instant::now();
        let dt = now
            .duration_since(self.last_touch_time)
            .as_secs_f32()
            .clamp(0.0001, 0.05);
        self.last_touch_time = now;
        let scale = self.session.scale_factor.max(1.0);
        let lx = (touch.location.x / scale) as f32;
        let ly = (touch.location.y / scale) as f32;
        let Some((mx, my)) = self.map_logical_point_to_tree(lx, ly) else {
            return;
        };
        let phase = crate::window_helpers::touch_phase_from_winit(touch.phase);
        if phase == krui_core::TouchPhaseKind::Started {
            self.last_caret_activity = now;
        }
        let tree = &mut self.session.tree;
        let clock = &mut self.session.clock;
        self.session.reactive_session.enter(|| {
            let _ = tree.dispatch_touch(clock, touch.id, phase, mx, my, dt);
        });
        self.drain_async_tasks_after_input();
        let tick_effect = self.hooks.on_tick(&mut self.session);
        self.apply_hook_effect(tick_effect);
        self.request_redraw_only();
    }
}

#[inline]
const fn button_capture_bit(code: u8) -> u8 {
    if code < 8 {
        1u8 << code
    } else {
        0
    }
}

#[inline]
fn is_same_logical_pos(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4
}

#[cfg(test)]
mod tests {
    use super::{
        accumulate_wheel_delta, button_capture_bit, is_same_logical_pos,
        should_skip_redundant_cursor_move, wheel_delta_to_logical, WHEEL_LINE_STEP_PX,
    };
    use crate::session::EngineSession;
    use crate::window_helpers::WindowEventHooks;
    use krui_core::RenderBackendPreference;
    use krui_signals::{ReactiveSession, Signal};
    use winit::event::MouseScrollDelta;

    struct CancelHook(bool, Signal<i32>);

    impl WindowEventHooks for CancelHook {
        fn on_pointer_cancel(&mut self, _session: &mut EngineSession) -> Option<Option<String>> {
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
        let mut session =
            EngineSession::new_isolated(320, 240, RenderBackendPreference::ForceTinySkia);
        let sig = session.reactive_session.enter(|| Signal::new(1));
        let outer = ReactiveSession::new();
        let rs = session.reactive_session.clone();
        let mut hook = CancelHook(false, sig);
        let res = outer.enter(|| rs.enter(|| hook.on_pointer_cancel(&mut session)));
        assert_eq!(res, Some(None));
        assert!(hook.0);
        assert_eq!(session.reactive_session.enter(|| sig.get()), 42);
    }

    #[test]
    fn same_logical_pos_suppresses_zero_delta_moves() {
        assert!(is_same_logical_pos((100.0, 200.0), (100.0, 200.0)));
        assert!(!is_same_logical_pos((100.0, 200.0), (100.5, 200.0)));
    }

    #[test]
    fn wheel_line_step_and_coalescing_helpers_behave_expectedly() {
        assert!((WHEEL_LINE_STEP_PX - 40.0).abs() < f32::EPSILON);
        let d1 = wheel_delta_to_logical(MouseScrollDelta::LineDelta(0.0, -3.0), 1.0);
        assert_eq!(d1, (0.0, -120.0));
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
