//! Track 1 root [`ShowcaseState`] (`#[state_holder(from = ShowcaseAppState)]`) unifying
//! Component, 3D Viewport, Chart, and Overlay showcase pages.

#[macro_use]
pub mod enums;

pub mod app_state;
pub mod catalog;
pub mod charts_3d_state;
pub mod charts_demo_data;
pub mod charts_live_and_3d;
pub mod charts_pivot_state;
pub mod charts_state;
pub mod charts_stock_state;
pub mod charts_style_state;
pub mod components_forms;
pub mod components_state;
pub mod nav_state;
pub mod overlay_state;
pub mod theme_state;
pub mod viewport3d_state;

pub use app_state::{ComponentCategory, ShowcaseAppState};
pub use charts_state::ChartsPageState;
pub use components_forms::ComponentsDemoState;
pub use enums::{DemoActionKind, DensityMode, DrawerSection, FabQuickAction, SplitSaveMode};
pub use nav_state::ShowcaseNavState;
pub use overlay_state::OverlayState;
pub use theme_state::ThemeState;
pub use viewport3d_state::Viewport3dState;

use krui::*;

/// Root Track 1 state holder injected from [`ShowcaseAppState`].
#[state_holder(from = ShowcaseAppState)]
#[derive(Clone)]
pub struct ShowcaseState {
    #[inject]
    pub app: ShowcaseAppState,
    #[inject]
    pub nav: ShowcaseNavState,
    #[inject]
    pub theme: ThemeState,
    #[inject]
    pub overlays: OverlayState,
    #[inject]
    pub components: ComponentsDemoState,
    #[inject]
    pub viewport3d: Viewport3dState,
    #[inject]
    pub charts: ChartsPageState,
    #[default = Signal::new(String::new())]
    pub status_banner: Signal<String>,
    #[default = Signal::new(false)]
    pub tray_hide_requested: Signal<bool>,
}

impl Default for ShowcaseState {
    fn default() -> Self {
        Self::new()
    }
}

impl ShowcaseState {
    /// Builds [`ShowcaseState`] from default [`ShowcaseAppState`] and links reactive theme-to-chart sync.
    #[must_use]
    pub fn new() -> Self {
        let state: Self = ShowcaseAppState::default().build();
        state.status_banner.set(format!(
            "{} · {} — Track 1 State Holder 쇼케이스",
            state.app.initial_page.title(),
            state.app.initial_theme.display_name(),
        ));
        state.attach_reactive_links();
        state
    }

    /// Attaches one-way reactive synchronization from `theme` color pack / dark scheme to `charts`.
    pub fn attach_reactive_links(&self) {
        let theme = self.theme.clone();
        let charts = self.charts.clone();
        let _ = Effect::new(move || {
            let pack_idx = theme.color_pack_index.get();
            let hue = theme.custom_seed_hue.get();
            let is_dark = theme.dark_mode.get();
            untracked(|| {
                let pack = theme_state::chart_color_pack_for_state(pack_idx, hue);
                charts.sync_color_pack(pack, is_dark);
            });
        });
    }
}

#[state_holder]
impl ShowcaseState {
    /// Records an Actions button/FAB activation and updates status banner.
    pub fn record_action(&self, kind: DemoActionKind) {
        self.components.actions.record_action(kind);
        let count = self.components.actions.action_count.get_untracked();
        self.status_banner
            .set(format!("{} 실행됨 (누적 {count}회)", kind.label()));
    }

    /// Changes SegmentedButton density mode ([`DensityMode`]) and updates status banner.
    pub fn set_density(&self, mode: DensityMode) {
        self.components.actions.set_density(mode);
        self.status_banner
            .set(format!("밀도 변경: {}", mode.label()));
    }

    /// Selects SplitButton mode ([`SplitSaveMode`]) and updates status banner.
    pub fn pick_split_mode(&self, mode: SplitSaveMode) {
        self.components.actions.pick_split_mode(mode);
        self.status_banner
            .set(format!("SplitButton 모드: {}", mode.label()));
    }

    /// Executes FabMenu item ([`FabQuickAction`]) and updates status banner.
    pub fn pick_fab_action(&self, action: FabQuickAction) {
        self.components.actions.pick_fab_action(action);
        self.status_banner
            .set(format!("FAB 메뉴 실행: {}", action.label()));
    }

    /// Confirms modal `Dialog`, closes active overlay, and updates status banner.
    pub fn confirm_dialog(&self) {
        let this = self.clone();
        batch(move || {
            this.overlays.close();
            this.status_banner
                .set("Dialog 확인됨 — 설정이 반영되었습니다.".to_string());
        });
    }

    /// Confirms `DatePicker` selection and updates status banner.
    pub fn confirm_date_picker(&self) {
        self.components.selection.confirm_date_picker();
        let sel = self
            .components
            .selection
            .date_picker
            .selected_label
            .get_untracked();
        self.status_banner.set(format!("날짜 확정: {sel}"));
    }

    /// Selects inline `NavigationDrawerItem` ([`DrawerSection`]) and updates status banner.
    pub fn set_drawer_item(&self, section: DrawerSection) {
        self.components.nav.set_drawer_item(section);
        self.status_banner
            .set(format!("서랍 탐색 이동: {}", section.label()));
    }

    /// Selects modal `NavigationDrawerItem` ([`DrawerSection`]), closes modal overlay, and updates banner.
    pub fn pick_modal_drawer_item(&self, section: DrawerSection) {
        let this = self.clone();
        batch(move || {
            this.components.nav.set_drawer_item(section);
            this.overlays.close();
            this.status_banner
                .set(format!("서랍 탐색 이동: {}", section.label()));
        });
    }

    /// Navigates to catalog search match `category` and closes search modal overlay if open.
    pub fn pick_search_category(&self, category: ComponentCategory) {
        let this = self.clone();
        batch(move || {
            this.overlays.close();
            this.nav.select_category(category);
        });
    }

    /// Copies current theme tokens JSON to clipboard and closes BottomSheet.
    pub fn copy_theme_tokens(&self) {
        let banner = self.theme.copy_theme_tokens_to_clipboard();
        let this = self.clone();
        batch(move || {
            this.overlays.close();
            this.status_banner.set(banner);
        });
    }

    /// Requests hiding the desktop window to the system tray.
    pub fn hide_to_tray(&self) {
        let this = self.clone();
        batch(move || {
            this.tray_hide_requested.set(true);
            this.status_banner.set(
                "시스템 트레이로 창을 숨겼습니다. 트레이 아이콘을 눌러 다시 열 수 있습니다."
                    .to_string(),
            );
        });
    }

    /// Dismisses the topmost open overlay (`Escape` handler) and returns whether one closed.
    pub fn dismiss_top_overlay(&self) -> bool {
        if let Some(msg) = self.overlays.dismiss_if_open() {
            self.status_banner.set(msg.to_string());
            return true;
        }
        let local_flags = [
            (
                &self.components.contain.micl_dialog_open,
                "MICL Dialog 닫힘",
            ),
            (
                &self.components.actions.split_menu_open,
                "SplitButton 메뉴 닫힘",
            ),
            (&self.components.actions.fab_menu_open, "FAB 메뉴 닫힘"),
            (&self.components.nav.nav_menu_open, "메뉴 닫힘"),
            (&self.components.comm.rich_tooltip_open, "리치 툴팁 닫힘"),
        ];
        for (sig, msg) in local_flags {
            if sig.get_untracked() {
                sig.set(false);
                self.status_banner.set(msg.to_string());
                return true;
            }
        }
        false
    }
}
