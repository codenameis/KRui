//! Platform-neutral IME abstraction (`EditingState`, `ImeEvent`, `InputKind`, `EditorActionKind`, `TextInputHost`)
//! and UTF-8 <-> UTF-16 byte/code-unit range conversion for Android (`InputConnection`) and iOS (`UITextInput`).

use crate::view_tree::grapheme::{
    byte_to_char_idx, char_to_byte_idx, next_grapheme_char_idx, prev_grapheme_char_idx,
    snap_char_to_grapheme_boundary,
};
use crate::view_tree::{NodeId, ViewTreeInner};
pub use krui_ui_types::{
    clamp_to_char_boundary_floor, utf16_to_utf8_offset, utf16_to_utf8_range, utf8_to_utf16_offset,
    utf8_to_utf16_range, EditingState, EditorActionKind, ImeEvent, InputKind, TextInputHost,
};

mod editing;

pub(super) fn compute_surrounding_delete_char_range(
    text: &str,
    cursor_char_idx: usize,
    before_bytes: usize,
    after_bytes: usize,
) -> Option<(usize, usize)> {
    let char_count = text.chars().count();
    let cur_char = snap_char_to_grapheme_boundary(text, cursor_char_idx.min(char_count));
    let cur_byte = char_to_byte_idx(text, cur_char);
    let raw_start_byte = cur_byte.saturating_sub(before_bytes);
    let clamped_start_byte = clamp_to_char_boundary_floor(text, raw_start_byte);
    let mut start_char =
        snap_char_to_grapheme_boundary(text, byte_to_char_idx(text, clamped_start_byte));
    if start_char == cur_char && before_bytes > 0 && cur_char > 0 {
        start_char = prev_grapheme_char_idx(text, cur_char);
    }
    let mut clamped_end_byte = cur_byte.saturating_add(after_bytes).min(text.len());
    while clamped_end_byte < text.len() && !text.is_char_boundary(clamped_end_byte) {
        clamped_end_byte += 1;
    }
    let raw_end_char = byte_to_char_idx(text, clamped_end_byte);
    let snapped_end = snap_char_to_grapheme_boundary(text, raw_end_char);
    let mut end_char = if snapped_end < raw_end_char {
        next_grapheme_char_idx(text, snapped_end)
    } else {
        snapped_end
    };
    if end_char == cur_char && after_bytes > 0 && cur_char < char_count {
        end_char = next_grapheme_char_idx(text, cur_char);
    }
    (start_char < end_char).then_some((start_char, end_char))
}

/// Single authoritative resolver for the `<input>` node that owns the active [`TextInputHost`] session.
pub(crate) fn resolve_host_input_node_id(inner: &ViewTreeInner) -> Option<NodeId> {
    if let Some(target_nid) = inner.interaction.ime_target() {
        if let Some(node) = inner.node(target_nid) {
            let has_pending_ime = inner
                .text_edit(target_nid)
                .is_some_and(|e| !e.ime_state.preedit.is_empty());
            if !node.is_disabled() && has_pending_ime && node.role.is_text_editable() {
                return Some(target_nid);
            }
        }
    }
    if let Some(focused_nid) = inner
        .a11y_engine
        .focused_id()
        .and_then(|ak_id| NodeId::try_from(ak_id).ok())
    {
        if let Some(node) = inner.node(focused_nid) {
            if !node.is_disabled() && node.role.is_text_editable() {
                return Some(focused_nid);
            }
        }
    }
    None
}

pub(crate) fn build_node_editing_state(inner: &ViewTreeInner, nid: NodeId) -> Option<EditingState> {
    let node = inner.node(nid)?;
    let ed = inner.text_edit(nid);
    let raw_cur = ed.map_or(0, |e| e.cursor_char_idx);
    let sel_anchor = ed.and_then(|e| e.selection_anchor_char_idx);
    let preedit = ed.map_or("", |e| e.ime_state.preedit.as_str());
    let preedit_cursor = ed.and_then(|e| e.ime_state.preedit_cursor);

    let base_chars = node.text.chars().count();
    let cur_char = snap_char_to_grapheme_boundary(&node.text, raw_cur.min(base_chars));
    if node.is_secret() {
        const BULLET: char = '•';
        let bullet_len = BULLET.len_utf8();
        let masked_text: String = std::iter::repeat_n(BULLET, base_chars).collect();
        let cur_byte = cur_char.saturating_mul(bullet_len);
        let sel_range = match sel_anchor {
            Some(anchor_char) => {
                let a_char =
                    snap_char_to_grapheme_boundary(&node.text, anchor_char.min(base_chars));
                let a_byte = a_char.saturating_mul(bullet_len);
                a_byte.min(cur_byte)..a_byte.max(cur_byte)
            }
            None => cur_byte..cur_byte,
        };
        return Some(EditingState {
            text: masked_text,
            selection: sel_range,
            composing: None,
        });
    }
    let cur_byte = char_to_byte_idx(&node.text, cur_char);

    if preedit.is_empty() {
        let sel_range = match sel_anchor {
            Some(anchor_char) => {
                let a_char =
                    snap_char_to_grapheme_boundary(&node.text, anchor_char.min(base_chars));
                let a_byte = char_to_byte_idx(&node.text, a_char);
                a_byte.min(cur_byte)..a_byte.max(cur_byte)
            }
            None => cur_byte..cur_byte,
        };
        return Some(EditingState {
            text: node.text.clone(),
            selection: sel_range,
            composing: None,
        });
    }

    let mut combined = String::with_capacity(node.text.len() + preedit.len());
    combined.push_str(&node.text[..cur_byte]);
    combined.push_str(preedit);
    combined.push_str(&node.text[cur_byte..]);

    let comp_start = cur_byte;
    let comp_end = cur_byte + preedit.len();
    let selection = match preedit_cursor {
        Some((s, e)) => {
            let cs = clamp_to_char_boundary_floor(preedit, s);
            let ce = clamp_to_char_boundary_floor(preedit, e);
            (comp_start + cs.min(ce))..(comp_start + cs.max(ce))
        }
        None => comp_end..comp_end,
    };
    Some(EditingState {
        text: combined,
        selection,
        composing: Some(comp_start..comp_end),
    })
}
