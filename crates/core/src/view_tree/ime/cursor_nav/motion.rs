use crate::view_tree::grapheme::{
    char_to_byte_idx, delete_active_selection_in_node, next_word_char_idx, prev_word_char_idx,
    push_undo_snapshot, snap_char_to_grapheme_boundary, TextEditSnapshot, MAX_TEXT_UNDO_HISTORY,
};
use crate::view_tree::{InputKind, NodeId, ViewTree};
use krui_a11y::SemanticRole;
use krui_signals::batch;

impl ViewTree {
    /// Deletes the active selection or the Unicode word before the cursor (`Ctrl+Backspace`).
    pub fn dispatch_delete_word_backward(&mut self) -> bool {
        self.delete_word_or_selection(true)
    }

    /// Deletes the active selection or the Unicode word after the cursor (`Ctrl+Delete`).
    pub fn dispatch_delete_word_forward(&mut self) -> bool {
        self.delete_word_or_selection(false)
    }

    fn delete_word_or_selection(&mut self, backward: bool) -> bool {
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
                if backward && cur > 0 {
                    let prev_w = if ctx.node.is_secret() {
                        0
                    } else {
                        prev_word_char_idx(&ctx.node.text, cur)
                    };
                    let b0 = char_to_byte_idx(&ctx.node.text, prev_w);
                    let b1 = char_to_byte_idx(&ctx.node.text, cur);
                    ctx.node.text.replace_range(b0..b1, "");
                    ctx.edit.cursor_char_idx = prev_w;
                } else if !backward && cur < char_count {
                    let next_w = if ctx.node.is_secret() {
                        char_count
                    } else {
                        next_word_char_idx(&ctx.node.text, cur)
                    };
                    let b0 = char_to_byte_idx(&ctx.node.text, cur);
                    let b1 = char_to_byte_idx(&ctx.node.text, next_w);
                    ctx.node.text.replace_range(b0..b1, "");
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

    /// Undoes the most recent text edit transaction on the focused `<input>` (`Ctrl+Z`).
    pub fn dispatch_undo(&mut self) -> bool {
        self.flush_stale_blur_commit_if_focus_moved();
        let Some((cb, updated_text)) = self.with_focused_input(|ctx| {
            if !ctx.edit.ime_state.preedit.is_empty() {
                return None;
            }
            let prev = ctx.edit.undo_stack.pop_back()?;
            let current = TextEditSnapshot {
                text: ctx.node.text.clone(),
                cursor_char_idx: ctx.edit.cursor_char_idx,
                selection_anchor_char_idx: ctx.edit.selection_anchor_char_idx,
            };
            if ctx.edit.redo_stack.len() >= MAX_TEXT_UNDO_HISTORY {
                drop(ctx.edit.redo_stack.pop_front());
            }
            ctx.edit.redo_stack.push_back(current);
            let char_len = prev.text.chars().count();
            ctx.node.text = prev.text;
            ctx.edit.cursor_char_idx = prev.cursor_char_idx.min(char_len);
            ctx.edit.selection_anchor_char_idx =
                prev.selection_anchor_char_idx.map(|a| a.min(char_len));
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

    /// Redoes the most recently undone text edit transaction on the focused `<input>` (`Ctrl+Y` / `Ctrl+Shift+Z`).
    pub fn dispatch_redo(&mut self) -> bool {
        self.flush_stale_blur_commit_if_focus_moved();
        let Some((cb, updated_text)) = self.with_focused_input(|ctx| {
            if !ctx.edit.ime_state.preedit.is_empty() {
                return None;
            }
            let next = ctx.edit.redo_stack.pop_back()?;
            let current = TextEditSnapshot {
                text: ctx.node.text.clone(),
                cursor_char_idx: ctx.edit.cursor_char_idx,
                selection_anchor_char_idx: ctx.edit.selection_anchor_char_idx,
            };
            if ctx.edit.undo_stack.len() >= MAX_TEXT_UNDO_HISTORY {
                drop(ctx.edit.undo_stack.pop_front());
            }
            ctx.edit.undo_stack.push_back(current);
            let char_len = next.text.chars().count();
            ctx.node.text = next.text;
            ctx.edit.cursor_char_idx = next.cursor_char_idx.min(char_len);
            ctx.edit.selection_anchor_char_idx =
                next.selection_anchor_char_idx.map(|a| a.min(char_len));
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

    /// Sets the virtual keyboard [`InputKind`] (`Text`, `Password`, `Number`, `Email`, `Search`) on `node_id`.
    pub fn set_input_kind(&mut self, node_id: NodeId, kind: InputKind) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_none() {
            return;
        }
        crate::view_tree::dom::dom_attrs::apply_input_kind_transition(&mut inner, node_id, kind);
    }

    /// Returns the [`InputKind`] configured on `node_id`, or `None` if `node_id` is stale.
    pub fn node_input_kind(&self, node_id: NodeId) -> Option<InputKind> {
        let inner = self.inner.borrow();
        let n = inner.node(node_id)?;
        if n.is_secret() || n.role == SemanticRole::PasswordInput {
            Some(InputKind::Password)
        } else {
            Some(
                inner
                    .control(node_id)
                    .map_or(InputKind::Text, |c| c.input_kind),
            )
        }
    }

    /// Returns the horizontal scroll offset (`scroll_x`) of `node_id`, or `None` if `node_id` is stale.
    pub fn node_scroll_x(&self, node_id: NodeId) -> Option<f32> {
        let inner = self.inner.borrow();
        let node = inner.node(node_id)?;
        if node.role.is_text_editable() {
            Some(inner.text_edit(node_id).map_or(0.0, |e| e.scroll_x))
        } else {
            Some(
                inner
                    .scroll(node_id)
                    .map_or(0.0, |s| s.scroll_x.clamp(0.0, s.cached_max_scroll_x)),
            )
        }
    }

    /// Returns the vertical scroll offset (`scroll_y`) of `node_id`, or `None` if `node_id` is stale.
    pub fn node_scroll_y(&self, node_id: NodeId) -> Option<f32> {
        let inner = self.inner.borrow();
        let node = inner.node(node_id)?;
        if node.role == SemanticRole::MultilineTextInput {
            Some(inner.text_edit(node_id).map_or(0.0, |e| e.scroll_y))
        } else {
            Some(inner.scroll(node_id).map_or(0.0, |s| s.scroll_y))
        }
    }
}
