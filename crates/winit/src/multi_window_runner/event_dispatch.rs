//! Per-window input, AccessKit, and idle pacing dispatch for `MultiWindowRunner`.

use super::MultiWindowRunner;
use crate::frame_pacing::{
    AnimationActivity, CARET_BLINK_IDLE_TIMEOUT, CaretBlinkState, IdlePacingInput, IdleRedrawQuery,
    RetryBackoff, active_monitor_interval, compute_paced_idle_control_flow, decide_idle_redraw,
    key_info_from_winit, map_winit_theme, merge_deadline_control_flow, merge_resize_control_flow,
    mods_from_winit, pointer_button_from_winit,
};
use crate::multi_window::{A11ySyncState, CommitState, ManagedWindow};
use crate::softbuffer_presenter::DesktopWindowPresenter;
use krui_a11y::A11yActionRequest;
use krui_host_api::{ColdBudget, HostEnvPatch, NextFrame};
use krui_ui_types::{Mods, Timestamp};
use std::time::Instant;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::ControlFlow;

pub(super) fn handle_accesskit_event(runner: &mut MultiWindowRunner, ak: accesskit_winit::Event) {
    let Some(mw) = runner.app.windows.get_mut(&ak.window_id) else {
        return;
    };
    match ak.window_event {
        accesskit_winit::WindowEvent::InitialTreeRequested => {
            mw.a11y_adapter
                .update_if_active(|| mw.session.app_mut().semantics().into_accesskit_update());
            mw.a11y_state = A11ySyncState::Ready;
        }
        accesskit_winit::WindowEvent::ActionRequested(req) => {
            let Some(neutral) = A11yActionRequest::from_accesskit(&req) else {
                return;
            };
            let outcome = mw.dispatch_input(crate::input_translate::a11y_action(neutral));
            if outcome.handled {
                mw.sync_and_redraw();
            }
        }
        accesskit_winit::WindowEvent::AccessibilityDeactivated => {}
    }
}

fn refresh_mw_monitor_interval(mw: &mut ManagedWindow) {
    if let Some(mhz) = crate::frame_pacing::reported_monitor_millihertz(Some(&mw.window)) {
        mw.monitor_interval = crate::frame_pacing::monitor_refresh_interval(Some(mhz));
    } else if let Some(est) = mw.refresh_estimator.estimated_interval() {
        mw.monitor_interval = est;
    } else {
        mw.monitor_interval = active_monitor_interval(Some(&mw.window));
    }
}

pub(super) fn dispatch_managed_window_event(mw: &mut ManagedWindow, event: WindowEvent) {
    match event {
        WindowEvent::Resized(size) => {
            refresh_mw_monitor_interval(mw);
            mw.resize_coalescer.queue(size.width, size.height);
            if mw
                .resize_coalescer
                .is_due(Instant::now(), mw.monitor_interval)
            {
                mw.window.request_redraw();
            }
        }
        WindowEvent::Moved(_) => {
            refresh_mw_monitor_interval(mw);
        }
        WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
            refresh_mw_monitor_interval(mw);
            mw.ime_cache.invalidate_cursor_area();
            let phys = mw.window.inner_size();
            mw.session
                .set_physical_size(phys.width, phys.height, scale_factor);
            mw.commit_state = CommitState::Dirty;
            if let Some(presenter) = &mut mw.presenter {
                presenter.resize(phys.width, phys.height);
            }
            mw.resize_coalescer.mark_flushed(Instant::now());
            mw.sync_and_redraw();
        }
        WindowEvent::ModifiersChanged(mods) => {
            mw.flush_pending_pointer_input();
            mw.mods = mods_from_winit(&mods);
        }
        WindowEvent::CursorMoved { position, .. } => {
            let l = position.to_logical::<f32>(mw.session.scale_factor);
            if l.x.is_finite() && l.y.is_finite() {
                mw.handle_pointer_move(l.x, l.y);
            }
        }
        WindowEvent::CursorLeft { .. } => {
            mw.flush_pending_pointer_input();
            let dirty = mw
                .dispatch_input(crate::input_translate::pointer_leave())
                .handled;
            mw.sync_cursor_style();
            if dirty {
                mw.window.request_redraw();
            }
        }
        WindowEvent::MouseWheel { delta, .. } => handle_managed_wheel(mw, delta),
        WindowEvent::MouseInput { state, button, .. } => {
            mw.flush_pending_pointer_input();
            handle_managed_mouse_button(mw, button, state == ElementState::Pressed);
        }
        WindowEvent::Touch(touch) => {
            mw.flush_pending_pointer_input();
            mw.handle_touch(touch);
        }
        WindowEvent::Focused(focused) => {
            mw.flush_pending_pointer_input();
            handle_managed_focus(mw, focused);
        }
        WindowEvent::Ime(ime) => {
            mw.flush_pending_pointer_input();
            mw.last_caret_activity = Instant::now();
            drop(mw.dispatch_input(crate::input_translate::ime(ime)));
            drop(mw.poll_and_absorb(Instant::now()));
            mw.sync_and_redraw();
        }
        WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
            mw.flush_pending_pointer_input();
            mw.last_caret_activity = Instant::now();
            drop(mw.dispatch_input(crate::input_translate::key(
                key_info_from_winit(&event),
                mw.mods,
                event.repeat,
            )));
            drop(mw.poll_and_absorb(Instant::now()));
            mw.sync_and_redraw();
        }
        WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Released => {
            mw.flush_pending_pointer_input();
            drop(mw.dispatch_input(crate::input_translate::key_up(
                key_info_from_winit(&event),
                mw.mods,
            )));
            drop(mw.poll_and_absorb(Instant::now()));
            mw.sync_and_redraw();
        }
        WindowEvent::ThemeChanged(theme) => {
            let scheme = map_winit_theme(theme);
            mw.session.app_mut().configure(HostEnvPatch {
                color_scheme: Some(scheme),
                ..HostEnvPatch::default()
            });
            mw.commit_state = CommitState::Dirty;
            mw.sync_and_redraw();
        }
        WindowEvent::RedrawRequested => {
            mw.flush_pending_pointer_input();
            mw.handle_redraw();
        }
        _ => {}
    }
}

