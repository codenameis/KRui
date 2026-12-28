//! Platform-neutral Android `TextInputHost`, UTF-16 bridge re-exports, and InputConnection event mappers.

use krui_host_api::ImeOutput;
pub use krui_ui_types::{
    composing_cursor_bytes, compute_utf8_delete_surrounding, resolve_relative_utf16_cursor,
};
use krui_ui_types::{
    EditingState, EditorActionKind, InputKind, LayoutRect, TextInputHost, TouchPhaseKind,
};

/// Safe Rust-owned state mirror implementing [`TextInputHost`] for Android `InputMethodManager` / `EditorInfo`.
#[derive(Clone, Debug, Default)]
pub struct AndroidTextInputHost {
    /// Whether predictive IME composition is enabled (`false` for password fields).
    pub ime_allowed: bool,
    /// Whether an editable `<input>` is currently focused and requests the soft keyboard.
    pub keyboard_visible: bool,
    /// Input semantic kind (`Text`, `Password`, `Number`, `Email`, `Search`).
    pub input_kind: InputKind,
    /// Logical caret / preedit rectangle for IME window alignment.
    pub caret_rect: LayoutRect,
    /// Latest UTF-8 text, selection, and composing range snapshot.
    pub editing_state: EditingState,
    /// Stable node identity key (`A11yId`) of the currently focused input, if any.
    pub focused_node_key: Option<u64>,
}

impl AndroidTextInputHost {
    /// Synchronizes this state mirror from a [`HostedApp`] [`ImeOutput`] snapshot.
    pub fn sync_from_output(&mut self, ime: &ImeOutput) {
        self.set_focused_node_identity(ime.focused_node_identity);
        if ime.show_keyboard {
            self.show_keyboard(ime.input_kind);
            if let Some(rect) = ime.cursor_area {
                self.set_ime_cursor_area(rect);
            }
            if let Some(state) = &ime.editing_state {
                self.update_editing_state(state);
            }
        } else {
            self.hide_keyboard();
        }
    }
}

impl TextInputHost for AndroidTextInputHost {
    fn set_ime_allowed(&mut self, allowed: bool) {
        self.ime_allowed = allowed;
    }

    fn set_ime_cursor_area(&mut self, rect: LayoutRect) {
        self.caret_rect = rect;
    }

    fn update_editing_state(&mut self, state: &EditingState) {
        self.editing_state = state.clone();
    }

    fn show_keyboard(&mut self, kind: InputKind) {
        self.ime_allowed = kind != InputKind::Password;
        self.keyboard_visible = true;
        self.input_kind = kind;
    }

    fn hide_keyboard(&mut self) {
        self.ime_allowed = false;
        self.keyboard_visible = false;
    }

    fn set_focused_node_identity(&mut self, node_key: Option<u64>) {
        self.focused_node_key = node_key;
    }
}

/// Maps KRui's [`InputKind`] to `KruiBridge.INPUT_KIND_*` integer constants consumed by `KruiView.kt`.
pub const fn input_kind_to_android_code(kind: InputKind) -> i32 {
    match kind {
        InputKind::Text => 0,
        InputKind::Password => 1,
        InputKind::Number => 2,
        InputKind::Email => 3,
        InputKind::Search => 5,
        _ => 0,
    }
}

/// Maps Android `EditorInfo.IME_ACTION_*` constants to KRui's [`EditorActionKind`].
pub const fn editor_action_from_android_code(action_code: i32) -> EditorActionKind {
    match action_code {
        2 => EditorActionKind::Go,
        3 => EditorActionKind::Search,
        4 => EditorActionKind::Send,
        5 => EditorActionKind::Next,
        7 => EditorActionKind::Previous,
        _ => EditorActionKind::Done,
    }
}

/// Maps Android `MotionEvent.getActionMasked()` integer codes to [`TouchPhaseKind`].
pub const fn touch_phase_from_android_action(action_masked: i32) -> Option<TouchPhaseKind> {
    match action_masked {
        0 | 5 => Some(TouchPhaseKind::Started),
        2 => Some(TouchPhaseKind::Moved),
        1 | 6 => Some(TouchPhaseKind::Ended),
        3 => Some(TouchPhaseKind::Cancelled),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_utf16_cursor_handles_ascii_hangul_and_surrogate_pairs() {
        let text = "a한😀b";
        let start = "a".len();
        let end = "a한😀".len();
        assert_eq!(resolve_relative_utf16_cursor(text, start..end, 1), end);
        assert_eq!(
            resolve_relative_utf16_cursor(text, start..end, 2),
            text.len()
        );
        assert_eq!(resolve_relative_utf16_cursor(text, start..end, 0), start);
        assert_eq!(resolve_relative_utf16_cursor(text, start..end, -1), 0);
        assert_eq!(
            composing_cursor_bytes("한😀", 1),
            Some(("한😀".len(), "한😀".len()))
        );
        assert_eq!(composing_cursor_bytes("한😀", 0), Some((0, 0)));
    }
}
