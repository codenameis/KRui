//! Grapheme-cluster navigation, word boundary detection, single-line/multiline text normalization,
//! horizontal/vertical input scroll clamping, and undo/redo snapshot helpers.

pub use crate::view_tree::dom::dom_store::components::TextEditSnapshot;
use crate::view_tree::ime::text_edit::NodeEditBorrow;
use krui_style::sanitize_untrusted_text;

mod word_ops;
pub(crate) use crate::view_tree::content_box::sync_node_text_context;
pub(crate) use word_ops::{
    TextareaScrollMetrics, byte_to_char_idx, char_to_byte_idx, delete_active_selection_in_node,
    next_grapheme_char_idx, next_word_char_idx, prev_grapheme_char_idx, prev_word_char_idx,
    snap_char_to_grapheme_boundary, textarea_visible_inner_height, update_input_scroll_x,
    update_textarea_scroll_y,
};

/// Maximum number of undo/redo snapshots retained per `<input>` / `<textarea>` node.
pub const MAX_TEXT_UNDO_HISTORY: usize = 64;

/// Records the current text/caret/selection state onto `undo_stack` and clears `redo_stack`.
pub(crate) fn push_undo_snapshot(ctx: &mut NodeEditBorrow<'_>) {
    let snap = TextEditSnapshot {
        text: ctx.node.text.clone(),
        cursor_char_idx: ctx.edit.cursor_char_idx,
        selection_anchor_char_idx: ctx.edit.selection_anchor_char_idx,
    };
    if ctx
        .edit
        .undo_stack
        .back()
        .is_some_and(|last| last.text == snap.text)
    {
        return;
    }
    if ctx.edit.undo_stack.len() >= MAX_TEXT_UNDO_HISTORY {
        drop(ctx.edit.undo_stack.pop_front());
    }
    ctx.edit.undo_stack.push_back(snap);
    ctx.edit.redo_stack.clear();
}

/// Normalizes text for a single-line `<input>`, stripping BiDi overrides and replacing
/// `\r\n`, `\r`, `\n`, and `\t` with `' '` while removing other control characters.
pub(crate) fn sanitize_single_line_text(raw: &str) -> String {
    let mut norm = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                let _ = chars.next();
            }
            norm.push(' ');
        } else if ch == '\n' || ch == '\t' {
            norm.push(' ');
        } else if !ch.is_control() {
            norm.push(ch);
        }
    }
    sanitize_untrusted_text(&norm)
}

/// Normalizes text for a multiline `<textarea>`, stripping BiDi overrides, normalizing
/// `\r\n` and `\r` to `\n`, replacing `\t` with `' '`, and removing other control characters.
pub(crate) fn sanitize_multiline_text(raw: &str) -> String {
    let mut norm = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                let _ = chars.next();
            }
            norm.push('\n');
        } else if ch == '\n' {
            norm.push('\n');
        } else if ch == '\t' {
            norm.push(' ');
        } else if !ch.is_control() {
            norm.push(ch);
        }
    }
    sanitize_untrusted_text(&norm)
}

/// Maps a character index `idx` from `old_text` into `new_text` by matching unchanged prefix and
/// suffix character spans so external `bind:value` updates preserve caret and selection offsets.
pub(crate) fn map_char_idx_across_text_update(old_text: &str, new_text: &str, idx: usize) -> usize {
    let old_chars: Vec<char> = old_text.chars().collect();
    let new_chars: Vec<char> = new_text.chars().collect();
    let (old_len, new_len) = (old_chars.len(), new_chars.len());
    let clamped = idx.min(old_len);
    let mut prefix = 0;
    while prefix < old_len && prefix < new_len && old_chars[prefix] == new_chars[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < (old_len - prefix)
        && suffix < (new_len - prefix)
        && old_chars[old_len - 1 - suffix] == new_chars[new_len - 1 - suffix]
    {
        suffix += 1;
    }
    let mapped = if clamped <= prefix && (prefix > 0 || clamped < old_len - suffix) {
        clamped
    } else if clamped >= old_len - suffix {
        new_len.saturating_sub(old_len - clamped)
    } else {
        new_len.saturating_sub(suffix).min(new_len)
    };
    snap_char_to_grapheme_boundary(new_text, mapped.min(new_len))
}