fn handle_managed_wheel(mw: &mut ManagedWindow, delta: MouseScrollDelta) {
    if mw.flush_pending_cursor_move() {
        mw.sync_cursor_style();
        mw.window.request_redraw();
    }
    let Some((dx, dy)) =
        crate::cursor_routing::wheel_delta_to_logical(delta, mw.session.scale_factor)
    else {
        return;
    };
    let (px, py) = mw.pending_wheel_delta.unwrap_or((0.0, 0.0));
    mw.pending_wheel_delta = Some((px + dx, py + dy));
}

fn handle_managed_mouse_button(mw: &mut ManagedWindow, button: MouseButton, pressed: bool) {
    let Some(ptr_btn) = pointer_button_from_winit(button) else {
        return;
    };
    let (cx, cy) = mw.cursor_pos;
    let now = Timestamp::from_micros(mw.epoch.elapsed().as_micros() as u64);
    if button == MouseButton::Left {
        mw.is_left_mouse_down = pressed;
    }
    if pressed {
        mw.last_caret_activity = Instant::now();
    }
    drop(mw.dispatch_input(crate::input_translate::pointer_button(
        crate::input_translate::PointerButtonInput {
            x: cx,
            y: cy,
            button: ptr_btn,
            pressed,
            mods: mw.mods,
            now,
        },
    )));
    mw.sync_and_redraw();
}

fn handle_managed_focus(mw: &mut ManagedWindow, focused: bool) {
    mw.is_window_focused = focused;
    if focused {
        mw.last_caret_activity = Instant::now();
    } else {
        mw.is_left_mouse_down = false;
        mw.mods = Mods::default();
    }
    drop(mw.dispatch_input(crate::input_translate::window_focus_changed(focused)));
    mw.sync_and_redraw();
}

pub(super) fn step_managed_window_wait(mw: &mut ManagedWindow, now: Instant) -> ControlFlow {
    mw.flush_pending_pointer_input();
    let interval = mw.monitor_interval;
    if let Some((rw, rh)) = mw.resize_coalescer.take_if_due(now, interval) {
        mw.apply_resize(rw, rh);
        mw.window.request_redraw();
    }
    let poll = mw.poll_and_absorb(now);
    let is_input = mw.session.last_platform.focused_input_present;
    let idle = now.duration_since(mw.last_caret_activity);
    if is_input {
        let blink_on = if mw.is_window_focused && idle < CARET_BLINK_IDLE_TIMEOUT {
            (idle.as_millis() / 500).is_multiple_of(2)
        } else {
            mw.is_window_focused
        };
        if mw
            .dispatch_input(crate::input_translate::set_caret_visible(blink_on))
            .handled
            && !mw.session.last_compose.needs_retry()
        {
            mw.window.request_redraw();
        }
    }
    let is_min = mw.window.is_minimized() == Some(true)
        || mw.window.inner_size().width == 0
        || mw.window.inner_size().height == 0;
    let has_anim = !is_min
        && (matches!(poll.next_frame, NextFrame::Active)
            || mw.session.last_compose.pending_glyphs
            || mw.session.last_compose.active_anims
            || mw.session.last_compose.needs_retry());
    let mut cold_pending = false;
    if !is_min && !has_anim && !poll.needs_frame {
        let cold = mw.session.app_mut().run_cold(ColdBudget::idle());
        cold_pending = cold.has_pending;
        if cold.needs_frame {
            mw.commit_state = CommitState::Dirty;
            mw.window.request_redraw();
        }
    }
    let vsync_paced = mw
        .presenter
        .as_ref()
        .is_some_and(DesktopWindowPresenter::is_vsync_paced);
    let retrying = mw.session.last_compose.needs_retry();
    let eff_interval = if retrying {
        mw.session.retry_interval(interval)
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
        pacing: mw.pacing_mode,
        elapsed_since_last: now.duration_since(mw.last_frame),
        eff_interval,
    });
    if !is_min && decision.request_redraw {
        mw.window.request_redraw();
    }
    let should_blink =
        !is_min && is_input && mw.is_window_focused && idle < CARET_BLINK_IDLE_TIMEOUT;
    let flow = merge_resize_control_flow(
        crate::session::clamp_display_native_deadline(
            compute_paced_idle_control_flow(IdlePacingInput {
                is_visible_active: !is_min,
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
            mw.last_frame,
            eff_interval,
            now,
        ),
        &mw.resize_coalescer,
        interval,
    );
    let flow =
        merge_deadline_control_flow(flow, (!is_min).then_some(mw.deferred_redraw_at).flatten());
    merge_deadline_control_flow(flow, (!is_min && cold_pending).then_some(now + interval))
}
