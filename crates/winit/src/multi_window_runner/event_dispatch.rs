//! Per-window input, AccessKit, and idle pacing dispatch for `MultiWindowRunner`.

use super::MultiWindowRunner;
use crate::frame_pacing::{
    absorb_deferred_redraw, active_monitor_interval, apply_window_cursor,
    compute_paced_idle_control_flow, key_info_from_winit, map_winit_theme,
    merge_deadline_control_flow, merge_resize_control_flow, mods_from_winit,
    pointer_button_from_winit, AnimationActivity, CaretBlinkState, IdlePacingInput,
    CARET_BLINK_IDLE_TIMEOUT,
};
use crate::ime_adapter::ime_event_from_winit;
use crate::multi_window::ManagedWindow;
use crate::softbuffer_presenter::DesktopWindowPresenter;
use krui_core::Mods;
use krui_style::FramePacingMode;
use std::time::Instant;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::ControlFlow;

pub(super) fn handle_accesskit_event(runner: &mut MultiWindowRunner, ak: accesskit_winit::Event) {
    let Some(mw) = runner.app.windows.get_mut(&ak.window_id) else {
        return;
    };
    match ak.window_event {
        accesskit_winit::WindowEvent::InitialTreeRequested => {
            let tree = &mut mw.session.tree;
            mw.a11y_adapter
                .update_if_active(|| tree.build_a11y_tree_update());
        }
        accesskit_winit::WindowEvent::ActionRequested(req) => {
            let handled = mw
                .session
                .reactive_session
                .enter(|| mw.session.tree.dispatch_a11y_action(req));
            if handled {
                mw.sync_and_redraw();
            }
        }
        accesskit_winit::WindowEvent::AccessibilityDeactivated => {}
    }
}

pub(super) fn dispatch_managed_window_event(mw: &mut ManagedWindow, event: WindowEvent) {
    match event {
        WindowEvent::Resized(size) => {
            mw.resize_coalescer.queue(size.width, size.height);
            let interval = active_monitor_interval(Some(&mw.window));
            if mw.resize_coalescer.is_due(Instant::now(), interval) {
                mw.window.request_redraw();
            }
        }
        WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
            mw.session.set_scale_factor(scale_factor);
            mw.ime_cache.invalidate_cursor_area();
            let phys = mw.window.inner_size();
            mw.apply_resize(phys.width, phys.height);
            mw.resize_coalescer.mark_flushed(Instant::now());
            mw.sync_and_redraw();
        }
        WindowEvent::ModifiersChanged(mods) => mw.mods = mods_from_winit(&mods),
        WindowEvent::CursorMoved { position, .. } => {
            let l = position.to_logical::<f32>(mw.session.scale_factor);
            mw.handle_pointer_move(l.x, l.y);
        }
        WindowEvent::CursorLeft { .. } => {
            let tree = &mut mw.session.tree;
            if mw
                .session
                .reactive_session
                .enter(|| tree.dispatch_pointer_leave())
            {
                mw.window.request_redraw();
            }
        }
        WindowEvent::MouseWheel { delta, .. } => handle_managed_wheel(mw, delta),
        WindowEvent::MouseInput { state, button, .. } => {
            handle_managed_mouse_button(mw, button, state == ElementState::Pressed);
        }
        WindowEvent::Touch(touch) => mw.handle_touch(touch),
        WindowEvent::Focused(focused) => handle_managed_focus(mw, focused),
        WindowEvent::Ime(ime) => {
            mw.last_caret_activity = Instant::now();
            let tree = &mut mw.session.tree;
            mw.session
                .reactive_session
                .enter(|| _ = tree.dispatch_ime_event(ime_event_from_winit(ime)));
            mw.sync_and_redraw();
        }
        WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
            mw.last_caret_activity = Instant::now();
            let _ = mw
                .session
                .handle_key_down(&key_info_from_winit(&event), mw.mods, event.repeat);
            mw.sync_and_redraw();
        }
        WindowEvent::ThemeChanged(theme) => {
            mw.session
                .tree
                .set_system_color_scheme(map_winit_theme(theme));
            mw.sync_and_redraw();
        }
        WindowEvent::RedrawRequested => mw.handle_redraw(),
        _ => {}
    }
}

