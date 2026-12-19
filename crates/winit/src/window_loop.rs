//! Desktop `winit` window event loop (`EventLoop::<KruiWinitEvent>`), `UiWaker` registration,
//! `softbuffer` CPU fallback presenter, and live `accesskit_winit::Adapter` integration.

pub(crate) mod host;
mod redraw_ops;
use redraw_ops::{
    present_scene_and_check_upgrade, refresh_window_title, sync_a11y_tree_if_ready,
    tick_session_animations_and_hooks,
};

use crate::ime_adapter::ime_event_from_winit;
#[cfg(all(feature = "preview", debug_assertions))]
use crate::preview;
use crate::softbuffer_presenter::DesktopWindowPresenter;
use crate::tray::resolve_close_request_command;
use crate::tray_host::apply_window_command_to_host;
use crate::window_helpers::{
    absorb_deferred_redraw, active_monitor_interval, map_winit_theme, merge_deadline_control_flow,
    merge_resize_control_flow, mods_from_winit,
};
pub use crate::window_helpers::{
    apply_key_action, compute_idle_control_flow, compute_paced_idle_control_flow,
    compute_window_idle_control_flow, key_info_from_logical_key, key_info_from_winit,
    monitor_refresh_interval, touch_phase_from_winit, KruiWinitEvent, ResizeCoalescer,
    WindowEventHooks, CARET_BLINK_IDLE_TIMEOUT, FRAME_PACE_120HZ,
};
pub(crate) use host::{ActiveTrayHost, StandardWindowHost};
use krui_core::GpuResourceLimits;
use krui_style::FramePacingMode;
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowId};

impl<H: WindowEventHooks> StandardWindowHost<H> {
    pub(crate) fn apply_hook_effect(&mut self, effect: Option<Option<String>>) {
        let Some(_new_path_opt) = effect else {
            return;
        };
        #[cfg(all(feature = "preview", debug_assertions))]
        if let Some(new_path) = _new_path_opt {
            if new_path == "__force_reload__" {
                if let Some(w) = &mut self.hot_reloader {
                    let tree = &mut self.session.tree;
                    self.session.reactive_session.enter(|| {
                        let _ = w.force_reload(tree);
                    });
                }
            } else if !new_path.is_empty() {
                self.hot_reloader = preview::init_window_hot_reloader(Some(&new_path), &self.proxy);
            }
        }
        self.sync_and_redraw();
    }

    fn handle_key_pressed(&mut self, event: KeyEvent) {
        self.flush_pending_pointer_input();
        self.last_caret_activity = Instant::now();
        let key_info = key_info_from_winit(&event);
        let rs = self.session.reactive_session.clone();
        if let Some(hook_effect) = rs.enter(|| {
            self.hooks
                .on_key_down(&mut self.session, &key_info, self.mods)
        }) {
            self.apply_hook_effect(Some(hook_effect));
            return;
        }
        let _ = self
            .session
            .handle_key_down(&key_info, self.mods, event.repeat);
        self.drain_async_tasks_after_input();
        self.sync_window_cursor_and_pointer_lock();
        self.request_redraw_only();
    }

    fn handle_redraw(&mut self) {
        self.flush_pending_pointer_input();
        let now = Instant::now();
        if let Some((rw, rh)) = self.resize_coalescer.take_pending(now) {
            self.apply_resize(rw, rh);
        }
        let dt = now
            .duration_since(self.last_frame)
            .as_secs_f32()
            .clamp(1.0 / 2000.0, 0.05);
        self.last_frame = now;
        let frame_start = Instant::now();
        #[cfg(all(feature = "preview", debug_assertions))]
        let (lw, lh) = self
            .hot_reloader
            .as_ref()
            .and_then(|w| w.device_frame())
            .map_or((self.session.width, self.session.height), |f| {
                f.safe_area_layout_size()
            });
        #[cfg(not(all(feature = "preview", debug_assertions)))]
        let (lw, lh) = (self.session.width, self.session.height);
        self.tick_frame_animations(lw, lh, dt);
        let mut preview_scene = self.build_frame_scene_damaged(lw, lh, frame_start);
        self.hooks.on_before_present(&mut self.session, dt);
        if self.session.tree.is_paint_dirty() {
            let first_damage = std::mem::take(&mut self.session.last_frame_damage);
            preview_scene = self.build_frame_scene_damaged(lw, lh, frame_start);
            crate::session::merge_frame_damage(&mut self.session.last_frame_damage, first_damage);
        }
        #[cfg(feature = "gpu")]
        if self.session.renderer.poll_gpu_upgrade()
            || (self.session.renderer.backend_kind() == krui_core::ActiveBackendKind::Wgpu
                && self
                    .presenter
                    .as_ref()
                    .is_some_and(DesktopWindowPresenter::is_softbuffer))
        {
            self.upgrade_presenter_to_wgpu();
        }
        self.present_and_sync_frame(preview_scene.as_ref(), lw, lh, frame_start);
    }

