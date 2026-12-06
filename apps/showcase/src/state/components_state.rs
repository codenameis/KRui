//! Track 1 `#[state_holder]` models for Actions, Communication, Containment, and Navigation demos.

use super::enums::{
    BottomNavDest, DemoActionKind, DensityMode, DrawerSection, FabQuickAction, NavMenuPreset,
    NavTabKind, ShowcaseCardKind, SplitSaveMode,
};
use krui::*;
use krui_ui::*;

const BADGE_CYCLE_MOD: i32 = 13;
const INITIAL_UNREAD_COUNT: i32 = 4;
const INITIAL_PROGRESS_PX: f32 = 140.0;
const PROGRESS_MIN_PX: f32 = 20.0;
const PROGRESS_MAX_PX: f32 = 220.0;
const PROGRESS_STEP_PX: f32 = 20.0;
const PERCENT_SCALE: f32 = 100.0;
const CAROUSEL_ITEM_COUNT: i32 = 4;
const CAROUSEL_STEP_PX: f32 = 220.0;
const INIT_SNACK_MSG: &str = "기본 스낵바 알림이 표시되었습니다.";
const INIT_PROGRESS_LABEL: &str = "진행률 64% (140 / 220px)";

/// Computes integer progress percentage (`0..=100`) from fill pixel width.
#[must_use]
pub fn progress_pct_from_px(px: f32) -> i32 {
    if !px.is_finite() {
        return 0;
    }
    ((px / PROGRESS_MAX_PX) * PERCENT_SCALE)
        .round()
        .clamp(0.0, PERCENT_SCALE) as i32
}

/// Keyed slide row rendered inside the `Containment` Carousel (`<for key={slide.id}>`).
#[state_holder]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CarouselSlideRow {
    /// Zero-based slide index passed to `CarouselController::select`.
    pub id: i32,
    /// Card heading text.
    pub title: String,
    /// Card supporting copy.
    pub subtitle: String,
}

#[cfg(feature = "preview")]
impl krui::TryFromRegistryValue for CarouselSlideRow {
    fn try_from_registry_value(_value: &krui::Value) -> Option<Self> {
        None
    }
}

/// Keyed list item rendered inside the `Containment` List (`<for key={row.id}>`).
#[state_holder]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContainmentListRow {
    /// Unique stable key.
    pub id: i32,
    /// Linked card/list variant enum.
    pub card_kind: ShowcaseCardKind,
    /// Row headline text.
    pub headline: String,
    /// Row supporting copy.
    pub supporting: String,
    /// Trailing badge label.
    pub trailing: String,
    /// Leading monogram letter.
    pub leading: String,
}

#[cfg(feature = "preview")]
impl krui::TryFromRegistryValue for ContainmentListRow {
    fn try_from_registry_value(_value: &krui::Value) -> Option<Self> {
        None
    }
}

fn build_carousel_slides() -> Vec<CarouselSlideRow> {
    [
        ("01. Material 3", "구글 M3 토큰·다이나믹 톤·물결"),
        ("02. Tailwind v4", "Zinc & Indigo 유틸리티 토큰"),
        ("03. Unstyled Base", "순수 CSS 캐스케이드 폴백 코어"),
        ("04. 0-Relayout Switch", "Taffy 재배치 0회 런타임 전환"),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (title, subtitle))| CarouselSlideRow {
        id: id as i32,
        title: title.to_string(),
        subtitle: subtitle.to_string(),
    })
    .collect()
}

fn build_containment_list_items() -> Vec<ContainmentListRow> {
    [
        (
            0,
            ShowcaseCardKind::Elevated,
            "Material 3 디자인 토큰",
            "999px 알약 버튼·12px 카드·포인터 좌표 물결",
            "M3",
            "M",
        ),
        (
            1,
            ShowcaseCardKind::Filled,
            "Tailwind v4 디자인 토큰",
            "6px rounded-md 버튼·1px Zinc 링·물결 비활성",
            "TW",
            "T",
        ),
        (
            2,
            ShowcaseCardKind::Outlined,
            "Unstyled 코어 베이스",
            "레이아웃 치수 보존·외부 순수 CSS 덮어쓰기",
            "CSS",
            "U",
        ),
    ]
    .into_iter()
    .map(
        |(id, card_kind, headline, supporting, trailing, leading)| ContainmentListRow {
            id,
            card_kind,
            headline: headline.to_string(),
            supporting: supporting.to_string(),
            trailing: trailing.to_string(),
            leading: leading.to_string(),
        },
    )
    .collect()
}

