//! Core `StandardWindowHost`, `WindowVisibility`, and encapsulated sub-state modules for `window_loop`.

use crate::frame_pacing::{
    KruiWinitEvent, ResizeCoalescer, WindowEventHooks, active_monitor_interval, apply_window_cursor,
};
use crate::ime_adapter::{WinitImeStateCache, sync_window_ime_cursor_area_cached};
use crate::session::EngineSession;
use crate::softbuffer_presenter::DesktopWindowPresenter;
use crate::tray::{WindowCommand, WindowOptions};
use crate::tray_host::ActiveTrayHost;
use krui_host_api::{HostedApp, NextFrame, PlatformOutput};
use krui_scene::GpuResourceLimits;
use krui_style::CursorStyle;
use krui_ui_types::FramePacingMode;
use krui_ui_types::{Mods, Timestamp};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::dpi::PhysicalPosition;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::window::{CursorGrabMode, Window};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowVisibility {
    Focused,
    Unfocused,
    Hidden,
}

impl WindowVisibility {
    pub(crate) const fn is_focused(self) -> bool {
        matches!(self, Self::Focused)
    }

    pub(crate) const fn is_hidden(self) -> bool {
        matches!(self, Self::Hidden)
    }

    pub(crate) fn set_focused(&mut self, focused: bool) {
        if !self.is_hidden() {
            *self = if focused {
                Self::Focused
            } else {
                Self::Unfocused
            };
        }
    }