    fn tick_frame_animations(&mut self, lw: u32, lh: u32, dt: f32) {
        tick_session_animations_and_hooks(
            &mut self.session,
            &mut self.hooks,
            self.is_left_mouse_down,
            (lw, lh),
            dt,
        );
    }

    fn present_and_sync_frame(
        &mut self,
        preview_scene: Option<&krui_core::PaintScene>,
        lw: u32,
        lh: u32,
        frame_start: Instant,
    ) {
        let need_upgrade = present_scene_and_check_upgrade(
            &mut self.session,
            &mut self.presenter,
            preview_scene,
            (lw, lh),
        );
        #[cfg(feature = "gpu")]
        if need_upgrade {
            self.upgrade_presenter_to_wgpu();
        }
        #[cfg(not(feature = "gpu"))]
        let _ = need_upgrade;
        self.last_present_activity = Some(Instant::now());
        self.sync_ime_only();
        sync_a11y_tree_if_ready(
            &mut self.session,
            &mut self.a11y_adapter,
            self.resize_coalescer.has_pending(),
        );
        self.update_window_title_after_frame(frame_start.elapsed().as_micros());
    }

    fn build_frame_scene_damaged(
        &mut self,
        lw: u32,
        lh: u32,
        _frame_start: Instant,
    ) -> Option<krui_core::PaintScene> {
        let cached = &mut self.session.cached_scene;
        let tree = &mut self.session.tree;
        let damage = self
            .session
            .reactive_session
            .enter(|| tree.build_paint_scene_with_damage_into(lw, lh, cached).1);
        #[cfg(all(feature = "preview", debug_assertions))]
        if let Some(watcher) = &mut self.hot_reloader {
            let overlays = watcher.overlays();
            let needs_decor = watcher.last_compile_error().is_some()
                || overlays.relayout
                || overlays.fps
                || overlays.hit
                || watcher.device_frame().is_some();
            if needs_decor {
                self.preview_decor_state = host::PreviewDecorState::Decorated;
                let build_us = _frame_start.elapsed().as_micros();
                let mut preview_scene = self.session.cached_scene.clone();
                watcher.decorate_paint_scene(&self.session.tree, &mut preview_scene, build_us);
                self.session.last_frame_damage = krui_core::FrameDamageOutput {
                    full_repaint: true,
                    ..Default::default()
                };
                return Some(preview_scene);
            }
        }
        #[cfg(all(feature = "preview", debug_assertions))]
        if self.preview_decor_state == host::PreviewDecorState::Decorated {
            self.preview_decor_state = host::PreviewDecorState::Clean;
            self.session.last_frame_damage = krui_core::FrameDamageOutput {
                full_repaint: true,
                ..Default::default()
            };
            return None;
        }
        self.session.last_frame_damage = damage;
        None
    }

    fn update_window_title_after_frame(&mut self, frame_us: u128) {
        #[cfg(all(feature = "preview", debug_assertions))]
        let reload_count = self.hot_reloader.as_ref().map_or(0, |w| w.reload_count());
        #[cfg(not(all(feature = "preview", debug_assertions)))]
        let reload_count = 0_u64;
        refresh_window_title(
            &mut self.hooks,
            &self.session,
            self.window
                .as_ref()
                .map(|w| (w, &mut self.last_window_title)),
            self.last_resize_event,
            (frame_us, reload_count),
        );
    }

