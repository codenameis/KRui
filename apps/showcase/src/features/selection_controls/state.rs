//! Slim `#[state_holder]` for `Selection` RadioButtons, SelectField, and SliderField.

use krui::{state_holder, Computed, Signal};

const INITIAL_SLIDER_PCT: i32 = 65;

#[state_holder]
pub struct SelectionControlsState {
    pub plan_free: Signal<bool>,
    pub plan_pro: Signal<bool>,
    pub plan_ent: Signal<bool>,
    pub select_region: Signal<String>,
    pub slider_pct: Signal<i32>,
    pub slider_label: Computed<String>,
}

impl Default for SelectionControlsState {
    fn default() -> Self {
        let slider_pct = Signal::new(INITIAL_SLIDER_PCT);
        Self {
            plan_free: Signal::new(false),
            plan_pro: Signal::new(true),
            plan_ent: Signal::new(false),
            select_region: Signal::new("kr".to_string()),
            slider_pct,
            slider_label: Computed::new(move || format!("{}%", slider_pct.get())),
        }
    }
}
