//! Pure domain service for showcase shell navigation, theme/color packs, overlays,
//! cross-panel status banner, and snackbar notifications.
//!
//! Zero KRui UI/Signal dependencies: communicates across horizontal slices via
//! [`LatestHub`] / [`LatestStream`] and deterministic async `Future` operations.

use super::domain_enums::{
    ActiveOverlay, ChartDemoTab, ColorSchemeMode, ComponentCategory, ShowcasePage, ThemePack,
    CUSTOM_COLOR_PACK_INDEX, DEFAULT_CUSTOM_SEED_HUE_DEG,
};
use super::domain_rows::{clamp_color_pack_index, color_pack_slug_for_index, wrap_seed_hue_deg};
use super::event_stream::{LatestHub, LatestStream};
use super::nav_action_enums::DrawerSection;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// Immutable configuration passed to [`InMemoryShellService::new`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShowcaseConfig {
    pub initial_page: ShowcasePage,
    pub initial_category: ComponentCategory,
    pub initial_theme: ThemePack,
    pub initial_color_scheme: ColorSchemeMode,
    pub initial_seed_hue_deg: i32,
}

impl Default for ShowcaseConfig {
    fn default() -> Self {
        Self {
            initial_page: ShowcasePage::Components,
            initial_category: ComponentCategory::Actions,
            initial_theme: ThemePack::Material,
            initial_color_scheme: ColorSchemeMode::System,
            initial_seed_hue_deg: DEFAULT_CUSTOM_SEED_HUE_DEG,
        }
    }
}

/// Boxed deterministic async result future used by `AsyncCommand`.
pub type ShellFuture = Pin<Box<dyn Future<Output = Result<String, String>> + Send>>;

/// Synchronized snackbar state published across communication & shell slices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SnackbarNotice {
    pub message: Option<String>,
    pub action_label: String,
}

/// Color pack and scheme state pushed reactively to horizontal chart slices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColorPackSyncEvent {
    pub pack_index: i32,
    pub custom_hue: i32,
    pub dark_mode: bool,
}

/// Core pure-Rust domain interface connecting horizontal showcase feature slices.
pub trait ShowcaseShellService: Send + Sync + 'static {
    fn page(&self) -> ShowcasePage;
    fn category(&self) -> ComponentCategory;
    fn select_page(&self, page: ShowcasePage);
    fn select_category(&self, category: ComponentCategory);
    fn subscribe_page(&self) -> LatestStream<ShowcasePage>;
    fn subscribe_category(&self) -> LatestStream<ComponentCategory>;

    fn theme(&self) -> ThemePack;
    fn color_scheme_mode(&self) -> ColorSchemeMode;
    fn animations_paused(&self) -> bool;
    fn select_theme_pack(&self, pack: ThemePack);
    fn set_color_scheme_mode(&self, mode: ColorSchemeMode);
    fn toggle_animations_paused(&self) -> bool;
    fn subscribe_theme(&self) -> LatestStream<ThemePack>;
    fn subscribe_color_scheme(&self) -> LatestStream<ColorSchemeMode>;
    fn subscribe_animations_paused(&self) -> LatestStream<bool>;

    fn color_pack_index(&self) -> i32;
    fn custom_seed_hue(&self) -> i32;
    fn select_color_pack(&self, idx: i32);
    fn set_custom_seed_hue(&self, hue: i32);
    fn subscribe_color_pack_sync(&self) -> LatestStream<ColorPackSyncEvent>;

    fn active_overlay(&self) -> ActiveOverlay;
    fn open_overlay(&self, overlay: ActiveOverlay);
    fn close_overlay(&self);
    fn dismiss_top_overlay(&self) -> bool;
    fn subscribe_overlay(&self) -> LatestStream<ActiveOverlay>;

    fn active_chart_tab(&self) -> ChartDemoTab;
    fn select_chart_tab(&self, tab: ChartDemoTab);
    fn subscribe_chart_tab(&self) -> LatestStream<ChartDemoTab>;

    fn drawer_section(&self) -> DrawerSection;
    fn select_drawer_section(&self, section: DrawerSection, close_overlay: bool);
    fn subscribe_drawer_section(&self) -> LatestStream<DrawerSection>;

    fn status_banner(&self) -> String;
    fn publish_status(&self, banner: String);
    fn subscribe_status_banner(&self) -> LatestStream<String>;

    fn snackbar_notice(&self) -> SnackbarNotice;
    fn show_snackbar(&self, message: String, action_label: String);
    fn dismiss_snackbar(&self);
    fn subscribe_snackbar(&self) -> LatestStream<SnackbarNotice>;

    fn tray_hide_requested(&self) -> bool;
    fn request_hide_to_tray(&self);
    fn take_tray_hide_request(&self) -> bool;
    fn subscribe_tray_hide(&self) -> LatestStream<bool>;

    fn confirm_dialog_async(&self) -> ShellFuture;
    fn export_theme_tokens_async(&self) -> ShellFuture;
    fn active_subscriber_count(&self) -> usize;
    fn event_epoch(&self) -> u64;
    fn has_unpolled_streams(&self) -> bool;
}

