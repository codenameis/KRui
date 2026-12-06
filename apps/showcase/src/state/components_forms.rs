//! Track 1 `#[state_holder]` models for Selection, Text Inputs, and combined `ComponentsDemoState`.

use super::app_state::ShowcaseAppState;
use super::components_state::{
    ActionsDemoState, CommunicationDemoState, ContainmentDemoState, NavigationDemoState,
};
use krui::*;
use krui_ui::*;

const INITIAL_SLIDER_PCT: i32 = 65;
const MAX_NAME_CHAR_LIMIT: usize = 32;
const INITIAL_PICKER_YEAR: i32 = 2026;
const INITIAL_PICKER_MONTH: i32 = 5;
const INITIAL_PICKER_DAY: i32 = 15;
const INITIAL_PICKER_HOUR: i32 = 14;
const INITIAL_PICKER_MINUTE: i32 = 30;
const TIME_PRESET_MORNING_H: i32 = 9;
const TIME_PRESET_AFTERNOON_H: i32 = 14;
const TIME_PRESET_AFTERNOON_M: i32 = 30;
const TIME_PRESET_EVENING_H: i32 = 18;
const TIME_PRESET_EVENING_M: i32 = 45;

/// Selection category state holder (`Checkbox`, `Radio`, `Switch`, `Slider`, `Chip`, `Select`, `DatePicker`, `TimePicker`).
#[state_holder]
#[derive(Clone)]
pub struct SelectionDemoState {
    pub chk_auto_save: Signal<bool>,
    pub chk_analytics: Signal<bool>,
    pub plan_free: Signal<bool>,
    pub plan_pro: Signal<bool>,
    pub plan_ent: Signal<bool>,
    pub switch_dark: Signal<bool>,
    pub switch_haptic: Signal<bool>,
    pub slider_pct: Signal<i32>,
    pub slider_label: Computed<String>,
    pub chip_filter_a11y: Signal<bool>,
    pub chip_filter_ime: Signal<bool>,
    pub chip_input_visible: Signal<bool>,
    pub select_region: Signal<String>,
    pub picker_summary: Signal<String>,
    pub date_picker: DatePickerController,
    pub time_picker: TimePickerController,
}

impl Default for SelectionDemoState {
    fn default() -> Self {
        let slider_pct = Signal::new(INITIAL_SLIDER_PCT);
        Self {
            chk_auto_save: Signal::new(true),
            chk_analytics: Signal::new(false),
            plan_free: Signal::new(false),
            plan_pro: Signal::new(true),
            plan_ent: Signal::new(false),
            switch_dark: Signal::new(true),
            switch_haptic: Signal::new(true),
            slider_pct,
            slider_label: Computed::new(move || format!("{}%", slider_pct.get())),
            chip_filter_a11y: Signal::new(true),
            chip_filter_ime: Signal::new(true),
            chip_input_visible: Signal::new(true),
            select_region: Signal::new("kr".to_string()),
            picker_summary: Signal::new("선택 대기: 2026-05-15".to_string()),
            date_picker: DatePickerController::new(
                INITIAL_PICKER_YEAR,
                INITIAL_PICKER_MONTH,
                INITIAL_PICKER_DAY,
            ),
            time_picker: TimePickerController::new(
                INITIAL_PICKER_HOUR,
                INITIAL_PICKER_MINUTE,
                false,
            ),
        }
    }
}

#[state_holder]
impl SelectionDemoState {
    /// Toggles high-contrast preview switch.
    pub fn toggle_switch_dark(&self) {
        self.switch_dark.update(|v| *v = !*v);
    }

    /// Toggles input focus highlight switch.
    pub fn toggle_switch_haptic(&self) {
        self.switch_haptic.update(|v| *v = !*v);
    }

    /// Toggles accessibility filter chip.
    pub fn toggle_chip_a11y(&self) {
        self.chip_filter_a11y.update(|v| *v = !*v);
    }

    /// Toggles IME support filter chip.
    pub fn toggle_chip_ime(&self) {
        self.chip_filter_ime.update(|v| *v = !*v);
    }

    /// Hides the removable input chip.
    pub fn remove_input_chip(&self) {
        self.chip_input_visible.set(false);
    }

    /// Restores the removable input chip.
    pub fn restore_input_chip(&self) {
        self.chip_input_visible.set(true);
    }

    /// Confirms the selected date from `DatePickerController`.
    pub fn confirm_date_picker(&self) {
        let sel = self.date_picker.selected_label.get_untracked();
        self.picker_summary.set(format!("적용 완료: {sel}"));
    }

    /// Cancels date selection changes.
    pub fn cancel_date_picker(&self) {
        self.picker_summary
            .set("날짜 변경이 취소되었습니다.".to_string());
    }

    /// Applies morning `09:00` time preset.
    pub fn preset_time_morning(&self) {
        self.time_picker.select_preset(TIME_PRESET_MORNING_H, 0);
    }

    /// Applies afternoon `14:30` time preset.
    pub fn preset_time_afternoon(&self) {
        self.time_picker
            .select_preset(TIME_PRESET_AFTERNOON_H, TIME_PRESET_AFTERNOON_M);
    }

    /// Applies evening `18:45` time preset.
    pub fn preset_time_evening(&self) {
        self.time_picker
            .select_preset(TIME_PRESET_EVENING_H, TIME_PRESET_EVENING_M);
    }
}

/// Text Inputs category state holder (`TextField` Filled/Outlined/Password, MICL floating field).
#[state_holder]
#[derive(Clone)]
pub struct TextInputsDemoState {
    pub user_name_text: Signal<String>,
    pub password_text: Signal<String>,
    pub micl_field_text: Signal<String>,
    pub name_error: Computed<String>,
    pub name_counter: Computed<String>,
}

impl Default for TextInputsDemoState {
    fn default() -> Self {
        let user_name_text = Signal::new("김보현 (KRui)".to_string());
        Self {
            user_name_text,
            password_text: Signal::new("krui-pass!".to_string()),
            micl_field_text: Signal::new(String::new()),
            name_error: Computed::new(move || {
                if user_name_text.get().trim().is_empty() {
                    "이름을 1자 이상 입력해 주세요.".to_string()
                } else {
                    String::new()
                }
            }),
            name_counter: Computed::new(move || {
                let len = user_name_text.get().chars().count();
                format!("{len} / {MAX_NAME_CHAR_LIMIT}자")
            }),
        }
    }
}

/// Unified container for all 6 `Components` page category state holders.
#[state_holder]
#[derive(Clone, Default)]
pub struct ComponentsDemoState {
    pub actions: ActionsDemoState,
    pub comm: CommunicationDemoState,
    pub contain: ContainmentDemoState,
    pub nav: NavigationDemoState,
    pub selection: SelectionDemoState,
    pub inputs: TextInputsDemoState,
}

impl FromAppState<ShowcaseAppState> for ComponentsDemoState {
    fn from_app_state(_app: &ShowcaseAppState) -> Self {
        Self::default()
    }
}
