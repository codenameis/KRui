//! Slim `#[state_holder]` for `TextInputs` (`TextField` Filled/Outlined/Password, MICL input).

use krui::{state_holder, Computed, Signal};

const MAX_NAME_CHAR_LIMIT: usize = 32;

#[state_holder]
pub struct TextInputsState {
    pub user_name_text: Signal<String>,
    pub password_text: Signal<String>,
    pub micl_field_text: Signal<String>,
    pub name_error: Computed<String>,
    pub name_counter: Computed<String>,
}

impl Default for TextInputsState {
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
