//! `winit::application::ApplicationHandler` implementation for `StandardWindowHost`.

use super::{ActiveTrayHost, KruiWinitEvent, StandardWindowHost, WindowEventHooks};
use crate::frame_pacing::{active_monitor_interval, map_winit_theme, mods_from_winit};
use crate::ime_adapter::ime_event_from_winit;
use crate::softbuffer_presenter::DesktopWindowPresenter;
use crate::tray::resolve_close_request_command;
use crate::tray_host::apply_window_command_to_host;
use krui_core::GpuResourceLimits;
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowId};

impl<H: WindowEventHooks> ApplicationHandler<KruiWinitEvent> for StandardWindowHost<H> {
    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        self.presenter = None;
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(feature = "gpu")]
        {
            self.wgpu_upgrade_state = crate::window_loop::host::WgpuUpgradeState::Idle;
        }
        if let Some(arc_win) = self.window.clone() {
            self.ensure_presenter_for_window(&arc_win);
            arc_win.request_redraw();
            return;
        }
        let mut attrs = Window::default_attributes()
            .with_title(&self.base_title)
            .with_visible(false)
            .with_inner_size(LogicalSize::new(self.session.width, self.session.height));
        if let Some((x, y)) = self.options.initial_position {
            attrs = attrs.with_position(winit::dpi::LogicalPosition::new(x, y));
        }
        let attrs = crate::app_icon::apply_window_icon(attrs, self.options.icon.as_ref());
        let Ok(win) = event_loop.create_window(attrs) else {
            eprintln!("krui-winit: failed to create desktop window");
            event_loop.exit();
            return;
        };
        let scale_factor = win.scale_factor();
        self.session.set_scale_factor(scale_factor);
        let phys_size = win.inner_size();
        let logical = phys_size.to_logical::<u32>(scale_factor);
        self.session.width = logical.width.max(1);
        self.session.height = logical.height.max(1);
        let theme_scheme = win.theme().map(map_winit_theme);
        let (lw, lh) = (self.session.width as f32, self.session.height as f32);
        let tree = &mut self.session.tree;
        self.session.reactive_session.enter(|| {
            if let Some(scheme) = theme_scheme {
                tree.set_system_color_scheme(scheme);
            }
            let _ = tree.sync_viewport_and_media(lw, lh);
        });

        let arc_win = Arc::new(win);
        let a11y_adapter =
            accesskit_winit::Adapter::with_event_loop_proxy(&arc_win, self.proxy.clone());
        if self.tray_host.is_none() {
            self.tray_host = self.options.tray.as_ref().and_then(ActiveTrayHost::try_new);
        }
        if !self.visibility.is_hidden() {
            arc_win.set_visible(true);
        }
        self.presenter = DesktopWindowPresenter::try_create_with_pacing(
            arc_win.clone(),
            &self.session,
            phys_size.width.max(1),
            phys_size.height.max(1),
            GpuResourceLimits::default(),
            self.options.pacing_mode,
        );
        self.a11y_adapter = Some(a11y_adapter);
        self.cached_monitor_interval = active_monitor_interval(Some(&arc_win));
        self.window = Some(arc_win);
        if !self.visibility.is_hidden() {
            self.sync_and_redraw();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.flush_pending_pointer_input();
        let rs = self.session.reactive_session.clone();
        let tick_effect = rs.enter(|| self.hooks.on_tick(&mut self.session));
        let tick_requested = tick_effect.is_some();
        self.apply_hook_effect(tick_effect);
        let hook_cmd = rs.enter(|| self.hooks.take_window_command(&mut self.session));
        apply_window_command_to_host(self, event_loop, hook_cmd);

        let now = Instant::now();
        if self
            .last_present_activity
            .is_some_and(|t| now.duration_since(t) >= std::time::Duration::from_secs(5))
        {
            self.last_present_activity = None;
            if let Some(presenter) = &mut self.presenter {
                presenter.trim_idle_resources();
            }
            self.session.tree.trim_idle_memory();
        }
        let interval = self.cached_monitor_interval;
        if let Some((rw, rh)) = self.resize_coalescer.take_if_due(now, interval) {
            self.apply_resize(rw, rh);
            self.request_redraw_only();
        }
        self.update_idle_pacing(event_loop, tick_requested, now, interval);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: KruiWinitEvent) {
        match event {
            KruiWinitEvent::Tray(tray_ev) => {
                let cmd = self
                    .session
                    .reactive_session
                    .clone()
                    .enter(|| self.hooks.on_tray_event(&mut self.session, &tray_ev));
                apply_window_command_to_host(self, event_loop, cmd);
            }
            KruiWinitEvent::WakeUi => {
                let rs = self.session.reactive_session.clone();
                rs.enter(|| {
                    let _ = krui_signals::poll_async_tasks();
                    let _ = self.hooks.on_turn_flush(&mut self.session);
                    drop(self.hooks.on_tick(&mut self.session));
                });
                if !self.is_occluded_or_zero_sized() {
                    self.sync_and_redraw();
                }
            }
            KruiWinitEvent::AccessKit(ak_event) => match ak_event.window_event {
                accesskit_winit::WindowEvent::InitialTreeRequested => {
                    if let Some(adapter) = &mut self.a11y_adapter {
                        adapter.update_if_active(|| self.session.tree.build_a11y_tree_update());
                    }
                }
                accesskit_winit::WindowEvent::ActionRequested(req) => {
                    let tree = &mut self.session.tree;
                    let handled = self
                        .session
                        .reactive_session
                        .enter(|| tree.dispatch_a11y_action(req));
                    if handled {
                        self.drain_async_tasks_after_input();
                        let rs = self.session.reactive_session.clone();
                        drop(rs.enter(|| self.hooks.on_tick(&mut self.session)));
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
        if let (Some(win), Some(adapter)) = (&self.window, &mut self.a11y_adapter) {
            adapter.process_event(win, &event);
        }
        match event {
            WindowEvent::CloseRequested => {
                let cmd = resolve_close_request_command(
                    self.options.close_behavior,
                    self.tray_host.is_some(),
                );
                apply_window_command_to_host(self, event_loop, cmd);
            }
            WindowEvent::Resized(size) => {
                self.handle_coalesced_resize(size.width, size.height);
            }
            WindowEvent::Moved(_) => {
                self.cached_monitor_interval = active_monitor_interval(self.window.as_deref());
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.flush_pending_pointer_input();
                self.session.set_scale_factor(scale_factor);
                self.ime_cache.invalidate_cursor_area();
                self.cached_monitor_interval = active_monitor_interval(self.window.as_deref());
                if let Some(size) = self.window.as_ref().map(|w| w.inner_size()) {
                    self.apply_resize(size.width, size.height);
                    self.resize_coalescer.mark_flushed(Instant::now());
                }
                self.sync_and_redraw();
            }
            WindowEvent::ModifiersChanged(mods) => self.mods = mods_from_winit(&mods),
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
                self.last_caret_activity = Instant::now();
                let tree = &mut self.session.tree;
                self.session.reactive_session.enter(|| {
                    let _ = tree.dispatch_ime_event(ime_event_from_winit(ime_ev));
                });
                self.drain_async_tasks_after_input();
                self.request_redraw_only();
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.handle_key_pressed(event)
            }
            WindowEvent::ThemeChanged(theme) => {
                let scheme = map_winit_theme(theme);
                let tree = &mut self.session.tree;
                self.session
                    .reactive_session
                    .enter(|| tree.set_system_color_scheme(scheme));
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
