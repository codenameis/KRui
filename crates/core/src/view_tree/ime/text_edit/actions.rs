use super::insert_clean_str_at_cursor;
use crate::view_tree::grapheme::{
    char_to_byte_idx, delete_active_selection_in_node, next_grapheme_char_idx,
    prev_grapheme_char_idx, push_undo_snapshot, sanitize_multiline_text, sanitize_single_line_text,
    snap_char_to_grapheme_boundary,
};
use crate::view_tree::node::is_node_text_selectable;
use crate::view_tree::style_bridge::semantic_visibility::{
    is_node_a11y_visible, is_node_within_active_modal,
};
use crate::view_tree::{NodeId, ViewTree};
use krui_a11y::SemanticRole;
use krui_signals::batch;

impl ViewTree {
    /// Selects all text (`Ctrl+A`) in the currently focused selectable node (`<input>` or `user-select: text`).
    pub fn select_all(&mut self) -> bool {
        let mut inner = self.inner.borrow_mut();
        let focused = inner
            .a11y_engine
            .focused_id()
            .and_then(|ak_id| NodeId::try_from(ak_id).ok());
        let Some(nid) = focused.or(inner.interaction.selection_owner()) else {
            return false;
        };
        let Some(char_count) = inner.node(nid).and_then(|node| {
            is_node_text_selectable(node)
                .then(|| node.text.chars().count())
                .filter(|&len| len > 0)
        }) else {
            return false;
        };
        let edit = inner.ensure_text_edit(nid);
        edit.selection_anchor_char_idx = Some(0);
        edit.cursor_char_idx = char_count;
        edit.needs_caret_scroll = true;
        inner.mark_dirty();
        true
    }

    /// Selects all text inside a specific selectable `node_id` (used by `NodeRef::select_all`).
    pub fn select_all_node(&mut self, node_id: NodeId) -> bool {
        let mut inner = self.inner.borrow_mut();
        if inner.style.needs_restyle() {
            crate::view_tree::sync::flush_pending_restyle(&mut inner);
        }
        if !is_node_a11y_visible(&inner, node_id) || !is_node_within_active_modal(&inner, node_id) {
            return false;
        }
        let Some(char_count) = inner.node(node_id).and_then(|node| {
            is_node_text_selectable(node)
                .then(|| node.text.chars().count())
                .filter(|&len| len > 0)
        }) else {
            return false;
        };
        inner.clear_other_text_selections(Some(node_id));
        inner.interaction.set_selection_owner(Some(node_id));
        let edit = inner.ensure_text_edit(node_id);
        edit.selection_anchor_char_idx = Some(0);
        edit.cursor_char_idx = char_count;
        edit.needs_caret_scroll = true;
        inner.mark_dirty();
        true
    }

    fn clamp_selection_range(
        text: &str,
        cursor_char_idx: usize,
        selection_anchor_char_idx: Option<usize>,
    ) -> Option<(usize, usize, usize)> {
        let anchor = selection_anchor_char_idx?;
        let char_count = text.chars().count();
        let a = snap_char_to_grapheme_boundary(text, anchor.min(char_count));
        let cur = snap_char_to_grapheme_boundary(text, cursor_char_idx.min(char_count));
        let (start, end) = (a.min(cur), a.max(cur));
        (start < end).then(|| {
            (
                start,
                char_to_byte_idx(text, start),
                char_to_byte_idx(text, end),
            )
        })
    }

    /// Returns the currently selected text (`Ctrl+C`) from the focused selectable node, if any.
    ///
    /// Secret/password inputs (`is_secret == true`) never expose their text to the clipboard.
    pub fn selected_text(&self) -> Option<String> {
        let inner = self.inner.borrow();
        let focused = inner
            .a11y_engine
            .focused_id()
            .and_then(|id| NodeId::try_from(id).ok())
            .filter(|&fid| {
                inner.node(fid).is_some_and(is_node_text_selectable)
                    && inner
                        .text_edit(fid)
                        .is_some_and(|e| e.selection_anchor_char_idx.is_some())
            });
        let nid = focused.or(inner.interaction.selection_owner())?;
        let node = inner.node(nid)?;
        if node.is_secret() || !is_node_text_selectable(node) {
            return None;
        }
        let ed = inner.text_edit(nid)?;
        let (_, b0, b1) = Self::clamp_selection_range(
            &node.text,
            ed.cursor_char_idx,
            ed.selection_anchor_char_idx,
        )?;
        Some(node.text[b0..b1].to_string())
    }

