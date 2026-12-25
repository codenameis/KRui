use super::{
    build_node_editing_state, clamp_to_char_boundary_floor, compute_surrounding_delete_char_range,
    resolve_host_input_node_id, EditingState, EditorActionKind, ImeEvent, InputKind, TextInputHost,
};
use crate::view_tree::grapheme::push_undo_snapshot;
use crate::view_tree::node::{
    byte_to_char_idx, char_to_byte_idx, delete_active_selection_in_node,
    snap_char_to_grapheme_boundary,
};
use crate::view_tree::ViewTree;
use krui_a11y::SemanticRole;
use krui_signals::batch;
use std::ops::Range;

impl ViewTree {
    /// Dispatches a platform-neutral [`ImeEvent`] into `ime_target` or the focused `<input>`.
    pub fn dispatch_ime_event(&mut self, event: ImeEvent) -> bool {
        match event {
            ImeEvent::Enabled => self.ime_enabled(),
            ImeEvent::Preedit {
                text,
                cursor_offset,
            } => self.ime_preedit(&text, cursor_offset),
            ImeEvent::SetComposing { text, cursor } => self.ime_preedit(&text, cursor),
            ImeEvent::Commit(text) => self.ime_commit(&text),
            ImeEvent::FinishComposing => self.ime_finish_composing(),
            ImeEvent::DeleteSurrounding {
                before_bytes,
                after_bytes,
            } => self.ime_delete_surrounding(before_bytes, after_bytes),
            ImeEvent::SetSelection(range) => self.ime_set_selection(range),
            ImeEvent::EditorAction(action) => self.ime_editor_action(action),
            ImeEvent::Disabled => self.ime_disabled(),
        }
    }

    /// Deletes `before_bytes` UTF-8 bytes before the cursor and `after_bytes` UTF-8 bytes after
    /// the cursor on the focused `<input>` (snapped to extended grapheme cluster boundaries).
    pub fn ime_delete_surrounding(&mut self, before_bytes: usize, after_bytes: usize) -> bool {
        if before_bytes == 0 && after_bytes == 0 {
            return false;
        }
        let Some((cb, updated_text)) = self.with_focused_input(|ctx| {
            if !ctx.edit.ime_state.preedit.is_empty() {
                return None;
            }
            push_undo_snapshot(ctx);
            let sel_deleted = delete_active_selection_in_node(ctx);
            if let Some((start_char, end_char)) = compute_surrounding_delete_char_range(
                &ctx.node.text,
                ctx.edit.cursor_char_idx,
                before_bytes,
                after_bytes,
            ) {
                let b0 = char_to_byte_idx(&ctx.node.text, start_char);
                let b1 = char_to_byte_idx(&ctx.node.text, end_char);
                ctx.node.text.replace_range(b0..b1, "");
                ctx.edit.cursor_char_idx = start_char;
                ctx.edit.selection_anchor_char_idx = None;
            } else if !sel_deleted {
                drop(ctx.edit.undo_stack.pop_back());
                return None;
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

    /// Sets the active selection or caret range in UTF-8 byte offsets within the focused `<input>`'s
    /// committed text (snapped to extended grapheme cluster boundaries).
    pub fn ime_set_selection(&mut self, range: Range<usize>) -> bool {
        self.with_focused_input(|ctx| {
            let start_byte = clamp_to_char_boundary_floor(&ctx.node.text, range.start);
            let end_byte = clamp_to_char_boundary_floor(&ctx.node.text, range.end);
            let start_char = snap_char_to_grapheme_boundary(
                &ctx.node.text,
                byte_to_char_idx(&ctx.node.text, start_byte),
            );
            let end_char = snap_char_to_grapheme_boundary(
                &ctx.node.text,
                byte_to_char_idx(&ctx.node.text, end_byte),
            );
            if start_char == end_char {
                ctx.edit.selection_anchor_char_idx = None;
                ctx.edit.cursor_char_idx = end_char;
            } else {
                ctx.edit.selection_anchor_char_idx = Some(start_char.min(end_char));
                ctx.edit.cursor_char_idx = start_char.max(end_char);
            }
            ctx.edit.preferred_x = None;
            ctx.edit.needs_caret_scroll = true;
            Some(())
        })
        .is_some()
    }

    /// Executes an [`EditorActionKind`] (`Done`, `Search`, `Send`, `Go` -> commits composition & triggers
    /// `onchange`; `Next` -> `Tab`; `Previous` -> `Shift+Tab`).
    pub fn ime_editor_action(&mut self, action: EditorActionKind) -> bool {
        let _ = self.ime_finish_composing();
        match action {
            EditorActionKind::Next => self.dispatch_key_tab(false).is_some(),
            EditorActionKind::Previous => self.dispatch_key_tab(true).is_some(),
            EditorActionKind::Done
            | EditorActionKind::Search
            | EditorActionKind::Send
            | EditorActionKind::Go => self.dispatch_key_enter(),
        }
    }

    /// Returns the current [`EditingState`] of the active host `<input>` node, if any.
    pub fn focused_editing_state(&self) -> Option<EditingState> {
        let inner = self.inner.borrow();
        let nid = resolve_host_input_node_id(&inner)?;
        build_node_editing_state(&inner, nid)
    }

    /// Returns the [`InputKind`] of the active host `<input>` node, if any.
    pub fn focused_input_kind(&self) -> Option<InputKind> {
        let inner = self.inner.borrow();
        let nid = resolve_host_input_node_id(&inner)?;
        let node = inner.node(nid)?;
        Some(
            if node.is_secret() || node.role == SemanticRole::PasswordInput {
                InputKind::Password
            } else {
                inner.control(nid).map_or(InputKind::Text, |c| c.input_kind)
            },
        )
    }

    /// Returns the opaque node identity (`A11yId`) of the active host `<input>` or `ime_target`.
    pub fn focused_ime_node_key(&self) -> Option<u64> {
        let inner = self.inner.borrow();
        resolve_host_input_node_id(&inner).map(|nid| crate::view_tree::A11yId::from(nid).0)
    }

    /// Synchronizes a [`TextInputHost`] with the `ViewTree`'s active `<input>` focus, [`InputKind`],
    /// caret area, and [`EditingState`].
    pub fn sync_text_input_host<H: TextInputHost + ?Sized>(&self, host: &mut H) {
        host.set_focused_node_identity(self.focused_ime_node_key());
        if let (Some(kind), Some(rect), Some(state)) = (
            self.focused_input_kind(),
            self.focused_ime_cursor_area(),
            self.focused_editing_state(),
        ) {
            host.show_keyboard(kind);
            host.set_caret_rect(rect);
            host.set_editing_state(&state);
        } else {
            host.hide_keyboard();
        }
    }
}