    fn poll_preview_watcher_if_due(&mut self, _now: Instant) {
        #[cfg(all(feature = "preview", debug_assertions))]
        if _now.duration_since(self.last_hot_reload_check).as_millis() >= 150 {
            self.last_hot_reload_check = _now;
            if let Some(watcher) = &mut self.hot_reloader {
                let tree = &mut self.session.tree;
                let reloaded = self
                    .session
                    .reactive_session
                    .enter(|| watcher.poll_and_patch(tree).is_some());
                if reloaded {
                    let tick_effect = self.hooks.on_tick(&mut self.session);
                    self.apply_hook_effect(tick_effect);
                    if let Some(win) = &self.window {
                        win.request_redraw();
                    }
                }
            }
        }
    }
}

impl<H: WindowEventHooks> StandardWindowHost<H> {
    fn ensure_presenter_for_window(&mut self, arc_win: &Arc<Window>) {
        if self.presenter.is_none() {
            let phys = arc_win.inner_size();
            self.presenter = DesktopWindowPresenter::try_create_with_pacing(
                arc_win.clone(),
                &self.session,
                phys.width.max(1),
                phys.height.max(1),
                GpuResourceLimits::default(),
                self.options.pacing_mode,
            );
        }
    }

    #[cfg(feature = "gpu")]
    fn upgrade_presenter_to_wgpu(&mut self) {
        self.presenter = None;
        if let Some(arc_win) = &self.window {
            let phys = arc_win.inner_size();
            self.presenter = DesktopWindowPresenter::try_create_with_pacing(
                arc_win.clone(),
                &self.session,
                phys.width.max(1),
                phys.height.max(1),
                GpuResourceLimits::default(),
                self.options.pacing_mode,
            );
            self.session.last_frame_damage.full_repaint = true;
        }
    }

    fn compute_wait_flags(&mut self) -> (bool, bool, bool) {
        let is_minimized = self.window.as_ref().is_some_and(|w| {
            w.is_minimized() == Some(true)
                || w.inner_size().width == 0
                || w.inner_size().height == 0
        });
        let occluded = self.visibility.is_hidden() || is_minimized;
        let is_drag_autoscrolling =
            self.is_left_mouse_down && self.session.tree.is_text_drag_selecting();
        let has_anim = !occluded
            && (self
                .session
                .reactive_session
                .enter(|| self.session.clock.has_active_animations())
                || self.session.tree.has_active_transitions()
                || self.hooks.has_active_animations(&self.session)
                || is_drag_autoscrolling);
        #[cfg(all(feature = "preview", debug_assertions))]
        let has_watcher = self
            .hot_reloader
            .as_ref()
            .is_some_and(|w| w.needs_periodic_poll());
        #[cfg(not(all(feature = "preview", debug_assertions)))]
        let has_watcher = false;
        (occluded, has_anim, has_watcher)
    }

