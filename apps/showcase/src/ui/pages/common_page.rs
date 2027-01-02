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

#[derive(Clone, Debug)]
struct TriCheckState {
    checked: bool,
    indeterminate: bool,
}

impl Default for TriCheckState {
    fn default() -> Self {
        Self {
            checked: false,
            indeterminate: true,
        }
    }
}

#[derive(View)]
#[ui(on_init = "init")]
pub struct CommonPage {
    runtime: Use<ShowcaseRuntimeFlags>,
    theme_sheet: StylesheetSlot<ActiveShowcaseTheme>,
    switches: SwitchPair,
    chrome: ChromeFlags,
    display: DisplayFlags,
    tri: TriCheckState,
    modal_open: bool,
    sheet_mode: u8,
    quick_bind_checked: bool,
    active_theme: u8,
    click_count: u32,
    #[ui(default = 1)]
    segmented_idx: u8,
    tab_idx: u8,
    sidebar_idx: u8,
    list_idx: u8,
    #[ui(default = 1)]
    list_variant: u8,
    radio_idx: u8,
    #[ui(default = 64)]
    progress_pct: u32,
    #[ui(default = 1)]
    progress_action: u8,
    #[ui(default = 31)]
    date_day: u32,
    #[ui(default = 14)]
    time_hour: u32,
    name_value: String,
    notes_value: String,
    #[ui(default = "0 chars")]
    notes_count: String,
    #[ui(default = "Desktop Native (wgpu)")]
    select_value: String,
    #[ui(default = "Ready")]
    last_menu_action: String,
    #[ui(default = "2026-12-31")]
    date_text: String,
    #[ui(default = "14:30")]
    time_text: String,
    quick_bind_text: String,
}

impl CommonPage {
    fn init(&mut self) {
        self.active_theme = crate::active_showcase_theme_index();
        self.quick_bind_checked = true;
    }

    fn select_theme(&mut self, idx: u8) {
        let theme = match idx {
            1 => BuiltInTheme::TailwindCss,
            2 => BuiltInTheme::LiquidGlass,
            _ => BuiltInTheme::Material3Expressive,
        };
        self.active_theme = idx;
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

    fn on_button_press(&mut self) {
        self.click_count = self.click_count.saturating_add(1);
    }

    fn on_toggle_error(&mut self) {
        self.display.show_error = !self.display.show_error;
    }

    fn on_notes_input(&mut self, next: String) {
        self.notes_count = format!("{} chars", next.chars().count());
        self.notes_value = next;
    }

    fn on_cycle_checkbox(&mut self) {
        match (self.tri.checked, self.tri.indeterminate) {
            (false, false) => {
                self.tri.checked = true;
                self.tri.indeterminate = false;
            }
            (true, false) => {
                self.tri.checked = false;
                self.tri.indeterminate = true;
            }
            _ => {
                self.tri.checked = false;
                self.tri.indeterminate = false;
            }
        }
    }

    fn on_toggle_menu(&mut self) {
        self.chrome.menu_open = !self.chrome.menu_open;
    }

    fn on_menu_select(&mut self, action: &'static str) {
        self.last_menu_action = format!("Last: {action}");
        self.chrome.menu_open = false;
    }

    fn on_step_date(&mut self, delta: i8) {
        let next = (self.date_day as i32 + i32::from(delta)).clamp(1, 31);
        self.date_day = next as u32;
        self.date_text = format!("2026-12-{:02}", self.date_day);
    }

    fn on_step_time(&mut self, delta: i8) {
        let next = (self.time_hour as i32 + i32::from(delta)).rem_euclid(24);
        self.time_hour = next as u32;
        self.time_text = format!("{:02}:30", self.time_hour);
    }

    fn on_toggle_sidebar(&mut self) {
        self.chrome.sidebar_expanded = !self.chrome.sidebar_expanded;
    }

    fn open_modal(&mut self) {
        self.modal_open = true;
    }

    fn close_modal(&mut self) {
        self.modal_open = false;
    }

    fn set_sheet_mode(&mut self, mode: u8) {
        self.sheet_mode = mode;
    }

    fn on_progress_action(&mut self, idx: u8) {
        match idx {
            0 => self.progress_pct = self.progress_pct.saturating_sub(10),
            1 => self.progress_pct = (self.progress_pct + 10).min(100),
            _ => self.display.indeterminate_progress = !self.display.indeterminate_progress,
        }
    }
}