/// Actions category state holder (`Button`, `FAB`, `IconButton`, `SegmentedButton`, `SplitButton`, `FabMenu`).
#[state_holder]
#[derive(Clone)]
pub struct ActionsDemoState {
    pub action_count: Signal<i32>,
    pub fav_selected: Signal<bool>,
    pub bookmark_selected: Signal<bool>,
    pub density: Signal<DensityMode>,
    pub split_menu_open: Signal<bool>,
    pub split_mode: Signal<SplitSaveMode>,
    pub split_mode_label: Computed<String>,
    pub fab_menu_open: Signal<bool>,
}

impl Default for ActionsDemoState {
    fn default() -> Self {
        let split_mode = Signal::new(SplitSaveMode::SaveNow);
        Self {
            action_count: Signal::new(0),
            fav_selected: Signal::new(true),
            bookmark_selected: Signal::new(false),
            density: Signal::new(DensityMode::Standard),
            split_menu_open: Signal::new(false),
            split_mode,
            split_mode_label: Computed::new(move || split_mode.get().label().to_string()),
            fab_menu_open: Signal::new(false),
        }
    }
}

#[state_holder]
impl ActionsDemoState {
    /// Increments `action_count` for `kind`.
    pub fn record_action(&self, _kind: DemoActionKind) {
        self.action_count.update(|n| *n += 1);
    }

    /// Toggles favorite `IconButton`.
    pub fn toggle_fav(&self) {
        self.fav_selected.update(|v| *v = !*v);
    }

    /// Toggles bookmark `IconButton`.
    pub fn toggle_bookmark(&self) {
        self.bookmark_selected.update(|v| *v = !*v);
    }

    /// Selects `SegmentedButton` density [`DensityMode`].
    pub fn set_density(&self, mode: DensityMode) {
        self.density.set(mode);
    }

    /// Toggles `SplitButton` dropdown menu.
    pub fn toggle_split_menu(&self) {
        self.split_menu_open.update(|v| *v = !*v);
    }

    /// Picks `SplitButton` mode [`SplitSaveMode`] and closes menu.
    pub fn pick_split_mode(&self, mode: SplitSaveMode) {
        let this = self.clone();
        batch(move || {
            this.split_mode.set(mode);
            this.split_menu_open.set(false);
        });
    }

    /// Toggles `FabMenu` speed-dial items.
    pub fn toggle_fab_menu(&self) {
        self.fab_menu_open.update(|v| *v = !*v);
    }

    /// Picks [`FabQuickAction`] and closes speed-dial.
    pub fn pick_fab_action(&self, _action: FabQuickAction) {
        self.fab_menu_open.set(false);
    }
}

/// Communication category state holder (`Badge`, `LinearProgress`, `CircularProgress`, `Snackbar`, `Tooltip`).
#[state_holder]
#[derive(Clone)]
pub struct CommunicationDemoState {
    pub unread_count: Signal<i32>,
    pub unread_text: Computed<String>,
    pub progress_px: Signal<f32>,
    pub progress_pct: Computed<i32>,
    pub progress_label: Signal<String>,
    pub spinner_running: Signal<bool>,
    pub rich_tooltip_open: Signal<bool>,
    pub snackbar: SnackbarController,
}

impl Default for CommunicationDemoState {
    fn default() -> Self {
        let unread_count = Signal::new(INITIAL_UNREAD_COUNT);
        let progress_px = Signal::new(INITIAL_PROGRESS_PX);
        Self {
            unread_count,
            unread_text: Computed::new(move || {
                let count = unread_count.get();
                if count <= 0 {
                    String::new()
                } else {
                    count.to_string()
                }
            }),
            progress_px,
            progress_pct: Computed::new(move || progress_pct_from_px(progress_px.get())),
            progress_label: Signal::new(INIT_PROGRESS_LABEL.to_string()),
            spinner_running: Signal::new(true),
            rich_tooltip_open: Signal::new(false),
            snackbar: SnackbarController::new(INIT_SNACK_MSG, "실행 취소", false),
        }
    }
}

#[state_holder]
impl CommunicationDemoState {
    /// Increments badge count modulo `BADGE_CYCLE_MOD`.
    pub fn bump_badge(&self) {
        self.unread_count
            .update(|n| *n = (*n + 1) % BADGE_CYCLE_MOD);
    }

    /// Adjusts `LinearProgress` width by `PROGRESS_STEP_PX`.
    pub fn step_progress(&self, increase: bool) {
        let delta = if increase {
            PROGRESS_STEP_PX
        } else {
            -PROGRESS_STEP_PX
        };
        let next =
            (self.progress_px.get_untracked() + delta).clamp(PROGRESS_MIN_PX, PROGRESS_MAX_PX);
        let pct = progress_pct_from_px(next);
        let this = self.clone();
        batch(move || {
            this.progress_px.set(next);
            this.progress_label.set(format!(
                "진행률 {pct}% ({next:.0} / {PROGRESS_MAX_PX:.0}px)"
            ));
        });
    }