    fn update_idle_pacing(
        &mut self,
        event_loop: &ActiveEventLoop,
        tick_requested: bool,
        now: Instant,
        interval: std::time::Duration,
    ) {
        let is_input_focused = self.update_caret_blink(now);
        let idle_since_input = now.duration_since(self.last_caret_activity);
        let (occluded, has_anim, has_watcher) = self.compute_wait_flags();
        let deferred_due = absorb_deferred_redraw(
            &mut self.deferred_redraw_at,
            self.session.tree.take_deferred_redraw_delay(),
            now,
        );
        let paint_dirty = !occluded && self.session.tree.is_paint_dirty();
        let pacing = self.options.pacing_mode;
        let vsync_paced = self
            .presenter
            .as_ref()
            .is_some_and(DesktopWindowPresenter::is_vsync_paced);
        let anim_due = has_anim
            && (pacing != FramePacingMode::DisplayNative
                || vsync_paced
                || now.duration_since(self.last_frame) >= interval);
        if !tick_requested
            && (paint_dirty
                || anim_due
                || (!occluded && deferred_due)
                || (!occluded && pacing == FramePacingMode::Uncapped))
        {
            if let Some(win) = &self.window {
                win.request_redraw();
            }
        }
        let should_blink = !occluded
            && is_input_focused
            && self.visibility.is_focused()
            && idle_since_input < CARET_BLINK_IDLE_TIMEOUT;
        let base_flow = crate::session::clamp_display_native_deadline(
            compute_paced_idle_control_flow(
                !occluded,
                has_anim,
                should_blink,
                has_watcher,
                pacing,
                interval,
                now,
            ),
            pacing,
            has_anim,
            self.last_frame,
            interval,
            now,
        );
        let flow = merge_resize_control_flow(base_flow, &self.resize_coalescer, interval);
        let flow = merge_deadline_control_flow(
            flow,
            (!occluded).then_some(self.deferred_redraw_at).flatten(),
        );
        event_loop.set_control_flow(flow);
    }
}

impl<H: WindowEventHooks> ApplicationHandler<KruiWinitEvent> for StandardWindowHost<H> {
    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        self.presenter = None;
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(arc_win) = self.window.clone() {
            self.ensure_presenter_for_window(&arc_win);
            arc_win.request_redraw();
            return;
        }
        #[cfg(all(feature = "preview", debug_assertions))]
        if let Some(frame) = self.hot_reloader.as_ref().and_then(|w| w.device_frame()) {
            let (ow, oh) = frame.outer_window_size();
            self.session.width = ow;
            self.session.height = oh;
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
            return;
        };
        let scale_factor = win.scale_factor();
        self.session.set_scale_factor(scale_factor);
        let phys_size = win.inner_size();
        let logical = phys_size.to_logical::<u32>(scale_factor);
        self.session.width = logical.width.max(1);
        self.session.height = logical.height.max(1);
        if let Some(theme) = win.theme() {
            self.session
                .tree
                .set_system_color_scheme(map_winit_theme(theme));
        }
        let _ = self
            .session
            .tree
            .sync_viewport_and_media(self.session.width as f32, self.session.height as f32);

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
        let tick_effect = self.hooks.on_tick(&mut self.session);
        let tick_requested = tick_effect.is_some();
        self.apply_hook_effect(tick_effect);
        let hook_cmd = self.hooks.take_window_command(&mut self.session);
        apply_window_command_to_host(self, event_loop, hook_cmd);

        let now = Instant::now();
        self.poll_preview_watcher_if_due(now);
        if self
            .last_present_activity
            .is_some_and(|t| now.duration_since(t) >= std::time::Duration::from_secs(5))
        {
            self.last_present_activity = None;
            if let Some(presenter) = &mut self.presenter {
                presenter.trim_idle_resources();
            }
        }
        let interval = self.cached_monitor_interval;
        if let Some((rw, rh)) = self.resize_coalescer.take_if_due(now, interval) {
            self.apply_resize(rw, rh);
            if let Some(win) = &self.window {
                win.request_redraw();
            }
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
                self.session.reactive_session.enter(|| {
                    let _ = krui_signals::poll_async_tasks();
                });
                #[cfg(all(feature = "preview", debug_assertions))]
                if let Some(watcher) = &mut self.hot_reloader {
                    let tree = &mut self.session.tree;
                    let reloaded = self
                        .session
                        .reactive_session
                        .enter(|| watcher.poll_and_patch(tree).is_some());
                    if reloaded {
                        let tick_effect = self.hooks.on_tick(&mut self.session);
                        self.apply_hook_effect(tick_effect);
                    }
                }
                let tick_effect = self.hooks.on_tick(&mut self.session);
                self.apply_hook_effect(tick_effect);
                self.sync_and_redraw();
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
                        let tick_effect = self.hooks.on_tick(&mut self.session);
                        self.apply_hook_effect(tick_effect);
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
                self.session
                    .tree
                    .set_system_color_scheme(map_winit_theme(theme));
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
