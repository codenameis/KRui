//! Platform-neutral IME types, [`TextInputHost`], and UTF-8 <-> UTF-16 offset conversion.

use crate::InputKind;
use krui_style::LayoutRect;
use std::ops::Range;

/// Mobile / desktop IME action button (`Enter` / `Done` / `Search` / `Next` / `Send`) triggered by
/// [`ImeEvent::EditorAction`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorActionKind {
    #[default]
    Done,
    Search,
    Next,
    Previous,
    Send,
    Go,
}

/// Platform-neutral snapshot of an `<input>` node's text buffer, active selection, and IME composition range.
///
/// All ranges (`selection`, `composing`) are **UTF-8 byte ranges** within [`EditingState::text`].
/// Use [`utf8_to_utf16_range`] and [`utf16_to_utf8_range`] when bridging to Android JNI or iOS `UITextInput`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditingState {
    pub text: String,
    pub selection: Range<usize>,
    pub composing: Option<Range<usize>>,
}

impl Default for EditingState {
    fn default() -> Self {
        Self {
            text: String::new(),
            selection: 0..0,
            composing: None,
        }
    }
}

/// Platform-neutral IME lifecycle and composition event dispatched into a retained UI host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImeEvent {
    Enabled,
    Preedit {
        text: String,
        cursor_offset: Option<(usize, usize)>,
    },
    SetComposing {
        text: String,
        cursor: Option<(usize, usize)>,
    },
    Commit(String),
    FinishComposing,
    DeleteSurrounding {
        before_bytes: usize,
        after_bytes: usize,
    },
    SetSelection(Range<usize>),
    EditorAction(EditorActionKind),
    Disabled,
}

/// Platform adapter trait connecting the core IME state machine to an OS window,
/// Android `InputMethodManager`, iOS `UITextInput`, or an embedded game/VR host.
pub trait TextInputHost {
    fn set_ime_allowed(&mut self, allowed: bool);
    fn set_ime_cursor_area(&mut self, rect: LayoutRect);
    fn update_editing_state(&mut self, state: &EditingState);

    fn set_editing_state(&mut self, state: &EditingState) {
        self.update_editing_state(state);
    }

    fn set_caret_rect(&mut self, rect: LayoutRect) {
        self.set_ime_cursor_area(rect);
    }

    fn show_keyboard(&mut self, kind: InputKind) {
        self.set_ime_allowed(kind != InputKind::Password);
    }

    fn hide_keyboard(&mut self) {
        self.set_ime_allowed(false);
    }

    fn set_focused_node_identity(&mut self, _node_key: Option<u64>) {}
}

/// Converts a UTF-8 byte offset within `text` to a UTF-16 code unit offset (for Android/iOS bridges).
#[must_use]
pub fn utf8_to_utf16_offset(text: &str, utf8_byte_offset: usize) -> usize {
    let clamped = clamp_to_char_boundary_floor(text, utf8_byte_offset);
    text[..clamped].encode_utf16().count()
}

/// Converts a UTF-16 code unit offset within `text` back to a UTF-8 byte offset.
#[must_use]
pub fn utf16_to_utf8_offset(text: &str, utf16_offset: usize) -> usize {
    let mut u16_count = 0usize;
    for (byte_idx, ch) in text.char_indices() {
        if u16_count >= utf16_offset {
            return byte_idx;
        }
        let ch_u16_len = ch.len_utf16();
        if u16_count + ch_u16_len > utf16_offset {
            return byte_idx;
        }
        u16_count += ch_u16_len;
    }
    text.len()
}

/// Converts a UTF-8 byte [`Range<usize>`] within `text` to a UTF-16 code unit [`Range<usize>`].
#[must_use]
pub fn utf8_to_utf16_range(text: &str, range: Range<usize>) -> Range<usize> {
    let start = utf8_to_utf16_offset(text, range.start);
    let end = utf8_to_utf16_offset(text, range.end);
    start.min(end)..start.max(end)
}

/// Converts a UTF-16 code unit [`Range<usize>`] within `text` to a UTF-8 byte [`Range<usize>`].
#[must_use]
pub fn utf16_to_utf8_range(text: &str, range: Range<usize>) -> Range<usize> {
    let start = utf16_to_utf8_offset(text, range.start);
    let end = utf16_to_utf8_offset(text, range.end);
    start.min(end)..start.max(end)
}

