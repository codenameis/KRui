//! Pointer, wheel, mouse button, focus, and touch event dispatch on `StandardWindowHost`.

use super::{accumulate_wheel_delta, should_skip_redundant_cursor_move, wheel_delta_to_logical};
use crate::frame_pacing::mouse_button_code;
use crate::window_loop::{StandardWindowHost, WindowEventHooks};
use winit::dpi::PhysicalPosition;
use winit::event::{MouseButton, MouseScrollDelta};

impl<H: WindowEventHooks> StandardWindowHost<H> {
    pub(crate) fn queue_cursor_moved(&mut self, position: PhysicalPosition<f64>) {
        self.pending_cursor_pos = Some(position);
    }

    pub(crate) fn queue_mouse_wheel(&mut self, delta: MouseScrollDelta) {
        self.flush_pending_cursor_move();
        let Some(next) = wheel_delta_to_logical(delta, self.session.scale_factor) else {
            return;
        };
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
        if !logical.x.is_finite() || !logical.y.is_finite() {
            return;
        }
        self.cursor_pos = (logical.x, logical.y);
        if self.pointer_lock.is_locked() {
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
        if self.pointer_lock.is_locked() {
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
        if !dx.is_finite() || !dy.is_finite() {
            return;
        }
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
        if !was_hook {
            let release_pos = self
                .map_cursor_for_capture_or_hover()
                .or_else(|| self.map_cursor_to_tree());
            return (release_pos, false);
        }
        self.hook_pointer_buttons &= !bit;
        let release_pos = self
            .map_cursor_for_capture_or_hover()
            .or(Some(self.cursor_pos));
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
                let _ =
                    tree.dispatch_pointer_button((mx, my), ptr_btn, pressed, mods, timestamp_ms);
            });
            self.drain_async_tasks_after_input();
            let rs = self.session.reactive_session.clone();
            drop(rs.enter(|| self.hooks.on_tick(&mut self.session)));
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
                    (mx, my),
                    krui_core::PointerButton::Primary,
                    true,
                    mods,
                    timestamp_ms,
                );
            });
            self.drain_async_tasks_after_input();
            let rs = self.session.reactive_session.clone();
            drop(rs.enter(|| self.hooks.on_tick(&mut self.session)));
            self.sync_and_redraw();
        }
    }

    pub(crate) fn handle_left_mouse_released(&mut self) {
        self.is_left_mouse_down = false;
        let mods = self.mods;
        let released_at = self.map_cursor_for_capture_or_hover();
        let timestamp_ms = self.epoch.elapsed().as_millis() as u64;
        let tree = &mut self.session.tree;
        self.session.reactive_session.enter(|| {
            if let Some((mx, my)) = released_at {
                let _ = tree.dispatch_pointer_button(
                    (mx, my),
                    krui_core::PointerButton::Primary,
                    false,
                    mods,
                    timestamp_ms,
                );
            } else {
                tree.end_pointer_drag();
            }
        });
        self.drain_async_tasks_after_input();
        let rs = self.session.reactive_session.clone();
        drop(rs.enter(|| self.hooks.on_tick(&mut self.session)));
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
                drop(rs.enter(|| self.hooks.on_pointer_cancel(&mut self.session)));
            }
            let tree = &mut self.session.tree;
            self.session
                .reactive_session
                .enter(|| tree.dispatch_window_focus_lost());
            self.drain_async_tasks_after_input();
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
        if !touch.location.x.is_finite() || !touch.location.y.is_finite() {
            return;
        }
        let scale = if self.session.scale_factor.is_finite() && self.session.scale_factor > 0.0 {
            self.session.scale_factor
        } else {
            1.0
        };
        let lx = (touch.location.x / scale) as f32;
        let ly = (touch.location.y / scale) as f32;
        if !lx.is_finite() || !ly.is_finite() {
            return;
        }
        let Some((mx, my)) = self.map_logical_point_to_tree(lx, ly) else {
            return;
        };
        let phase = crate::frame_pacing::touch_phase_from_winit(touch.phase);
        if phase == krui_core::TouchPhaseKind::Started {
            self.last_caret_activity = now;
        }
        let tree = &mut self.session.tree;
        let clock = &mut self.session.clock;
        self.session.reactive_session.enter(|| {
            let _ = tree.dispatch_touch(clock, touch.id, phase, (mx, my), dt);
        });
        self.drain_async_tasks_after_input();
        let rs = self.session.reactive_session.clone();
        if rs.enter(|| self.hooks.on_tick(&mut self.session)).is_some() {
            self.sync_and_redraw();
        } else {
            self.request_redraw_only();
        }
    }
}

#[inline]
pub(super) const fn button_capture_bit(code: u8) -> u8 {
    if code < 8 {
        1u8 << code
    } else {
        0
    }
}

#[inline]
pub(super) fn is_same_logical_pos(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4
}
