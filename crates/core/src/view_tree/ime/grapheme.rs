//! Grapheme-cluster navigation, word boundary detection, single-line/multiline text normalization,
//! horizontal/vertical input scroll clamping, and undo/redo snapshot helpers.

pub use crate::view_tree::dom::dom_store::components::TextEditSnapshot;
pub(crate) use crate::view_tree::dom::dom_store::components::{
    byte_to_char_idx, char_to_byte_idx, snap_char_to_grapheme_boundary,
};
use crate::view_tree::ime::text_edit::NodeEditBorrow;
use crate::view_tree::ime_actions::CARET_RIGHT_MARGIN;
use krui_style::{CompiledStyle, LayoutRect, sanitize_untrusted_text};
use unicode_segmentation::UnicodeSegmentation;

pub(crate) use crate::view_tree::content_box::sync_node_text_context;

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

/// Computes the visible inner horizontal width of a single-line `<input>` box.
pub(crate) fn input_visible_inner_width(world_rect: LayoutRect, style: &CompiledStyle) -> f32 {
    let cb = crate::view_tree::content_box::content_box_rect(world_rect, &style.layout);
    let right_extra = (CARET_RIGHT_MARGIN - style.layout.padding.right).max(0.0);
    (cb.width - right_extra).max(1.0)
}

/// Computes the visible inner vertical height of a multiline `<textarea>` box.
pub(crate) fn textarea_visible_inner_height(world_rect: LayoutRect, style: &CompiledStyle) -> f32 {
    crate::view_tree::content_box::content_box_rect(world_rect, &style.layout)
        .height
        .max(1.0)
}

/// Updates `scroll_x` by the minimal delta needed to keep `raw_cursor_x` visible inside `world_rect`.
pub(crate) fn update_input_scroll_x(
    scroll_x: f32,
    raw_cursor_x: f32,
    measured_width: f32,
    world_rect: LayoutRect,
    style: &CompiledStyle,
) -> f32 {
    if world_rect.width <= 0.0 {
        return 0.0;
    }
    let inner_w = input_visible_inner_width(world_rect, style);
    let max_scroll = (measured_width - inner_w).max(0.0);
    let mut next = scroll_x.clamp(0.0, max_scroll);
    if raw_cursor_x < next {
        next = raw_cursor_x;
    } else if raw_cursor_x > next + inner_w {
        next = raw_cursor_x - inner_w;
    }
    next.clamp(0.0, max_scroll)
}

#[derive(Clone, Copy)]
pub(crate) struct TextareaScrollMetrics {
    pub(crate) line_top: f32,
    pub(crate) line_height: f32,
    pub(crate) measured_height: f32,
}

/// Clamps `<textarea>` `scroll_y` and, when `needs_caret_scroll` is `true`, scrolls minimally so the
/// caret line `[line_top, line_top + line_height]` stays visible inside the inner content box.
pub(crate) fn update_textarea_scroll_y(
    scroll_y: f32,
    needs_caret_scroll: bool,
    metrics: TextareaScrollMetrics,
    world_rect: LayoutRect,
    style: &CompiledStyle,
) -> f32 {
    let TextareaScrollMetrics {
        line_top,
        line_height,
        measured_height,
    } = metrics;
    if world_rect.height <= 0.0 {
        return 0.0;
    }
    let inner_h = textarea_visible_inner_height(world_rect, style);
    let max_scroll = (measured_height.max(line_top + line_height) - inner_h).max(0.0);
    let mut next = scroll_y.clamp(0.0, max_scroll);
    if needs_caret_scroll {
        if line_top < next {
            next = line_top;
        } else if line_top + line_height > next + inner_h {
            next = line_top + line_height - inner_h;
        }
    }
    next.clamp(0.0, max_scroll)
}

pub(crate) fn delete_active_selection_in_node(ctx: &mut NodeEditBorrow<'_>) -> bool {
    let Some(anchor) = ctx.edit.selection_anchor_char_idx.take() else {
        return false;
    };
    let char_count = ctx.node.text.chars().count();
    let a = snap_char_to_grapheme_boundary(&ctx.node.text, anchor.min(char_count));
    let cur =
        snap_char_to_grapheme_boundary(&ctx.node.text, ctx.edit.cursor_char_idx.min(char_count));
    let (start, end) = (a.min(cur), a.max(cur));
    if start < end {
        let (b0, b1) = (
            char_to_byte_idx(&ctx.node.text, start),
            char_to_byte_idx(&ctx.node.text, end),
        );
        ctx.node.text.replace_range(b0..b1, "");
        ctx.edit.cursor_char_idx = start;
        true
    } else {
        false
    }
}

/// Returns the character index of the grapheme cluster boundary immediately before `cur_char_idx`.
pub(crate) fn prev_grapheme_char_idx(s: &str, cur_char_idx: usize) -> usize {
    if cur_char_idx == 0 {
        return 0;
    }
    let (mut acc, mut prev) = (0, 0);
    for g in UnicodeSegmentation::graphemes(s, true) {
        let g_chars = g.chars().count();
        if acc + g_chars >= cur_char_idx {
            return acc;
        }
        prev = acc;
        acc += g_chars;
    }
    prev
}

/// Returns the character index of the grapheme cluster boundary immediately after `cur_char_idx`.
pub(crate) fn next_grapheme_char_idx(s: &str, cur_char_idx: usize) -> usize {
    let mut acc = 0;
    for g in UnicodeSegmentation::graphemes(s, true) {
        let g_chars = g.chars().count();
        if acc + g_chars > cur_char_idx {
            return acc + g_chars;
        }
        acc += g_chars;
    }
    acc
}

fn is_word_segment(seg: &str) -> bool {
    seg.chars().any(|c| c.is_alphanumeric() || c == '_')
}

/// Returns the character index of the previous Unicode word boundary before `cur_char_idx`.
pub(crate) fn prev_word_char_idx(s: &str, cur_char_idx: usize) -> usize {
    if cur_char_idx == 0 {
        return 0;
    }
    let mut acc = 0;
    let mut last_word_start = None;
    let mut last_non_ws_start = None;
    for seg in UnicodeSegmentation::split_word_bounds(s) {
        let seg_chars = seg.chars().count();
        if acc >= cur_char_idx {
            break;
        }
        if is_word_segment(seg) {
            last_word_start = Some(acc);
        } else if seg.chars().any(|c| !c.is_whitespace()) {
            last_non_ws_start = Some(acc);
        }
        acc += seg_chars;
    }
    snap_char_to_grapheme_boundary(s, last_word_start.or(last_non_ws_start).unwrap_or(0))
}

/// Returns the character index of the next Unicode word boundary after `cur_char_idx`.
pub(crate) fn next_word_char_idx(s: &str, cur_char_idx: usize) -> usize {
    let char_count = s.chars().count();
    if cur_char_idx >= char_count {
        return char_count;
    }
    let mut acc = 0;
    let mut fallback_non_ws_end = None;
    for seg in UnicodeSegmentation::split_word_bounds(s) {
        let seg_chars = seg.chars().count();
        let seg_end = acc + seg_chars;
        if seg_end > cur_char_idx {
            if is_word_segment(seg) {
                return snap_char_to_grapheme_boundary(s, seg_end);
            }
            if fallback_non_ws_end.is_none() && seg.chars().any(|c| !c.is_whitespace()) {
                fallback_non_ws_end = Some(seg_end);
            }
        }
        acc = seg_end;
    }
    snap_char_to_grapheme_boundary(s, fallback_non_ws_end.unwrap_or(char_count))
}
