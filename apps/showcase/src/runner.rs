//! `krui-showcase` 공용 실행기 (헤드리스 120Hz 검증·스크린샷·데스크탑 창 실행).

use super::features::{showcase_root_element, ShowcaseRuntimeBridge};
use super::services::{
    ColorSchemeMode, ComponentCategory, ShowcasePage, ShowcaseServices, ThemePack,
};
use super::{headless_verify, screenshots, ShowcaseFrameDriver};
use krui::*;

pub(crate) const WINDOW_WIDTH: u32 = 1280;
pub(crate) const WINDOW_HEIGHT: u32 = 840;

struct HeadlessWakeHub {
    wake_state: std::sync::Arc<(std::sync::Mutex<u64>, std::sync::Condvar)>,
}

impl UiWaker for HeadlessWakeHub {
    fn wake(&self) {
        let (lock, cvar) = &*self.wake_state;
        if let Ok(mut guard) = lock.lock() {
            *guard = guard.wrapping_add(1);
            cvar.notify_all();
        }
    }
}

struct HeadlessSyncContext {
    services: ShowcaseServices,
    wake_state: std::sync::Arc<(std::sync::Mutex<u64>, std::sync::Condvar)>,
    last_epoch: u64,
}

thread_local! {
    static HEADLESS_SYNC: std::cell::RefCell<Option<HeadlessSyncContext>> =
        const { std::cell::RefCell::new(None) };
}

struct GalleryWindowHooks {
    services: ShowcaseServices,
    bridge: ShowcaseRuntimeBridge,
    frame_driver: ShowcaseFrameDriver,
    applied_theme: ThemePack,
    applied_color_pack_idx: i32,
    applied_seed_hue: i32,
    applied_scheme_mode: ColorSchemeMode,
    applied_anim_paused: bool,
    hide_on_close: bool,
    host_3d: Option<crate::viewport3d::Gallery3dHost>,
    charts_3d: Option<super::charts3d_wgpu::Charts3dWgpuHost>,
    last_3d_mode: Option<i32>,
}

impl GalleryWindowHooks {
    fn new(services: ShowcaseServices, bridge: ShowcaseRuntimeBridge, hide_on_close: bool) -> Self {
        let frame_driver = ShowcaseFrameDriver::new(services.clone(), bridge.clone());
        Self {
            applied_theme: services.shell.theme(),
            applied_color_pack_idx: services.shell.color_pack_index(),
            applied_seed_hue: services.shell.custom_seed_hue(),
            applied_scheme_mode: services.shell.color_scheme_mode(),
            applied_anim_paused: services.shell.animations_paused(),
            hide_on_close,
            services,
            bridge,
            frame_driver,
            host_3d: None,
            charts_3d: None,
            last_3d_mode: None,
        }
    }

    fn sync_theme_and_scheme(&mut self, session: &mut EngineSession) -> bool {
        let target_theme = self.services.shell.theme();
        let target_color_idx = self.services.shell.color_pack_index();
        let target_hue = self.services.shell.custom_seed_hue();
        let target_scheme = self.services.shell.color_scheme_mode();
        if target_theme == self.applied_theme
            && target_color_idx == self.applied_color_pack_idx
            && target_hue == self.applied_seed_hue
            && target_scheme == self.applied_scheme_mode
        {
            return false;
        }
        let scheme_changed = target_scheme != self.applied_scheme_mode;
        self.applied_theme = target_theme;
        self.applied_color_pack_idx = target_color_idx;
        self.applied_seed_hue = target_hue;
        self.applied_scheme_mode = target_scheme;
        if scheme_changed {
            session
                .tree
                .set_color_scheme_preference(target_scheme.preference());
        }
        true
    }
}

impl WindowEventHooks for GalleryWindowHooks {
    fn on_tick(&mut self, session: &mut EngineSession) -> Option<Option<String>> {
        session.reactive_session.clone().enter(poll_async_tasks);
        let paused = self.services.shell.animations_paused();
        if paused != self.applied_anim_paused {
            self.applied_anim_paused = paused;
            session.tree.set_animations_paused(paused);
        }
        let mut redraw = self.sync_theme_and_scheme(session)
            | super::desktop_3d::tick_studio_3d_viewport(
                &mut self.host_3d,
                &mut self.last_3d_mode,
                session,
                &self.services,
                &self.bridge,
            );
        redraw |= super::desktop_3d::sync_charts3d_slot(
            &mut self.charts_3d,
            session,
            &self.services,
            &self.bridge,
        );
        redraw.then_some(None)
    }