fn handle_managed_wheel(mw: &mut ManagedWindow, delta: MouseScrollDelta) {
    let (dx, dy) = crate::cursor_routing::wheel_delta_to_logical(delta, mw.session.scale_factor);
    let (cx, cy) = mw.cursor_pos;
    let mods = mw.mods;
    let tree = &mut mw.session.tree;
    if mw
        .session
        .reactive_session
        .enter(|| tree.dispatch_wheel(cx, cy, dx, dy, mods))
    {
        mw.window.request_redraw();
    }
}

fn handle_managed_mouse_button(mw: &mut ManagedWindow, button: MouseButton, pressed: bool) {
    let Some(ptr_btn) = pointer_button_from_winit(button) else {
        return;
    };
    let (cx, cy) = mw.cursor_pos;
    let mods = mw.mods;
    let ms = mw.epoch.elapsed().as_millis() as u64;
    if button == MouseButton::Left {
        mw.is_left_mouse_down = pressed;
    }
    if pressed {
        mw.last_caret_activity = Instant::now();
    }
    let tree = &mut mw.session.tree;
    mw.session
        .reactive_session
        .enter(|| _ = tree.dispatch_pointer_button((cx, cy), ptr_btn, pressed, mods, ms));
    let next_cursor = mw.session.tree.hovered_cursor_kind();
    if next_cursor != mw.cursor_kind {
        mw.cursor_kind = next_cursor;
        apply_window_cursor(&mw.window, next_cursor, false);
    }
    mw.sync_and_redraw();
}

fn handle_managed_focus(mw: &mut ManagedWindow, focused: bool) {
    mw.is_window_focused = focused;
    if focused {
        mw.last_caret_activity = Instant::now();
    } else {
        mw.is_left_mouse_down = false;
        mw.mods = Mods::default();
        let tree = &mut mw.session.tree;
        mw.session
            .reactive_session
            .enter(|| tree.dispatch_window_focus_lost());
    }
    let _ = mw.session.tree.set_caret_visible(focused);
    mw.sync_and_redraw();
}

pub(super) fn step_managed_window_wait(mw: &mut ManagedWindow, now: Instant) -> ControlFlow {
    let interval = active_monitor_interval(Some(&mw.window));
    if let Some((rw, rh)) = mw.resize_coalescer.take_if_due(now, interval) {
        mw.apply_resize(rw, rh);
        mw.window.request_redraw();
    }
    let is_input = mw.session.tree.focused_input_rect().is_some();
    let idle = now.duration_since(mw.last_caret_activity);
    if is_input {
        let blink_on = if mw.is_window_focused && idle < CARET_BLINK_IDLE_TIMEOUT {
            (idle.as_millis() / 500).is_multiple_of(2)
        } else {
            mw.is_window_focused
        };
        if mw.session.tree.set_caret_visible(blink_on) {
            mw.window.request_redraw();
        }
    }
    let is_min = mw.window.is_minimized() == Some(true)
        || mw.window.inner_size().width == 0
        || mw.window.inner_size().height == 0;
    let drag = mw.is_left_mouse_down && mw.session.tree.is_text_drag_selecting();
    let has_anim = !is_min
        && (mw
            .session
            .reactive_session
            .enter(|| mw.session.clock.has_active_animations())
            || mw.session.tree.has_active_transitions()
            || drag);
    let deferred_due = absorb_deferred_redraw(
        &mut mw.deferred_redraw_at,
        mw.session.tree.take_deferred_redraw_delay(),
        now,
    );
    let dirty = !is_min && mw.session.tree.is_paint_dirty();
    let vsync_paced = mw
        .presenter
        .as_ref()
        .is_some_and(DesktopWindowPresenter::is_vsync_paced);
    let anim_due = has_anim
        && (vsync_paced
            || mw.pacing_mode == FramePacingMode::Uncapped
            || now.duration_since(mw.last_frame) >= interval);
    if dirty || anim_due || (!is_min && deferred_due) {
        mw.window.request_redraw();
    }
    let should_blink =
        !is_min && is_input && mw.is_window_focused && idle < CARET_BLINK_IDLE_TIMEOUT;
    let flow = merge_resize_control_flow(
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
            pacing: mw.pacing_mode,
            monitor_interval: interval,
            now,
        }),
        &mw.resize_coalescer,
        interval,
    );
    merge_deadline_control_flow(flow, (!is_min).then_some(mw.deferred_redraw_at).flatten())
}