    fn reveal(&mut self) {
        if matches!(self, Self::Hidden) {
            *self = Self::Unfocused;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RepaintMode {
    Normal,
    ForceFull,
}

#[cfg(feature = "gpu")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum WgpuUpgradeState {
    Idle,
    SurfaceFailed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PointerLockState {
    Inactive,
    Locked,
    PendingUngrab,
}

impl PointerLockState {
    const fn is_locked(self) -> bool {
        matches!(self, Self::Locked)
    }
}

// [Domain Why]: WindowPlatformHandles and FramePacingState keep fields private to preserve
// invariant encapsulation and cap exposed sub-bucket fanout, while ImeFocusState and
// PointerCursorState expose plain value fields for native disjoint borrows.
pub(crate) struct WindowPlatformHandles {
    base_title: String,
    last_window_title: String,
    window: Option<Arc<Window>>,
    presenter: Option<DesktopWindowPresenter>,
    a11y_adapter: Option<accesskit_winit::Adapter>,
    tray_host: Option<ActiveTrayHost>,
    proxy: EventLoopProxy<KruiWinitEvent>,
}

struct CoalescedPointerInput {
    pending_cursor_pos: Option<PhysicalPosition<f64>>,
    pending_wheel_delta: Option<(f32, f32)>,
    last_touch_time: Instant,
}

pub(crate) struct PointerCursorState {
    pub(crate) cursor_pos: (f32, f32),
    pub(crate) is_left_mouse_down: bool,
    hook_pointer_buttons: u8,
    pub(crate) mods: Mods,
    current_cursor_style: CursorStyle,
    pointer_lock: PointerLockState,
    coalesced: CoalescedPointerInput,
}

pub(crate) struct ImeFocusState {
    pub(crate) visibility: WindowVisibility,
    pub(crate) a11y_dirty: bool,
    ime_cache: WinitImeStateCache,
    pub(crate) last_caret_activity: Instant,
}

struct WindowResizeState {
    coalescer: ResizeCoalescer,
    monitor_interval: Duration,
    refresh_estimator: crate::frame_pacing::RefreshRateEstimator,
    last_event: Option<Instant>,
}

pub(crate) struct FramePacingState {
    epoch: Instant,
    last_frame: Instant,
    last_present_activity: Option<Instant>,
    deferred_redraw_at: Option<Instant>,
    repaint_mode: RepaintMode,
    needs_ui_commit: bool,
    resize: WindowResizeState,
    #[cfg(feature = "gpu")]
    wgpu_upgrade_state: WgpuUpgradeState,
}

pub(crate) struct StandardWindowHost<A: HostedApp, H: WindowEventHooks<A>> {
    pub(crate) session: EngineSession<A>,
    pub(crate) hooks: H,
    options: WindowOptions,
    pub(crate) platform: WindowPlatformHandles,
    pub(crate) pointer: PointerCursorState,
    pub(crate) ime_focus: ImeFocusState,
    pub(crate) pacing: FramePacingState,
}

#[derive(Clone, Copy)]
pub(crate) struct CursorLockSyncSpec {
    pub(crate) focused: bool,
    pub(crate) want_lock: bool,
    pub(crate) next_cursor: CursorStyle,
}

impl WindowPlatformHandles {
    pub(crate) fn base_title(&self) -> &str {
        &self.base_title
    }

    pub(crate) fn has_tray(&self) -> bool {
        self.tray_host.is_some()
    }

    pub(crate) fn shutdown_tray(&mut self) {
        self.tray_host = None;
    }

    pub(crate) fn drop_presenter(&mut self) {
        self.presenter = None;
    }

    pub(crate) fn trim_idle_presenter(&mut self) {
        if let Some(presenter) = &mut self.presenter {
            presenter.trim_idle_resources();
        }
    }

    pub(crate) fn resize_presenter(&mut self, width: u32, height: u32) {
        if let Some(presenter) = &mut self.presenter {
            presenter.resize(width, height);
        }
    }

    pub(crate) fn request_redraw(&self) {
        if let Some(win) = &self.window {
            win.request_redraw();
        }
    }

    pub(crate) fn inner_size(&self) -> Option<winit::dpi::PhysicalSize<u32>> {
        self.window.as_ref().map(|w| w.inner_size())
    }

    pub(crate) fn is_minimized_or_zero_sized(&self) -> bool {
        self.window.as_ref().is_some_and(|w| {
            w.is_minimized() == Some(true)
                || w.inner_size().width == 0
                || w.inner_size().height == 0
        })
    }

    pub(crate) fn active_monitor_interval(&self) -> Duration {
        active_monitor_interval(self.window.as_deref())
    }

    pub(crate) fn has_reported_refresh_rate(&self) -> bool {
        crate::frame_pacing::reported_monitor_millihertz(self.window.as_deref()).is_some()
    }

    pub(crate) fn is_vsync_paced(&self) -> bool {
        self.presenter
            .as_ref()
            .is_some_and(DesktopWindowPresenter::is_vsync_paced)
    }

    pub(crate) fn redraw_existing_window<A: HostedApp>(
        &mut self,
        session: &EngineSession<A>,
        pacing: FramePacingMode,
    ) -> bool {
        let Some(arc_win) = self.window.as_ref() else {
            return false;
        };
        if self.presenter.is_none() {
            let phys = arc_win.inner_size();
            self.presenter = DesktopWindowPresenter::try_create_with_pacing(
                Arc::clone(arc_win),
                &session.renderer,
                phys.width.max(1),
                phys.height.max(1),
                GpuResourceLimits::default(),
                pacing,
            );
        }
        arc_win.request_redraw();
        true
    }

    pub(crate) fn attach_window<A: HostedApp>(
        &mut self,
        arc_win: Arc<Window>,
        session: &EngineSession<A>,
        options: &WindowOptions,
        visible: bool,
    ) -> Duration {
        let a11y_adapter =
            accesskit_winit::Adapter::with_event_loop_proxy(&arc_win, self.proxy.clone());
        if self.tray_host.is_none() {
            self.tray_host = options.tray.as_ref().and_then(ActiveTrayHost::try_new);
        }
        if visible {
            arc_win.set_visible(true);
        }
        let phys_size = arc_win.inner_size();
        self.presenter = DesktopWindowPresenter::try_create_with_pacing(
            Arc::clone(&arc_win),
            &session.renderer,
            phys_size.width.max(1),
            phys_size.height.max(1),
            GpuResourceLimits::default(),
            options.pacing_mode,
        );
        self.a11y_adapter = Some(a11y_adapter);
        let interval = active_monitor_interval(Some(&arc_win));
        self.window = Some(arc_win);
        interval
    }

    pub(crate) fn process_a11y_event(&mut self, event: &WindowEvent) {
        if let (Some(win), Some(adapter)) = (&self.window, &mut self.a11y_adapter) {
            adapter.process_event(win, event);
        }
    }

    pub(crate) fn publish_initial_a11y_tree<A: HostedApp>(
        &mut self,
        session: &mut EngineSession<A>,
    ) -> bool {
        let Some(adapter) = &mut self.a11y_adapter else {
            return false;
        };
        adapter.update_if_active(|| session.app_mut().semantics().into_accesskit_update());
        true
    }

    pub(crate) fn sync_a11y_if_ready<A: HostedApp>(
        &mut self,
        session: &mut EngineSession<A>,
        a11y_dirty: &mut bool,
        pending_resize: bool,
    ) {
        super::redraw_ops::sync_a11y_tree_if_ready(
            session,
            &mut self.a11y_adapter,
            a11y_dirty,
            pending_resize,
        );
    }

    pub(crate) fn present_frame<A: HostedApp>(
        &mut self,
        session: &mut EngineSession<A>,
        now_ts: Timestamp,
    ) -> (bool, NextFrame, PlatformOutput) {
        super::redraw_ops::present_scene_and_check_upgrade(session, &mut self.presenter, now_ts)
    }

    pub(crate) fn compose_only_frame<A: HostedApp>(
        &mut self,
        session: &mut EngineSession<A>,
        now_ts: Timestamp,
    ) -> bool {
        super::redraw_ops::compose_only_and_check_upgrade(session, &mut self.presenter, now_ts)
    }

    pub(crate) fn refresh_title<A: HostedApp, H: WindowEventHooks<A>>(
        &mut self,
        hooks: &mut H,
        session: &EngineSession<A>,
        last_resize_event: Option<Instant>,
        frame_us: u128,
    ) {
        let target = self
            .window
            .as_ref()
            .map(|w| (w, &mut self.last_window_title));
        super::redraw_ops::refresh_window_title(
            hooks,
            session,
            target,
            last_resize_event,
            (frame_us, 0),
        );
    }

    pub(crate) fn sync_cursor_and_pointer_lock(
        &self,
        pointer: &mut PointerCursorState,
        spec: CursorLockSyncSpec,
    ) {
        if let Some(win) = self.window.as_deref() {
            pointer.apply_pointer_lock_and_cursor(win, spec);
        }
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn needs_wgpu_upgrade(&self, backend_kind: krui_scene::ActiveBackendKind) -> bool {
        backend_kind == krui_scene::ActiveBackendKind::Wgpu
            && self
                .presenter
                .as_ref()
                .is_some_and(DesktopWindowPresenter::is_softbuffer)
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn try_upgrade_presenter_to_wgpu<A: HostedApp>(
        &mut self,
        session: &EngineSession<A>,
        pacing: FramePacingMode,
    ) -> Option<bool> {
        let arc_win = self.window.as_ref()?;
        let phys = arc_win.inner_size();
        match krui_renderer::WindowSurfacePresenter::try_new_with_config(
            Arc::clone(arc_win),
            session.renderer.gpu_context(),
            krui_renderer::SurfacePresenterConfig {
                width: phys.width.max(1),
                height: phys.height.max(1),
                limits: GpuResourceLimits::default(),
                pacing,
                runtime_config: session.renderer.runtime_config(),
            },
        ) {
            Some(mut wgpu_presenter) => {
                wgpu_presenter.prewarm();
                self.presenter = Some(DesktopWindowPresenter::Wgpu(Box::new(wgpu_presenter)));
                arc_win.request_redraw();
                Some(true)
            }
            None => {
                if self.presenter.is_none() {
                    self.presenter = DesktopWindowPresenter::try_create_with_pacing(
                        Arc::clone(arc_win),
                        &session.renderer,
                        phys.width.max(1),
                        phys.height.max(1),
                        GpuResourceLimits::default(),
                        pacing,
                    );
                }
                Some(false)
            }
        }
    }
}

impl PointerCursorState {
    pub(crate) const fn is_locked(&self) -> bool {
        self.pointer_lock.is_locked()
    }

    pub(crate) const fn hook_has_capture(&self) -> bool {
        self.hook_pointer_buttons != 0
    }

    pub(crate) fn queue_cursor_pos(&mut self, pos: PhysicalPosition<f64>) {
        self.coalesced.pending_cursor_pos = Some(pos);
    }

    pub(crate) fn take_pending_cursor_pos(&mut self) -> Option<PhysicalPosition<f64>> {
        self.coalesced.pending_cursor_pos.take()
    }

    pub(crate) fn queue_wheel_delta(&mut self, next: (f32, f32)) {
        let acc = match self.coalesced.pending_wheel_delta {
            Some((px, py)) => (px + next.0, py + next.1),
            None => next,
        };
        self.coalesced.pending_wheel_delta = Some(acc);
    }

    pub(crate) fn take_pending_wheel_delta(&mut self) -> Option<(f32, f32)> {
        self.coalesced.pending_wheel_delta.take()
    }

    pub(crate) fn begin_cursor_move(&mut self, cur_pos: (f32, f32)) -> ((f32, f32), bool, bool) {
        let prev = self.cursor_pos;
        self.cursor_pos = cur_pos;
        (prev, self.is_left_mouse_down, self.hook_has_capture())
    }

    pub(crate) fn capture_hook_button(&mut self, bit: u8) {
        self.hook_pointer_buttons |= bit;
    }

    pub(crate) fn try_release_hook_button(&mut self, bit: u8) -> bool {
        let was_hook = (self.hook_pointer_buttons & bit) != 0;
        if was_hook {
            self.hook_pointer_buttons &= !bit;
        }
        was_hook
    }

    pub(crate) fn on_focus_lost(&mut self) -> bool {
        self.is_left_mouse_down = false;
        self.mods = Mods::default();
        let had_capture = self.hook_has_capture();
        self.hook_pointer_buttons = 0;
        had_capture
    }

    pub(crate) fn step_touch_dt(&mut self, now: Instant) -> f32 {
        let dt = now
            .duration_since(self.coalesced.last_touch_time)
            .as_secs_f32()
            .clamp(0.0001, 0.05);
        self.coalesced.last_touch_time = now;
        dt
    }

    fn apply_pointer_lock_and_cursor(&mut self, win: &Window, spec: CursorLockSyncSpec) {
        let CursorLockSyncSpec {
            focused,
            want_lock,
            next_cursor,
        } = spec;
        if self.pointer_lock == PointerLockState::PendingUngrab
            && !want_lock
            && focused
            && win.set_cursor_grab(CursorGrabMode::None).is_ok()
        {
            self.pointer_lock = PointerLockState::Inactive;
        }
        if want_lock != self.pointer_lock.is_locked() {
            if want_lock {
                let grab_ok = win
                    .set_cursor_grab(CursorGrabMode::Locked)
                    .or_else(|_| win.set_cursor_grab(CursorGrabMode::Confined))
                    .is_ok();
                self.pointer_lock = if grab_ok {
                    PointerLockState::Locked
                } else {
                    PointerLockState::Inactive
                };
                win.set_cursor_visible(!grab_ok);
            } else {
                let ok = win.set_cursor_grab(CursorGrabMode::None).is_ok();
                self.pointer_lock = if ok {
                    PointerLockState::Inactive
                } else {
                    PointerLockState::PendingUngrab
                };
                win.set_cursor_visible(true);
            }
        }
        if !self.pointer_lock.is_locked() && next_cursor != self.current_cursor_style {
            self.current_cursor_style = next_cursor;
            apply_window_cursor(win, next_cursor, false);
        }
    }
}

impl ImeFocusState {
    pub(crate) fn record_a11y_dirty(&mut self, dirty: bool) -> bool {
        let prev = self.a11y_dirty;
        self.a11y_dirty |= dirty;
        dirty && !prev
    }

    pub(crate) fn invalidate_ime_cursor_area(&mut self) {
        self.ime_cache.invalidate_cursor_area();
    }
}

impl FramePacingState {
    pub(crate) const fn last_frame(&self) -> Instant {
        self.last_frame
    }

    pub(crate) fn step_frame_dt(&mut self, now: Instant) -> f32 {
        let dt = now
            .duration_since(self.last_frame)
            .as_secs_f32()
            .clamp(0.0005, 0.05);
        self.last_frame = now;
        dt
    }

    pub(crate) fn absorb_deferred_delay(&mut self, delay: Option<Duration>, now: Instant) -> bool {
        crate::frame_pacing::absorb_deferred_redraw(&mut self.deferred_redraw_at, delay, now)
    }

    pub(crate) fn deferred_redraw_at(&self) -> Option<Instant> {
        self.deferred_redraw_at
    }

    pub(crate) fn take_force_full_repaint(&mut self) -> bool {
        std::mem::replace(&mut self.repaint_mode, RepaintMode::Normal) == RepaintMode::ForceFull
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn request_force_full_repaint(&mut self) {
        self.repaint_mode = RepaintMode::ForceFull;
        self.needs_ui_commit = true;
    }

    pub(crate) const fn needs_ui_commit(&self) -> bool {
        self.needs_ui_commit
    }

    pub(crate) fn mark_needs_ui_commit(&mut self) {
        self.needs_ui_commit = true;
    }

    pub(crate) fn clear_needs_ui_commit(&mut self) {
        self.needs_ui_commit = false;
    }

    pub(crate) fn mark_present_activity(&mut self, now: Instant, has_reported_hz: bool) {
        self.last_present_activity = Some(now);
        self.resize.refresh_estimator.record_present(now);
        if !has_reported_hz && let Some(est) = self.resize.refresh_estimator.estimated_interval() {
            self.resize.monitor_interval = est;
        }
    }

    pub(crate) fn take_idle_trim_due(&mut self, now: Instant) -> bool {
        let due = self
            .last_present_activity
            .is_some_and(|t| now.duration_since(t) >= Duration::from_secs(5));
        if due {
            self.last_present_activity = None;
        }
        due
    }

    pub(crate) fn monitor_interval(&self) -> Duration {
        self.resize.monitor_interval
    }

    pub(crate) fn set_monitor_interval(&mut self, interval: Duration) {
        self.resize.monitor_interval = interval;
    }

    pub(crate) fn queue_resize(&mut self, width: u32, height: u32, now: Instant) -> bool {
        self.resize.coalescer.queue(width, height);
        self.resize.last_event = Some(now);
        self.resize
            .coalescer
            .is_due(now, self.resize.monitor_interval)
    }

    pub(crate) fn take_due_resize(&mut self, now: Instant) -> Option<(u32, u32)> {
        self.resize
            .coalescer
            .take_if_due(now, self.resize.monitor_interval)
    }

    pub(crate) fn mark_resize_flushed(&mut self, now: Instant) {
        self.resize.coalescer.mark_flushed(now);
    }

    pub(crate) fn has_pending_resize(&self) -> bool {
        self.resize.coalescer.has_pending()
    }

    pub(crate) fn resize_coalescer(&self) -> &ResizeCoalescer {
        &self.resize.coalescer
    }

    pub(crate) fn last_resize_event(&self) -> Option<Instant> {
        self.resize.last_event
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn reset_wgpu_upgrade_state(&mut self) {
        self.wgpu_upgrade_state = WgpuUpgradeState::Idle;
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn mark_wgpu_upgrade_failed(&mut self) {
        self.wgpu_upgrade_state = WgpuUpgradeState::SurfaceFailed;
    }

    #[cfg(feature = "gpu")]
    pub(crate) const fn can_attempt_wgpu_upgrade(&self) -> bool {
        !matches!(self.wgpu_upgrade_state, WgpuUpgradeState::SurfaceFailed)
    }
}

impl<A: HostedApp, H: WindowEventHooks<A>> StandardWindowHost<A, H> {
    pub(crate) fn options(&self) -> &WindowOptions {
        &self.options
    }

    pub(crate) fn attach_window(&mut self, arc_win: Arc<Window>, visible: bool) -> Duration {
        let interval = self
            .platform
            .attach_window(arc_win, &self.session, &self.options, visible);
        self.pacing.set_monitor_interval(interval);
        interval
    }

    pub(crate) fn new(
        title: &str,
        session: EngineSession<A>,
        hooks: H,
        options: WindowOptions,
        proxy: EventLoopProxy<KruiWinitEvent>,
        now: Instant,
    ) -> Self {
        let start_hidden = options.start_hidden;
        Self {
            session,
            hooks,
            options,
            platform: WindowPlatformHandles {
                base_title: title.to_string(),
                last_window_title: title.to_string(),
                window: None,
                presenter: None,
                a11y_adapter: None,
                tray_host: None,
                proxy,
            },
            pointer: PointerCursorState {
                cursor_pos: (0.0, 0.0),
                is_left_mouse_down: false,
                hook_pointer_buttons: 0,
                mods: Mods::default(),
                current_cursor_style: CursorStyle::Default,
                pointer_lock: PointerLockState::Inactive,
                coalesced: CoalescedPointerInput {
                    pending_cursor_pos: None,
                    pending_wheel_delta: None,
                    last_touch_time: now,
                },
            },
            ime_focus: ImeFocusState {
                visibility: if start_hidden {
                    WindowVisibility::Hidden
                } else {
                    WindowVisibility::Focused
                },
                a11y_dirty: false,
                ime_cache: WinitImeStateCache::default(),
                last_caret_activity: now,
            },
            pacing: FramePacingState {
                epoch: now,
                last_frame: now,
                last_present_activity: Some(now),
                deferred_redraw_at: None,
                repaint_mode: RepaintMode::Normal,
                needs_ui_commit: true,
                resize: WindowResizeState {
                    coalescer: ResizeCoalescer::new(now),
                    monitor_interval: crate::frame_pacing::monitor_refresh_interval(None),
                    refresh_estimator: crate::frame_pacing::RefreshRateEstimator::new(),
                    last_event: None,
                },
                #[cfg(feature = "gpu")]
                wgpu_upgrade_state: WgpuUpgradeState::Idle,
            },
        }
    }

    pub(crate) fn sync_ime_only(&mut self) {
        if let Some(win) = &self.platform.window {
            sync_window_ime_cursor_area_cached(
                win,
                &self.session.last_platform.ime,
                &mut self.ime_focus.ime_cache,
            );
        }
    }

    pub(crate) fn now_ts(&self) -> Timestamp {
        Timestamp::from_micros(self.pacing.epoch.elapsed().as_micros() as u64)
    }

    pub(crate) fn apply_platform_window_title(&mut self, title: String) {
        if title != self.platform.last_window_title {
            if let Some(win) = &self.platform.window {
                win.set_title(&title);
            }
            self.platform.last_window_title = title;
        }
    }
}

fn reveal_host_window<A: HostedApp, H: WindowEventHooks<A>>(host: &mut StandardWindowHost<A, H>) {
    host.ime_focus.visibility.reveal();
    if let Some(win) = &host.platform.window {
        win.set_visible(true);
        win.set_minimized(false);
        win.focus_window();
        win.request_redraw();
    }
}

fn hide_host_window<A: HostedApp, H: WindowEventHooks<A>>(host: &mut StandardWindowHost<A, H>) {
    host.ime_focus.visibility = WindowVisibility::Hidden;
    host.pointer.is_left_mouse_down = false;
    host.pointer.hook_pointer_buttons = 0;
    if let Some(win) = &host.platform.window {
        win.set_visible(false);
    }
}

/// Applies a [`WindowCommand`] returned by a tray handler or window close policy.
pub(crate) fn apply_window_command_to_host<A: HostedApp, H: WindowEventHooks<A>>(
    host: &mut StandardWindowHost<A, H>,
    event_loop: &ActiveEventLoop,
    cmd: WindowCommand,
) {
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
            host.platform.tray_host = None;
            event_loop.exit();
        }
        WindowCommand::SetCloseBehavior(behavior) => {
            host.options.close_behavior = behavior;
        }
        WindowCommand::SetTrayTooltip(tip) => {
            if let Some(tray) = &host.platform.tray_host {
                tray.set_tooltip(&tip);
            }
        }
        WindowCommand::RebuildTrayMenu(items) => {
            if let Some(tray) = &host.platform.tray_host {
                tray.set_menu(&items);
            }
        }
        WindowCommand::UpdateCloseBehaviorAndMenu {
            close_behavior,
            menu_items,
        } => {
            host.options.close_behavior = close_behavior;
            if let Some(tray) = &host.platform.tray_host {
                tray.set_menu(&menu_items);
            }
        }
    }
}