/// Clamps `byte_idx` down to the nearest valid UTF-8 character boundary within `text`.
#[must_use]
pub fn clamp_to_char_boundary_floor(text: &str, mut byte_idx: usize) -> usize {
    byte_idx = byte_idx.min(text.len());
    while byte_idx > 0 && !text.is_char_boundary(byte_idx) {
        byte_idx -= 1;
    }
    byte_idx
}

/// Computes the UTF-8 byte cursor range within `text` from Android's `newCursorPosition`.
#[must_use]
pub fn composing_cursor_bytes(text: &str, new_cursor_position: i32) -> Option<(usize, usize)> {
    if text.is_empty() {
        return None;
    }
    let u16_len = text.encode_utf16().count();
    let target_u16 = if new_cursor_position > 0 {
        u16_len
            .saturating_add((new_cursor_position - 1) as usize)
            .min(u16_len)
    } else {
        0
    };
    let pos_u8 = utf16_to_utf8_offset(text, target_u16);
    Some((pos_u8, pos_u8))
}

/// Resolves Android `InputConnection` relative `newCursorPosition` in UTF-16 units against `full_text`
/// after `range_u8` holds the newly committed or composing text.
#[must_use]
pub fn resolve_relative_utf16_cursor(
    full_text: &str,
    range_u8: Range<usize>,
    new_cursor_position: i32,
) -> usize {
    let range_u16 = utf8_to_utf16_range(full_text, range_u8);
    let total_u16 = full_text.encode_utf16().count();
    let target_u16 = if new_cursor_position > 0 {
        range_u16
            .end
            .saturating_add((new_cursor_position - 1) as usize)
            .min(total_u16)
    } else {
        let back = i64::from(new_cursor_position).unsigned_abs() as usize;
        range_u16.start.saturating_sub(back)
    };
    utf16_to_utf8_offset(full_text, target_u16)
}

/// Converts a UTF-16 code unit offset within `text` up to the next valid UTF-8 byte boundary.
#[must_use]
pub fn utf16_to_utf8_offset_ceil(text: &str, utf16_offset: usize) -> usize {
    let mut u16_count = 0_usize;
    for (byte_idx, ch) in text.char_indices() {
        if u16_count >= utf16_offset {
            return byte_idx;
        }
        u16_count += ch.len_utf16();
        if u16_count > utf16_offset {
            return byte_idx + ch.len_utf8();
        }
    }
    text.len()
}

/// Converts Android `InputConnection.deleteSurroundingText(beforeLength, afterLength)` UTF-16 code-unit
/// counts around `state.selection` into exact UTF-8 byte counts `(before_bytes, after_bytes)`.
#[must_use]
pub fn compute_utf8_delete_surrounding(
    state: &EditingState,
    before_u16: i32,
    after_u16: i32,
) -> (usize, usize) {
    let sel_u16 = utf8_to_utf16_range(&state.text, state.selection.clone());
    let sel_u8 = utf16_to_utf8_range(&state.text, sel_u16.clone());
    let b0_u16 = sel_u16.start.saturating_sub(before_u16.max(0) as usize);
    let a1_u16 = sel_u16.end.saturating_add(after_u16.max(0) as usize);
    let b0_u8 = utf16_to_utf8_offset(&state.text, b0_u16);
    let a1_u8 = utf16_to_utf8_offset_ceil(&state.text, a1_u16);
    (
        sel_u8.start.saturating_sub(b0_u8),
        a1_u8.saturating_sub(sel_u8.end),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_utf16_conversion_and_relative_cursor_handle_hangul_and_surrogates() {
        let text = "a한😀b";
        let start = "a".len();
        let end = "a한😀".len();
        let u16_range = utf8_to_utf16_range(text, start..end);
        assert_eq!(u16_range, 1..4);
        assert_eq!(utf16_to_utf8_range(text, u16_range), start..end);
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

    #[test]
    fn delete_surrounding_counts_surrogate_pairs_in_utf16_units() {
        let state = EditingState {
            text: "a😀b".to_string(),
            selection: "a😀".len().."a😀".len(),
            composing: None,
        };
        assert_eq!(
            compute_utf8_delete_surrounding(&state, 2, 1),
            ("😀".len(), "b".len())
        );
    }
}
