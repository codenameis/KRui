//! Desktop `winit` window event loop (`EventLoop::<KruiWinitEvent>`), `UiWaker` registration,
//! `softbuffer` CPU fallback presenter, and live `accesskit_winit::Adapter` integration.

mod app_handler;
pub(crate) mod host;
mod redraw_ops;
use redraw_ops::{
    present_scene_and_check_upgrade, refresh_window_title, sync_a11y_tree_if_ready,
    tick_session_animations_and_hooks,
};

use crate::frame_pacing::{
    absorb_deferred_redraw, merge_deadline_control_flow, merge_resize_control_flow,
};
pub use crate::frame_pacing::{
    apply_key_action, compute_idle_control_flow, compute_paced_idle_control_flow,
    compute_window_idle_control_flow, key_info_from_logical_key, key_info_from_winit,
    monitor_refresh_interval, touch_phase_from_winit, AnimationActivity, CaretBlinkState,
    IdlePacingInput, KruiWinitEvent, ResizeCoalescer, WindowEventHooks, CARET_BLINK_IDLE_TIMEOUT,
};
use crate::softbuffer_presenter::DesktopWindowPresenter;
pub(crate) use host::{ActiveTrayHost, StandardWindowHost};
use krui_core::GpuResourceLimits;
use krui_style::FramePacingMode;
use std::sync::Arc;
use std::time::Instant;
use winit::event::KeyEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

impl<H: WindowEventHooks> StandardWindowHost<H> {
    pub(crate) fn apply_hook_effect(&mut self, effect: Option<Option<String>>) {
        if effect.is_some() {
            self.sync_and_redraw();
        }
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
        if self.is_occluded_or_zero_sized() {
            return;
        }
        self.flush_pending_pointer_input();
        let now = Instant::now();
        if let Some((rw, rh)) = self
            .resize_coalescer
            .take_if_due(now, self.cached_monitor_interval)
        {
            self.apply_resize(rw, rh);
        }
        let dt = now
            .duration_since(self.last_frame)
            .as_secs_f32()
            .clamp(1.0 / 2000.0, 0.05);
        self.last_frame = now;
        let frame_start = Instant::now();
        let rs = self.session.reactive_session.clone();
        let _ = rs.enter(|| self.hooks.on_turn_flush(&mut self.session));
        let (lw, lh) = (self.session.width, self.session.height);
        self.tick_frame_animations(lw, lh, dt);
        self.build_frame_scene_damaged(lw, lh);
        rs.enter(|| self.hooks.on_before_present(&mut self.session, dt));
        if self.session.tree.is_paint_dirty() {
            let first_damage = std::mem::take(&mut self.session.last_frame_damage);
            self.build_frame_scene_damaged(lw, lh);
            crate::session::merge_frame_damage(&mut self.session.last_frame_damage, first_damage);
        }
        #[cfg(feature = "gpu")]
        {
            let gpu_upgraded = self.session.renderer.poll_gpu_upgrade();
            if gpu_upgraded {
                self.wgpu_upgrade_state = crate::window_loop::host::WgpuUpgradeState::Idle;
            }
            if gpu_upgraded
                || (self.wgpu_upgrade_state
                    != crate::window_loop::host::WgpuUpgradeState::SurfaceFailed
                    && self.session.renderer.backend_kind() == krui_core::ActiveBackendKind::Wgpu
                    && self
                        .presenter
                        .as_ref()
                        .is_some_and(DesktopWindowPresenter::is_softbuffer))
            {
                self.upgrade_presenter_to_wgpu();
            }
        }
        self.present_and_sync_frame(lw, lh, frame_start);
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

    fn present_and_sync_frame(&mut self, lw: u32, lh: u32, frame_start: Instant) {
        let need_upgrade =
            present_scene_and_check_upgrade(&mut self.session, &mut self.presenter, (lw, lh));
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

    fn build_frame_scene_damaged(&mut self, lw: u32, lh: u32) {
        let cached = &mut self.session.cached_scene;
        let tree = &mut self.session.tree;
        let mut damage = self
            .session
            .reactive_session
            .enter(|| tree.build_paint_scene_with_damage_into(lw, lh, cached).1);
        if std::mem::replace(
            &mut self.repaint_mode,
            crate::window_loop::host::RepaintMode::Normal,
        ) == crate::window_loop::host::RepaintMode::ForceFull
        {
            damage.full_repaint = true;
        }
        self.session.last_frame_damage = damage;
    }

    fn update_window_title_after_frame(&mut self, frame_us: u128) {
        refresh_window_title(
            &mut self.hooks,
            &self.session,
            self.window
                .as_ref()
                .map(|w| (w, &mut self.last_window_title)),
            self.last_resize_event,
            (frame_us, 0),
        );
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
        let Some(arc_win) = self.window.clone() else {
            return;
        };
        let phys = arc_win.inner_size();
        if let Some(wgpu_presenter) = krui_renderer::WindowSurfacePresenter::try_new_with_pacing(
            arc_win.clone(),
            self.session.renderer.gpu_context(),
            phys.width.max(1),
            phys.height.max(1),
            GpuResourceLimits::default(),
            self.options.pacing_mode,
        ) {
            self.presenter = Some(DesktopWindowPresenter::Wgpu(Box::new(wgpu_presenter)));
            self.wgpu_upgrade_state = crate::window_loop::host::WgpuUpgradeState::Idle;
            self.session.last_frame_damage.full_repaint = true;
            self.repaint_mode = crate::window_loop::host::RepaintMode::ForceFull;
            arc_win.request_redraw();
        } else {
            self.wgpu_upgrade_state = crate::window_loop::host::WgpuUpgradeState::SurfaceFailed;
            if self.presenter.is_none() {
                self.ensure_presenter_for_window(&arc_win);
            }
        }
    }

    pub(crate) fn is_occluded_or_zero_sized(&self) -> bool {
        self.visibility.is_hidden()
            || self.window.as_ref().is_some_and(|w| {
                w.is_minimized() == Some(true)
                    || w.inner_size().width == 0
                    || w.inner_size().height == 0
            })
    }

    fn compute_wait_flags(&mut self) -> (bool, bool) {
        let occluded = self.is_occluded_or_zero_sized();
        let is_drag_autoscrolling =
            self.is_left_mouse_down && self.session.tree.is_text_drag_selecting();
        self.session.tree.flush_pending_restyle_if_dirty();
        let has_anim = !occluded
            && (self
                .session
                .reactive_session
                .enter(|| self.session.clock.has_active_animations())
                || self.session.tree.has_active_transitions()
                || self
                    .session
                    .reactive_session
                    .enter(|| self.hooks.has_active_animations(&self.session))
                || is_drag_autoscrolling);
        (occluded, has_anim)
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
        let (occluded, has_anim) = self.compute_wait_flags();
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
            && (vsync_paced
                || pacing == FramePacingMode::Uncapped
                || now.duration_since(self.last_frame) >= interval);
        if !tick_requested && (paint_dirty || anim_due || (!occluded && deferred_due)) {
            if let Some(win) = &self.window {
                win.request_redraw();
            }
        }
        let should_blink = !occluded
            && is_input_focused
            && self.visibility.is_focused()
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
                pacing,
                monitor_interval: interval,
                now,
            }),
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