    fn has_active_animations(&self, _session: &EngineSession) -> bool {
        self.frame_driver.has_active_animations()
    }

    fn on_frame(&mut self, session: &mut EngineSession, dt_secs: f32) {
        let _ = super::desktop_3d::sync_charts3d_slot(
            &mut self.charts_3d,
            session,
            &self.services,
            &self.bridge,
        );
        let driver = &self.frame_driver;
        let _ = session
            .reactive_session
            .clone()
            .enter(|| driver.tick(dt_secs));
        session.reactive_session.clone().enter(poll_async_tasks);
    }

    fn on_before_present(&mut self, session: &mut EngineSession, _dt_secs: f32) {
        super::desktop_3d::render_charts3d_before_present(
            &mut self.charts_3d,
            session,
            &self.services,
            &self.bridge,
        );
        super::desktop_3d::render_studio_3d_before_present(
            &mut self.host_3d,
            session,
            &self.services,
            &self.bridge,
        );
    }

    fn on_key_down(
        &mut self,
        session: &mut EngineSession,
        key_info: &KeyInfo,
        _mods: Mods,
    ) -> Option<Option<String>> {
        let key_name = key_name_for_keydown(key_info);
        if key_name == "Escape" {
            if session.tree.active_select_popup().is_some() {
                return None;
            }
            let shell = self.services.shell.clone();
            let dismissed = session.reactive_session.clone().enter(|| {
                let ok = shell.dismiss_top_overlay();
                if ok {
                    poll_async_tasks();
                }
                ok
            });
            return dismissed.then_some(None);
        }
        let target_theme = match key_name.as_str() {
            "F5" => ThemePack::Material,
            "F6" => ThemePack::Tailwind,
            _ => return None,
        };
        let shell = self.services.shell.clone();
        session.reactive_session.clone().enter(|| {
            shell.select_theme_pack(target_theme);
            poll_async_tasks();
        });
        self.applied_theme = target_theme;
        Some(None)
    }

    fn on_tray_event(&mut self, session: &mut EngineSession, ev: &TrayEvent) -> WindowCommand {
        super::desktop_tray::handle_gallery_tray_event(
            &self.services,
            &mut self.hide_on_close,
            session,
            ev,
        )
    }

    fn take_window_command(&mut self, _session: &mut EngineSession) -> WindowCommand {
        super::desktop_tray::take_gallery_window_command(&self.services)
    }
}

pub(crate) fn build_gallery_session(
    preference: RenderBackendPreference,
) -> (EngineSession, ShowcaseServices, ShowcaseRuntimeBridge) {
    let mut session = EngineSession::new(WINDOW_WIDTH, WINDOW_HEIGHT, preference);
    #[cfg(all(feature = "http-assets", not(target_arch = "wasm32")))]
    session.tree.set_asset_loader(std::sync::Arc::new(
        HttpAssetLoader::with_default_disk_cache(),
    ));
    let wake_state = std::sync::Arc::new((std::sync::Mutex::new(0_u64), std::sync::Condvar::new()));
    session
        .reactive_session
        .set_ui_waker(Some(std::sync::Arc::new(HeadlessWakeHub {
            wake_state: std::sync::Arc::clone(&wake_state),
        })));
    let services = ShowcaseServices::new_in_memory();
    let bridge = ShowcaseRuntimeBridge::new();
    let (srv_view, br_view) = (services.clone(), bridge.clone());
    session
        .tree
        .mount_with(move || showcase_root_element(srv_view, br_view));
    session
        .tree
        .set_color_scheme_preference(services.shell.color_scheme_mode().preference());
    session.reactive_session.clone().enter(poll_async_tasks);
    HEADLESS_SYNC.with(|cell| {
        *cell.borrow_mut() = Some(HeadlessSyncContext {
            services: services.clone(),
            wake_state,
            last_epoch: services.event_epoch(),
        });
    });
    (session, services, bridge)
}

fn wait_for_wake_step(
    wake_state: &(std::sync::Mutex<u64>, std::sync::Condvar),
    wake_snap: u64,
    deadline: std::time::Instant,
) {
    let rem = deadline.saturating_duration_since(std::time::Instant::now());
    if rem.is_zero() {
        return;
    }
    let (lock, cvar) = wake_state;
    if let Ok(guard) = lock.lock() {
        let _ = cvar.wait_timeout_while(guard, rem.min(std::time::Duration::from_millis(5)), |v| {
            *v == wake_snap
        });
    }
}