    /// Cuts the currently selected text (`Ctrl+X`) from a focused `<input>` widget and returns the cut string.
    pub fn cut_selected_text(&mut self) -> Option<String> {
        self.flush_stale_blur_commit_if_focus_moved();
        let (cut_str, cb, updated_text) = self.with_focused_input(|ctx| {
            if ctx.node.is_secret() || !ctx.edit.ime_state.preedit.is_empty() {
                return None;
            }
            let (start, b0, b1) = Self::clamp_selection_range(
                &ctx.node.text,
                ctx.edit.cursor_char_idx,
                ctx.edit.selection_anchor_char_idx,
            )?;
            push_undo_snapshot(ctx);
            let cut = ctx.node.text[b0..b1].to_string();
            ctx.node.text.replace_range(b0..b1, "");
            ctx.edit.cursor_char_idx = start;
            ctx.edit.selection_anchor_char_idx = None;
            ctx.edit.preferred_x = None;
            ctx.edit.needs_caret_scroll = true;
            ctx.node.set_text_dirty(true);
            Some((cut, ctx.on_input.clone(), ctx.node.text.clone()))
        })?;
        if let Some(on_input) = cb {
            batch(|| on_input(updated_text));
        }
        Some(cut_str)
    }

    /// Inserts committed/pasted text at the current cursor position in the focused `<input>` widget.
    pub fn dispatch_text_input(&mut self, raw_committed: &str) -> bool {
        self.flush_stale_blur_commit_if_focus_moved();
        let Some((cb, updated_text)) = self.with_focused_input(|ctx| {
            let clean = if ctx.node.role == SemanticRole::MultilineTextInput {
                sanitize_multiline_text(raw_committed)
            } else {
                sanitize_single_line_text(raw_committed)
            };
            if clean.is_empty() {
                return None;
            }
            ctx.edit.ime_state.preedit.clear();
            ctx.edit.ime_state.preedit_cursor = None;
            ctx.edit.ime_state.pending_blur_commit = None;
            Some(insert_clean_str_at_cursor(ctx, &clean))
        }) else {
            return false;
        };
        if let Some(on_input) = cb {
            batch(|| on_input(updated_text));
        }
        true
    }

    /// Convenience wrapper around [`ViewTree::ime_preedit`] with `cursor_offset = None`.
    pub fn dispatch_ime_preedit(&mut self, preedit: &str) -> bool {
        self.ime_preedit(preedit, None)
    }

    fn delete_grapheme_or_selection(&mut self, backspace: bool) -> bool {
        self.flush_stale_blur_commit_if_focus_moved();
        let Some((cb, updated_text)) = self.with_focused_input(|ctx| {
            if !ctx.edit.ime_state.preedit.is_empty() {
                return None;
            }
            push_undo_snapshot(ctx);
            if !delete_active_selection_in_node(ctx) {
                let char_count = ctx.node.text.chars().count();
                let cur = snap_char_to_grapheme_boundary(
                    &ctx.node.text,
                    ctx.edit.cursor_char_idx.min(char_count),
                );
                if backspace && cur > 0 {
                    let prev_char = prev_grapheme_char_idx(&ctx.node.text, cur);
                    let start_byte = char_to_byte_idx(&ctx.node.text, prev_char);
                    let end_byte = char_to_byte_idx(&ctx.node.text, cur);
                    ctx.node.text.replace_range(start_byte..end_byte, "");
                    ctx.edit.cursor_char_idx = prev_char;
                } else if !backspace && cur < char_count {
                    let next_char = next_grapheme_char_idx(&ctx.node.text, cur);
                    let start_byte = char_to_byte_idx(&ctx.node.text, cur);
                    let end_byte = char_to_byte_idx(&ctx.node.text, next_char);
                    ctx.node.text.replace_range(start_byte..end_byte, "");
                } else {
                    drop(ctx.edit.undo_stack.pop_back());
                    return None;
                }
            }
            ctx.edit.preferred_x = None;
            ctx.edit.needs_caret_scroll = true;
            ctx.node.set_text_dirty(true);
            Some((ctx.on_input.clone(), ctx.node.text.clone()))
        }) else {
            return false;
        };
        if let Some(on_input) = cb {
            batch(|| on_input(updated_text));
        }
        true
    }

    /// Deletes the active selection or the extended grapheme cluster before the cursor (`Backspace`).
    pub fn dispatch_backspace(&mut self) -> bool {
        self.delete_grapheme_or_selection(true)
    }

    /// Deletes the active selection or the extended grapheme cluster after the cursor (`Delete`).
    pub fn dispatch_delete(&mut self) -> bool {
        self.delete_grapheme_or_selection(false)
    }

    /// Returns the selection anchor character index of `node_id` (`Some(anchor)` when active,
    /// or `None` when collapsed or `node_id` is stale).
    pub fn node_selection_anchor_char_idx(&self, node_id: NodeId) -> Option<usize> {
        let inner = self.inner.borrow();
        let _ = inner.node(node_id)?;
        inner
            .text_edit(node_id)
            .and_then(|e| e.selection_anchor_char_idx)
    }
}