/// Thread-safe in-memory implementation of [`ShowcaseShellService`].
pub struct InMemoryShellService {
    page_hub: LatestHub<ShowcasePage>,
    category_hub: LatestHub<ComponentCategory>,
    theme_hub: LatestHub<ThemePack>,
    scheme_hub: LatestHub<ColorSchemeMode>,
    anim_paused_hub: LatestHub<bool>,
    color_pack_hub: LatestHub<ColorPackSyncEvent>,
    overlay_hub: LatestHub<ActiveOverlay>,
    chart_tab_hub: LatestHub<ChartDemoTab>,
    drawer_hub: LatestHub<DrawerSection>,
    banner_hub: LatestHub<String>,
    snackbar_hub: LatestHub<SnackbarNotice>,
    tray_hub: LatestHub<bool>,
    clipboard_sink: Mutex<String>,
    tray_pending: AtomicBool,
    activity: Arc<AtomicU64>,
}

impl Default for InMemoryShellService {
    fn default() -> Self {
        Self::new(ShowcaseConfig::default())
    }
}

impl InMemoryShellService {
    /// Creates an [`InMemoryShellService`] seeded with `config`.
    #[must_use]
    pub fn new(config: ShowcaseConfig) -> Self {
        Self::new_with_activity(config, Arc::new(AtomicU64::new(0)))
    }

    /// Creates an [`InMemoryShellService`] sharing `activity` across hubs.
    #[must_use]
    pub fn new_with_activity(config: ShowcaseConfig, activity: Arc<AtomicU64>) -> Self {
        let initial_banner = format!(
            "{} · {} — Slim State Holder 쇼케이스",
            config.initial_page.title(),
            config.initial_theme.display_name(),
        );
        let dark = config.initial_color_scheme == ColorSchemeMode::Dark;
        let hue = wrap_seed_hue_deg(config.initial_seed_hue_deg);
        Self {
            page_hub: LatestHub::new_with_activity(config.initial_page, Arc::clone(&activity)),
            category_hub: LatestHub::new_with_activity(
                config.initial_category,
                Arc::clone(&activity),
            ),
            theme_hub: LatestHub::new_with_activity(config.initial_theme, Arc::clone(&activity)),
            scheme_hub: LatestHub::new_with_activity(
                config.initial_color_scheme,
                Arc::clone(&activity),
            ),
            anim_paused_hub: LatestHub::new_with_activity(false, Arc::clone(&activity)),
            color_pack_hub: LatestHub::new_with_activity(
                ColorPackSyncEvent {
                    pack_index: 0,
                    custom_hue: hue,
                    dark_mode: dark,
                },
                Arc::clone(&activity),
            ),
            overlay_hub: LatestHub::new_with_activity(ActiveOverlay::None, Arc::clone(&activity)),
            chart_tab_hub: LatestHub::new_with_activity(
                ChartDemoTab::Stock50k,
                Arc::clone(&activity),
            ),
            drawer_hub: LatestHub::new_with_activity(
                DrawerSection::ProjectRoot,
                Arc::clone(&activity),
            ),
            banner_hub: LatestHub::new_with_activity(initial_banner, Arc::clone(&activity)),
            snackbar_hub: LatestHub::new_with_activity(
                SnackbarNotice {
                    message: None,
                    action_label: "실행 취소".to_string(),
                },
                Arc::clone(&activity),
            ),
            tray_hub: LatestHub::new_with_activity(false, Arc::clone(&activity)),
            clipboard_sink: Mutex::new(String::new()),
            tray_pending: AtomicBool::new(false),
            activity,
        }
    }