fn flush_headless_async(session: &EngineSession) {
    let Some((services, wake_state, last_epoch)) = HEADLESS_SYNC.with(|cell| {
        cell.borrow().as_ref().map(|c| {
            (
                c.services.clone(),
                std::sync::Arc::clone(&c.wake_state),
                c.last_epoch,
            )
        })
    }) else {
        let _ = session.reactive_session.clone().enter(poll_async_tasks);
        return;
    };
    let mut seen_epoch = services.event_epoch();
    if seen_epoch == last_epoch && !services.has_unpolled_streams() {
        let _ = session.reactive_session.clone().enter(poll_async_tasks);
        return;
    }
    let mut drained = false;
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(200);
    loop {
        let wake_snap = wake_state.0.lock().map(|g| *g).unwrap_or(0);
        if session.reactive_session.clone().enter(poll_async_tasks) {
            drained = true;
        }
        let cur_epoch = services.event_epoch();
        if cur_epoch != seen_epoch {
            seen_epoch = cur_epoch;
            drained = false;
            continue;
        }
        let wake_after = wake_state.0.lock().map(|g| *g).unwrap_or(wake_snap);
        if wake_after != wake_snap {
            continue;
        }
        if drained && !services.has_unpolled_streams() {
            break;
        }
        if std::time::Instant::now() >= deadline {
            break;
        }
        wait_for_wake_step(&wake_state, wake_snap, deadline);
    }
    HEADLESS_SYNC.with(|cell| {
        if let Some(ctx) = cell.borrow_mut().as_mut() {
            ctx.last_epoch = services.event_epoch();
        }
    });
}

pub(crate) fn wait_for_async_condition(session: &EngineSession, mut cond: impl FnMut() -> bool) {
    let _ = session.reactive_session.clone().enter(poll_async_tasks);
    if cond() {
        return;
    }
    let Some(wake_state) = HEADLESS_SYNC.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|c| std::sync::Arc::clone(&c.wake_state))
    }) else {
        return;
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(200);
    loop {
        let _ = session.reactive_session.clone().enter(poll_async_tasks);
        if cond() || std::time::Instant::now() >= deadline {
            break;
        }
        let (lock, cvar) = &*wake_state;
        if let Ok(guard) = lock.lock() {
            let snap = *guard;
            let rem = deadline.saturating_duration_since(std::time::Instant::now());
            let _ = cvar.wait_timeout_while(
                guard,
                rem.min(std::time::Duration::from_millis(10)),
                |v| *v == snap,
            );
        }
    }
}

pub(crate) fn step_showcase_frame(session: &mut EngineSession, dt_secs: f32) -> FrameTelemetry {
    flush_headless_async(session);
    let telemetry = session.step_frame(dt_secs);
    flush_headless_async(session);
    telemetry
}

fn apply_startup_cli_flags(
    args: &[String],
    session: &mut EngineSession,
    services: &ShowcaseServices,
) {
    if let Some(pack) = args
        .iter()
        .position(|a| a == "--theme")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| ThemePack::from_slug(s))
    {
        services.shell.select_theme_pack(pack);
    }
    if let Some(cat) = args
        .iter()
        .position(|a| a == "--category")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| ComponentCategory::from_slug(s))
    {
        services.shell.select_category(cat);
    }
    if let Some(page) = args
        .iter()
        .position(|a| a == "--page")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| ShowcasePage::from_slug(s))
    {
        services.shell.select_page(page);
    }
    session.reactive_session.clone().enter(poll_async_tasks);
}

pub(crate) fn run_cli() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(p) = args
        .iter()
        .position(|a| a == "--snapshot")
        .and_then(|i| args.get(i + 1))
    {
        return screenshots::dump_single_snapshot(std::path::Path::new(p));
    }
    if let Some(i) = args.iter().position(|a| a == "--screenshots") {
        let dir = args.get(i + 1).map_or("screenshots", String::as_str);
        return screenshots::dump_gallery_screenshots(std::path::Path::new(dir));
    }
    if args.iter().any(|a| a == "--headless") {
        return headless_verify::run_headless_verification();
    }
    let (mut session, services, bridge) = build_gallery_session(RenderBackendPreference::Auto);
    HEADLESS_SYNC.with(|cell| *cell.borrow_mut() = None);
    apply_startup_cli_flags(&args, &mut session, &services);
    let (opts, hide) = super::desktop_tray::build_gallery_window_options(&args, &services);
    let hooks = GalleryWindowHooks::new(services, bridge, hide);
    super::desktop_tray::run_gallery_window(session, hooks, opts);
}
