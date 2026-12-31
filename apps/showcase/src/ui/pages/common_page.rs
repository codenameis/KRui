use crate::{ActiveShowcaseTheme, ShowcaseRuntimeFlags};
use krui::controls::standard::{
    UiAppBar, UiButton, UiCheckboxField, UiDescriptionList, UiDrawerSheet, UiDropdownMenu,
    UiItemList, UiModalDialog, UiNavSidebar, UiProgressBar, UiRadioGroup, UiRichCallout,
    UiSegmentedGroup, UiSelectPicker, UiStatusBadge, UiSurfaceCard, UiSwitchToggle, UiTabBar,
    UiTextArea, UiTextBlock, UiTextField,
};
use krui::controls::themes::{BuiltInTheme, SLOT_COMMON_THEME};
use ui::{StylesheetSlot, Use, View};

#[derive(Clone, Debug)]
struct SwitchPair {
    a: bool,
    b: bool,
}

impl Default for SwitchPair {
    fn default() -> Self {
        Self { a: true, b: false }
    }
}

#[derive(Clone, Debug)]
struct ChromeFlags {
    sidebar_expanded: bool,
    menu_open: bool,
}

impl Default for ChromeFlags {
    fn default() -> Self {
        Self {
            sidebar_expanded: true,
            menu_open: false,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct DisplayFlags {
    show_error: bool,
    indeterminate_progress: bool,
}

#[derive(Clone, Debug, Default)]
struct OverlayState {
    modal_open: bool,
    sheet_mode: u8,
}

#[derive(Clone, Debug)]
struct CommonState {
    active_theme: u8,
    click_count: u32,
    segmented_idx: u8,
    tab_idx: u8,
    sidebar_idx: u8,
    list_idx: u8,
    list_variant: u8,
    checkbox_mode: u8,
    radio_idx: u8,
    progress_pct: u32,
    progress_action: u8,
    date_day: u32,
    time_hour: u32,
    name_value: String,
    notes_value: String,
    notes_count: String,
    select_value: String,
    last_menu_action: String,
    date_text: String,
    time_text: String,
    progress_pct_css: String,
    progress_deg_css: String,
    progress_label: String,
    quick_bind_text: String,
    quick_bind_checked: bool,
}

impl Default for CommonState {
    fn default() -> Self {
        Self {
            active_theme: crate::active_showcase_theme_index(),
            click_count: 0,
            segmented_idx: 1,
            tab_idx: 0,
            sidebar_idx: 0,
            list_idx: 0,
            list_variant: 1,
            checkbox_mode: 2,
            radio_idx: 0,
            progress_pct: 64,
            progress_action: 1,
            date_day: 31,
            time_hour: 14,
            name_value: String::new(),
            notes_value: String::new(),
            notes_count: "0 chars".to_string(),
            select_value: "Desktop Native (wgpu)".to_string(),
            last_menu_action: "Ready".to_string(),
            date_text: "2026-12-31".to_string(),
            time_text: "14:30".to_string(),
            progress_pct_css: "64%".to_string(),
            progress_deg_css: "230deg".to_string(),
            progress_label: "64%".to_string(),
            quick_bind_text: String::new(),
            quick_bind_checked: true,
        }
    }
}

impl CommonState {
    fn sync_progress_strings(&mut self) {
        let pct = self.progress_pct.min(100);
        let deg = (pct * 360) / 100;
        self.progress_pct_css = format!("{pct}%");
        self.progress_deg_css = format!("{deg}deg");
        self.progress_label = format!("{pct}%");
    }
}

#[derive(View)]
pub struct CommonPage {
    runtime: Use<ShowcaseRuntimeFlags>,
    theme_sheet: StylesheetSlot<ActiveShowcaseTheme>,
    state: CommonState,
    switches: SwitchPair,
    chrome: ChromeFlags,
    display: DisplayFlags,
    overlays: OverlayState,
}

impl CommonPage {
    fn apply_theme(&mut self, theme: BuiltInTheme, idx: u8) {
        self.state.active_theme = idx;
        self.runtime.set_active_theme(theme);
        self.theme_sheet.set(SLOT_COMMON_THEME, theme.css());
        #[cfg(feature = "charts")]
        {
            let scheme = if self.runtime.is_dark_mode() {
                krui::ColorScheme::Dark
            } else {
                krui::ColorScheme::Light
            };
            crate::chart_bridge::sync_showcase_theme(theme, scheme);
        }
    }

    fn select_m3(&mut self) {
        self.apply_theme(BuiltInTheme::Material3Expressive, 0);
    }

    fn select_tailwind(&mut self) {
        self.apply_theme(BuiltInTheme::TailwindCss, 1);
    }

    fn select_glass(&mut self) {
        self.apply_theme(BuiltInTheme::LiquidGlass, 2);
    }

    fn on_button_press(&mut self) {
        self.state.click_count = self.state.click_count.saturating_add(1);
    }

    fn on_segment(&mut self, idx: u8) {
        self.state.segmented_idx = idx;
    }

    fn on_name_input(&mut self, next: String) {
        self.state.name_value = next;
    }

    fn on_toggle_error(&mut self) {
        self.display.show_error = !self.display.show_error;
    }

    fn on_notes_input(&mut self, next: String) {
        self.state.notes_count = format!("{} chars", next.chars().count());
        self.state.notes_value = next;
    }

    fn on_switch_a(&mut self, next: bool) {
        self.switches.a = next;
    }

    fn on_switch_b(&mut self, next: bool) {
        self.switches.b = next;
    }

    fn on_cycle_checkbox(&mut self) {
        self.state.checkbox_mode = (self.state.checkbox_mode + 1) % 3;
    }

    fn on_radio(&mut self, idx: u8) {
        self.state.radio_idx = idx;
    }

    fn on_toggle_menu(&mut self) {
        self.chrome.menu_open = !self.chrome.menu_open;
    }

    fn on_menu_select(&mut self, action: &'static str) {
        self.state.last_menu_action = format!("Last: {action}");
        self.chrome.menu_open = false;
    }

    fn on_select_change(&mut self, next: String) {
        self.state.select_value = next;
    }

    fn on_step_date(&mut self, delta: i8) {
        let next = (self.state.date_day as i32 + i32::from(delta)).clamp(1, 31);
        self.state.date_day = next as u32;
        self.state.date_text = format!("2026-12-{:02}", self.state.date_day);
    }

    fn on_step_time(&mut self, delta: i8) {
        let next = (self.state.time_hour as i32 + i32::from(delta)).rem_euclid(24);
        self.state.time_hour = next as u32;
        self.state.time_text = format!("{:02}:30", self.state.time_hour);
    }

    fn on_tab(&mut self, idx: u8) {
        self.state.tab_idx = idx;
    }

    fn on_toggle_sidebar(&mut self) {
        self.chrome.sidebar_expanded = !self.chrome.sidebar_expanded;
    }

    fn on_sidebar_select(&mut self, idx: u8) {
        self.state.sidebar_idx = idx;
    }

    fn on_list_select(&mut self, idx: u8) {
        self.state.list_idx = idx;
    }

    fn on_list_variant(&mut self, idx: u8) {
        self.state.list_variant = idx;
    }

    fn open_modal(&mut self) {
        self.overlays.modal_open = true;
    }

    fn close_modal(&mut self) {
        self.overlays.modal_open = false;
    }

    fn open_bottom_sheet(&mut self) {
        self.overlays.sheet_mode = 1;
    }

    fn open_side_sheet(&mut self) {
        self.overlays.sheet_mode = 2;
    }

    fn close_sheet(&mut self) {
        self.overlays.sheet_mode = 0;
    }

    fn on_progress_action(&mut self, idx: u8) {
        self.state.progress_action = idx;
        match idx {
            0 => {
                self.state.progress_pct = self.state.progress_pct.saturating_sub(10);
                self.state.sync_progress_strings();
            }
            1 => {
                self.state.progress_pct = (self.state.progress_pct + 10).min(100);
                self.state.sync_progress_strings();
            }
            _ => {
                self.display.indeterminate_progress = !self.display.indeterminate_progress;
            }
        }
    }
}