    /// Reads the latest serialized JSON string exported by `export_theme_tokens_async`.
    #[must_use]
    pub fn last_exported_tokens_json(&self) -> String {
        self.clipboard_sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn theme_tokens_json(&self) -> String {
        let theme = self.theme_hub.current();
        let sync = self.color_pack_hub.current();
        let scheme = self.scheme_hub.current();
        let motion = self.anim_paused_hub.current();
        let name = theme.display_name().replace('"', "\\\"");
        let slug = theme.slug().replace('"', "\\\"");
        let color_slug = color_pack_slug_for_index(sync.pack_index).replace('"', "\\\"");
        let spec = theme.shape_spec().replace('"', "\\\"");
        let seed_hue = sync.custom_hue;
        let scheme_lbl = scheme.label().replace('"', "\\\"");
        format!(
            r#"{{"theme":"{name}","data_theme":"{slug}","data_color":"{color_slug}","seed_hue":{seed_hue},"color_scheme":"{scheme_lbl}","reduced_motion":{motion},"shape_spec":"{spec}"}}"#
        )
    }
}

impl ShowcaseShellService for InMemoryShellService {
    fn page(&self) -> ShowcasePage {
        self.page_hub.current()
    }

    fn category(&self) -> ComponentCategory {
        self.category_hub.current()
    }

    fn select_page(&self, page: ShowcasePage) {
        self.page_hub.publish(page);
    }

    fn select_category(&self, category: ComponentCategory) {
        self.page_hub.publish(ShowcasePage::Components);
        self.category_hub.publish(category);
    }

    fn subscribe_page(&self) -> LatestStream<ShowcasePage> {
        self.page_hub.subscribe()
    }

    fn subscribe_category(&self) -> LatestStream<ComponentCategory> {
        self.category_hub.subscribe()
    }

    fn theme(&self) -> ThemePack {
        self.theme_hub.current()
    }

    fn color_scheme_mode(&self) -> ColorSchemeMode {
        self.scheme_hub.current()
    }

    fn animations_paused(&self) -> bool {
        self.anim_paused_hub.current()
    }

    fn select_theme_pack(&self, pack: ThemePack) {
        self.theme_hub.publish(pack);
    }

    fn set_color_scheme_mode(&self, mode: ColorSchemeMode) {
        self.scheme_hub.publish(mode);
        let dark = mode == ColorSchemeMode::Dark;
        self.color_pack_hub.update(|ev| ev.dark_mode = dark);
    }

    fn toggle_animations_paused(&self) -> bool {
        self.anim_paused_hub.update(|paused| {
            *paused = !*paused;
            *paused
        })
    }

    fn subscribe_theme(&self) -> LatestStream<ThemePack> {
        self.theme_hub.subscribe()
    }

    fn subscribe_color_scheme(&self) -> LatestStream<ColorSchemeMode> {
        self.scheme_hub.subscribe()
    }

    fn subscribe_animations_paused(&self) -> LatestStream<bool> {
        self.anim_paused_hub.subscribe()
    }

    fn color_pack_index(&self) -> i32 {
        self.color_pack_hub.current().pack_index
    }

    fn custom_seed_hue(&self) -> i32 {
        self.color_pack_hub.current().custom_hue
    }

    fn select_color_pack(&self, idx: i32) {
        let clamped = clamp_color_pack_index(idx);
        self.color_pack_hub.update(|ev| ev.pack_index = clamped);
    }

    fn set_custom_seed_hue(&self, hue: i32) {
        let wrapped = wrap_seed_hue_deg(hue);
        self.color_pack_hub.update(|ev| {
            ev.pack_index = CUSTOM_COLOR_PACK_INDEX;
            ev.custom_hue = wrapped;
        });
    }

    fn subscribe_color_pack_sync(&self) -> LatestStream<ColorPackSyncEvent> {
        self.color_pack_hub.subscribe()
    }

    fn active_overlay(&self) -> ActiveOverlay {
        self.overlay_hub.current()
    }

    fn open_overlay(&self, overlay: ActiveOverlay) {
        self.overlay_hub.publish(overlay);
    }

    fn close_overlay(&self) {
        self.overlay_hub.publish(ActiveOverlay::None);
    }

    fn dismiss_top_overlay(&self) -> bool {
        let current = self.overlay_hub.current();
        let Some(msg) = current.dismiss_message() else {
            return false;
        };
        self.overlay_hub.publish(ActiveOverlay::None);
        self.banner_hub.publish(msg.to_string());
        true
    }

    fn subscribe_overlay(&self) -> LatestStream<ActiveOverlay> {
        self.overlay_hub.subscribe()
    }

    fn active_chart_tab(&self) -> ChartDemoTab {
        self.chart_tab_hub.current()
    }

    fn select_chart_tab(&self, tab: ChartDemoTab) {
        self.chart_tab_hub.publish(tab);
    }

    fn subscribe_chart_tab(&self) -> LatestStream<ChartDemoTab> {
        self.chart_tab_hub.subscribe()
    }

