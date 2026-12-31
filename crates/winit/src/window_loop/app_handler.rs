//! `winit::application::ApplicationHandler` implementation for `StandardWindowHost`.

use super::{KruiWinitEvent, StandardWindowHost, WindowEventHooks};
use crate::frame_pacing::{map_winit_theme, mods_from_winit};
use crate::tray::resolve_close_request_command;
use krui_a11y::A11yActionRequest;
use krui_host_api::{HostEnvPatch, HostedApp};
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowId};

impl<A: HostedApp, H: WindowEventHooks<A>> ApplicationHandler<KruiWinitEvent>
    for StandardWindowHost<A, H>
{
    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        self.platform.drop_presenter();
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(feature = "gpu")]
        self.pacing.reset_wgpu_upgrade_state();
        if self
            .platform
            .redraw_existing_window(&self.session, self.options().pacing_mode)
        {
            return;
        }
        let mut attrs = Window::default_attributes()
            .with_title(self.platform.base_title())
            .with_visible(false)
            .with_inner_size(LogicalSize::new(self.session.width, self.session.height));
        if let Some((x, y)) = self.options().initial_position {
            attrs = attrs.with_position(winit::dpi::LogicalPosition::new(x, y));
        }
        let attrs = crate::app_icon::apply_window_icon(attrs, self.options().icon.as_ref());
        let Ok(win) = event_loop.create_window(attrs) else {
            eprintln!("krui-winit: failed to create desktop window");
            event_loop.exit();
            return;
        };
        let scale_factor = win.scale_factor();
        let phys_size = win.inner_size();
        self.session
            .set_physical_size(phys_size.width, phys_size.height, scale_factor);
        if let Some(scheme) = win.theme().map(map_winit_theme) {
            self.session.app_mut().configure(HostEnvPatch {
                color_scheme: Some(scheme),
                ..HostEnvPatch::default()
            });
        }

        let visible = !self.ime_focus.visibility.is_hidden();
        let _ = self.attach_window(Arc::new(win), visible);
        if visible {
            self.sync_and_redraw();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.flush_pending_pointer_input();
        let tick_effect = self.hooks.on_tick(&mut self.session);
        let tick_requested = tick_effect.is_some();
        self.apply_hook_effect(tick_effect);
        let hook_cmd = self.hooks.take_window_command(&mut self.session);
        apply_window_command_to_host(self, event_loop, hook_cmd);

        let now = Instant::now();
        if self.pacing.take_idle_trim_due(now) {
            self.platform.trim_idle_presenter();
            self.session.app_mut().trim_idle_memory();
            self.session.trim_idle_commit_slot();
        } else if self.pacing.take_periodic_trim_due(now) {
            self.platform.prune_dead_presenter_caches();
            self.session.app_mut().trim_idle_memory();
        }
        let interval = self.pacing.monitor_interval();
        if let Some((rw, rh)) = self.pacing.take_due_resize(now) {
            self.apply_resize(rw, rh);
            self.request_redraw_only();
        }
        self.update_idle_pacing(event_loop, tick_requested, now, interval);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: KruiWinitEvent) {
        match event {
            KruiWinitEvent::Tray(tray_ev) => {
                let cmd = self.hooks.on_tray_event(&mut self.session, &tray_ev);
                apply_window_command_to_host(self, event_loop, cmd);
            }
            KruiWinitEvent::WakeUi => {
                drop(self.poll_and_absorb(Instant::now()));
                let _ = self.hooks.on_turn_flush(&mut self.session);
                drop(self.hooks.on_tick(&mut self.session));
                if !self.is_occluded_or_zero_sized() {
                    self.sync_and_redraw();
                }
            }
            KruiWinitEvent::AccessKit(ak_event) => match ak_event.window_event {
                accesskit_winit::WindowEvent::InitialTreeRequested => {
                    if self.platform.publish_initial_a11y_tree(&mut self.session) {
                        self.ime_focus.a11y_dirty = false;
                    }
                }
                accesskit_winit::WindowEvent::ActionRequested(req) => {
                    let Some(neutral) = A11yActionRequest::from_accesskit(&req) else {
                        return;
                    };
                    let outcome =
                        self.dispatch_app_input(crate::input_translate::a11y_action(neutral));
                    if outcome.handled {
                        self.drain_async_tasks_after_input();
                        drop(self.hooks.on_tick(&mut self.session));
                        self.sync_and_redraw();
                    }
                }
                accesskit_winit::WindowEvent::AccessibilityDeactivated => {}
            },
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        self.platform.process_a11y_event(&event);
        match event {
            WindowEvent::CloseRequested => {
                let cmd = resolve_close_request_command(
                    self.options().close_behavior,
                    self.platform.has_tray(),
                );
                apply_window_command_to_host(self, event_loop, cmd);
            }
            WindowEvent::Resized(size) => {
                self.handle_coalesced_resize(size.width, size.height);
            }
            WindowEvent::Moved(_) => {
                if self.platform.has_reported_refresh_rate() {
                    let interval = self.platform.active_monitor_interval();
                    self.pacing.set_monitor_interval(interval);
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.flush_pending_pointer_input();
                self.ime_focus.invalidate_ime_cursor_area();
                if self.platform.has_reported_refresh_rate() {
                    let interval = self.platform.active_monitor_interval();
                    self.pacing.set_monitor_interval(interval);
                }
                if let Some(size) = self.platform.inner_size() {
                    self.session
                        .set_physical_size(size.width, size.height, scale_factor);
                    self.platform.resize_presenter(size.width, size.height);
                    self.pacing.mark_resize_flushed(Instant::now());
                } else {
                    self.session.set_scale_factor(scale_factor);
                }
                self.sync_and_redraw();
            }
            WindowEvent::ModifiersChanged(mods) => {
                self.flush_pending_pointer_input();
                self.pointer.mods = mods_from_winit(&mods);
            }
            WindowEvent::CursorMoved { position, .. } => self.queue_cursor_moved(position),
            WindowEvent::CursorLeft { .. } => self.handle_cursor_left(),
            WindowEvent::MouseWheel { delta, .. } => self.queue_mouse_wheel(delta),
            WindowEvent::MouseInput { state, button, .. } => {
                self.handle_mouse_button(button, state == ElementState::Pressed);
            }
            WindowEvent::Touch(touch) => self.handle_touch_event(touch),
            WindowEvent::Focused(focused) => self.handle_focus_change(focused),
            WindowEvent::Ime(ime_ev) => {
                self.flush_pending_pointer_input();
                self.ime_focus.last_caret_activity = Instant::now();
                drop(self.dispatch_app_input(crate::input_translate::ime(ime_ev)));
                self.drain_async_tasks_after_input();
                self.request_redraw_only();
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.handle_key_pressed(event)
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Released => {
                self.flush_pending_pointer_input();
                drop(self.dispatch_app_input(crate::input_translate::key_up(
                    crate::key_info_from_winit(&event),
                    self.pointer.mods,
                )));
                self.drain_async_tasks_after_input();
                self.request_redraw_only();
            }
            WindowEvent::ThemeChanged(theme) => {
                let scheme = map_winit_theme(theme);
                self.session.app_mut().configure(HostEnvPatch {
                    color_scheme: Some(scheme),
                    ..HostEnvPatch::default()
                });
                self.sync_and_redraw();
            }
            WindowEvent::RedrawRequested => self.handle_redraw(),
            _ => {}
        }
    }

    fn device_event(
        &mut self,
        _: &ActiveEventLoop,
        _: winit::event::DeviceId,
        ev: winit::event::DeviceEvent,
    ) {
        if let winit::event::DeviceEvent::MouseMotion { delta: (dx, dy) } = ev {
            self.handle_device_mouse_motion(dx, dy);
        }
    }
}

fn reveal_host_window<A: HostedApp, H: WindowEventHooks<A>>(host: &mut StandardWindowHost<A, H>) {
    host.ime_focus.visibility.reveal();
    if let Some(win) = host.platform.window_ref() {
        win.set_visible(true);
        win.set_minimized(false);
        win.focus_window();
        win.request_redraw();
    }
}

fn hide_host_window<A: HostedApp, H: WindowEventHooks<A>>(host: &mut StandardWindowHost<A, H>) {
    host.ime_focus.visibility = super::host::WindowVisibility::Hidden;
    host.pointer.clear_buttons();
    if let Some(win) = host.platform.window_ref() {
        win.set_visible(false);
    }
}

/// Applies a [`crate::tray::WindowCommand`] returned by a tray handler or window close policy.
pub(crate) fn apply_window_command_to_host<A: HostedApp, H: WindowEventHooks<A>>(
    host: &mut StandardWindowHost<A, H>,
    event_loop: &ActiveEventLoop,
    cmd: crate::tray::WindowCommand,
) {
    use crate::tray::WindowCommand;
    match cmd {
        WindowCommand::None => {}
        WindowCommand::ShowWindow => reveal_host_window(host),
        WindowCommand::HideToTray => hide_host_window(host),
        WindowCommand::ToggleWindowVisibility => {
            if host.ime_focus.visibility.is_hidden() {
                reveal_host_window(host);
            } else {
                hide_host_window(host);
            }
        }
        WindowCommand::Quit => {
            host.platform.shutdown_tray();
            event_loop.exit();
        }
        WindowCommand::SetCloseBehavior(behavior) => host.set_close_behavior(behavior),
        WindowCommand::SetTrayTooltip(tip) => host.platform.set_tray_tooltip(&tip),
        WindowCommand::RebuildTrayMenu(items) => host.platform.set_tray_menu(&items),
        WindowCommand::UpdateCloseBehaviorAndMenu {
            close_behavior,
            menu_items,
        } => {
            host.set_close_behavior(close_behavior);
            host.platform.set_tray_menu(&menu_items);
        }
    }
}