    /// Toggles pure-CSS `CircularProgress` rotation state.
    pub fn toggle_spinner(&self) {
        self.spinner_running.update(|v| *v = !*v);
    }

    /// Shows the interactive `Snackbar`.
    pub fn reopen_snackbar(&self) {
        self.snackbar.show(
            "변경 사항이 테마 토큰에 저장되었습니다.".to_string(),
            "확인".to_string(),
        );
    }

    /// Toggles the rich `Tooltip`.
    pub fn toggle_rich_tooltip(&self) {
        self.rich_tooltip_open.update(|v| *v = !*v);
    }
}

/// Containment category state holder (`Card`, `Carousel`, `List`, `MICL`).
#[state_holder]
#[derive(Clone)]
pub struct ContainmentDemoState {
    pub selected_card: Signal<ShowcaseCardKind>,
    pub carousel_slides: Signal<Vec<CarouselSlideRow>>,
    pub list_items: Signal<Vec<ContainmentListRow>>,
    pub micl_dialog_open: Signal<bool>,
    pub micl_card_checked: Signal<bool>,
    pub carousel: CarouselController,
}

impl Default for ContainmentDemoState {
    fn default() -> Self {
        Self {
            selected_card: Signal::new(ShowcaseCardKind::Elevated),
            carousel_slides: Signal::new(build_carousel_slides()),
            list_items: Signal::new(build_containment_list_items()),
            micl_dialog_open: Signal::new(false),
            micl_card_checked: Signal::new(false),
            carousel: CarouselController::new(CAROUSEL_ITEM_COUNT, CAROUSEL_STEP_PX),
        }
    }
}

#[state_holder]
impl ContainmentDemoState {
    /// Selects a demo card or `ListItem` ([`ShowcaseCardKind`]).
    pub fn select_card(&self, kind: ShowcaseCardKind) {
        self.selected_card.set(kind);
    }

    /// Toggles the native MICL `<dialog>` showcase.
    pub fn toggle_micl_dialog(&self) {
        self.micl_dialog_open.update(|v| *v = !*v);
    }
}

/// Navigation category state holder (`TopAppBar`, `Menu`, `NavigationBar`, `Rail`, `Drawer`, `Tabs`).
#[state_holder]
#[derive(Clone)]
pub struct NavigationDemoState {
    pub bottom_nav: Signal<BottomNavDest>,
    pub drawer_section: Signal<DrawerSection>,
    pub active_tab: Signal<NavTabKind>,
    pub nav_menu_open: Signal<bool>,
    pub nav_menu: Signal<NavMenuPreset>,
    pub nav_menu_label: Computed<String>,
}

impl Default for NavigationDemoState {
    fn default() -> Self {
        let nav_menu = Signal::new(NavMenuPreset::DefaultView);
        Self {
            bottom_nav: Signal::new(BottomNavDest::Primary),
            drawer_section: Signal::new(DrawerSection::ProjectRoot),
            active_tab: Signal::new(NavTabKind::Overview),
            nav_menu_open: Signal::new(false),
            nav_menu,
            nav_menu_label: Computed::new(move || nav_menu.get().label().to_string()),
        }
    }
}

#[state_holder]
impl NavigationDemoState {
    /// Selects `NavigationBar` / `NavigationRail` demo destination ([`BottomNavDest`]).
    pub fn set_bottom_nav(&self, dest: BottomNavDest) {
        self.bottom_nav.set(dest);
    }

    /// Selects inline `NavigationDrawerItem` ([`DrawerSection`]).
    pub fn set_drawer_item(&self, section: DrawerSection) {
        self.drawer_section.set(section);
    }

    /// Switches `Tabs` demo panel ([`NavTabKind`]).
    pub fn set_active_tab(&self, tab: NavTabKind) {
        self.active_tab.set(tab);
    }

    /// Toggles `TopAppBar` popup menu.
    pub fn toggle_nav_menu(&self) {
        self.nav_menu_open.update(|v| *v = !*v);
    }

    /// Picks a popup `MenuItem` ([`NavMenuPreset`]) and closes the menu.
    pub fn pick_nav_menu_item(&self, preset: NavMenuPreset) {
        let this = self.clone();
        batch(move || {
            this.nav_menu.set(preset);
            this.nav_menu_open.set(false);
        });
    }
}