    fn drawer_section(&self) -> DrawerSection {
        self.drawer_hub.current()
    }

    fn select_drawer_section(&self, section: DrawerSection, close_overlay: bool) {
        self.drawer_hub.publish(section);
        if close_overlay {
            self.overlay_hub.publish(ActiveOverlay::None);
        }
        self.banner_hub
            .publish(format!("서랍 탐색 이동: {}", section.label()));
    }

    fn subscribe_drawer_section(&self) -> LatestStream<DrawerSection> {
        self.drawer_hub.subscribe()
    }

    fn status_banner(&self) -> String {
        self.banner_hub.current()
    }

    fn publish_status(&self, banner: String) {
        self.banner_hub.publish(banner);
    }

    fn subscribe_status_banner(&self) -> LatestStream<String> {
        self.banner_hub.subscribe()
    }

    fn snackbar_notice(&self) -> SnackbarNotice {
        self.snackbar_hub.current()
    }

    fn show_snackbar(&self, message: String, action_label: String) {
        self.snackbar_hub.publish(SnackbarNotice {
            message: Some(message),
            action_label,
        });
    }

    fn dismiss_snackbar(&self) {
        self.snackbar_hub.publish(SnackbarNotice {
            message: None,
            action_label: String::new(),
        });
    }

    fn subscribe_snackbar(&self) -> LatestStream<SnackbarNotice> {
        self.snackbar_hub.subscribe()
    }

    fn tray_hide_requested(&self) -> bool {
        self.tray_pending.load(Ordering::Acquire)
    }

    fn request_hide_to_tray(&self) {
        self.tray_pending.store(true, Ordering::Release);
        self.tray_hub.publish(true);
        self.banner_hub.publish(
            "시스템 트레이로 창을 숨겼습니다. 트레이 아이콘을 눌러 다시 열 수 있습니다."
                .to_string(),
        );
    }

    fn take_tray_hide_request(&self) -> bool {
        let was_pending = self.tray_pending.swap(false, Ordering::AcqRel);
        if was_pending {
            self.tray_hub.publish(false);
        }
        was_pending
    }

    fn subscribe_tray_hide(&self) -> LatestStream<bool> {
        self.tray_hub.subscribe()
    }

    fn confirm_dialog_async(&self) -> ShellFuture {
        self.overlay_hub.publish(ActiveOverlay::None);
        let msg = "Dialog 확인됨 — 설정이 반영되었습니다.".to_string();
        self.banner_hub.publish(msg.clone());
        Box::pin(std::future::ready(Ok(msg)))
    }

    fn export_theme_tokens_async(&self) -> ShellFuture {
        let json = self.theme_tokens_json();
        *self
            .clipboard_sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = json.clone();
        self.overlay_hub.publish(ActiveOverlay::None);
        let theme_name = self.theme_hub.current().display_name();
        let color_slug = color_pack_slug_for_index(self.color_pack_hub.current().pack_index);
        let banner =
            format!("{theme_name} ({color_slug}) 테마 토큰 JSON을 클립보드에 복사했습니다.");
        self.banner_hub.publish(banner);
        Box::pin(std::future::ready(Ok(json)))
    }

    fn active_subscriber_count(&self) -> usize {
        self.page_hub.subscriber_count()
            + self.category_hub.subscriber_count()
            + self.theme_hub.subscriber_count()
            + self.scheme_hub.subscriber_count()
            + self.anim_paused_hub.subscriber_count()
            + self.color_pack_hub.subscriber_count()
            + self.overlay_hub.subscriber_count()
            + self.chart_tab_hub.subscriber_count()
            + self.drawer_hub.subscriber_count()
            + self.banner_hub.subscriber_count()
            + self.snackbar_hub.subscriber_count()
            + self.tray_hub.subscriber_count()
    }

    fn event_epoch(&self) -> u64 {
        self.activity.load(Ordering::Acquire)
    }

    fn has_unpolled_streams(&self) -> bool {
        self.page_hub.has_unpolled_items()
            || self.category_hub.has_unpolled_items()
            || self.theme_hub.has_unpolled_items()
            || self.scheme_hub.has_unpolled_items()
            || self.anim_paused_hub.has_unpolled_items()
            || self.color_pack_hub.has_unpolled_items()
            || self.overlay_hub.has_unpolled_items()
            || self.chart_tab_hub.has_unpolled_items()
            || self.drawer_hub.has_unpolled_items()
            || self.banner_hub.has_unpolled_items()
            || self.snackbar_hub.has_unpolled_items()
            || self.tray_hub.has_unpolled_items()
    }
}
