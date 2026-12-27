//! Android `InputConnection` IME bridge methods on [`AndroidSession`].

use super::AndroidSession;
use crate::ime_bridge::{
    composing_cursor_bytes, compute_utf8_delete_surrounding, editor_action_from_android_code,
};
use krui_core::{utf16_to_utf8_range, ImeEvent};

impl AndroidSession {
    /// Dispatches Android `InputConnection.setComposingText(text, newCursorPosition)`.
    pub fn set_composing_text(&mut self, text: &str, new_cursor_pos: i32) -> bool {
        let before_key = self
            .reactive_session
            .enter(|| self.tree.ime_commit_target_state().map(|(k, _)| k));
        let cursor = composing_cursor_bytes(text, new_cursor_pos);
        let ok = self.dispatch_ime_synced(ImeEvent::SetComposing {
            text: text.to_string(),
            cursor,
        });
        if ok && (new_cursor_pos <= 0 || new_cursor_pos > 1) {
            let tree = &mut self.tree;
            let ime_host = &mut self.ime_host;
            let _ = self.reactive_session.enter(|| {
                if before_key.is_some() && tree.focused_ime_node_key() != before_key {
                    return false;
                }
                if let Some(after) = tree.focused_editing_state() {
                    if let Some(comp_range) = after.composing.clone() {
                        let pos = crate::ime_bridge::resolve_relative_utf16_cursor(
                            &after.text,
                            comp_range.clone(),
                            new_cursor_pos,
                        );
                        if pos < comp_range.start || pos > comp_range.end {
                            let _ = tree.ime_finish_composing();
                            let ok_sel = tree.dispatch_ime_event(ImeEvent::SetSelection(pos..pos));
                            tree.sync_text_input_host(ime_host);
                            return ok_sel;
                        }
                    }
                }
                false
            });
        }
        ok
    }

    /// Dispatches Android `InputConnection.commitText(text, newCursorPosition)`.
    pub fn commit_text(&mut self, text: &str, new_cursor_pos: i32) -> bool {
        let before = self
            .reactive_session
            .enter(|| self.tree.ime_commit_target_state());
        let ok = self.dispatch_ime_synced(ImeEvent::Commit(text.to_string()));
        if ok && new_cursor_pos != 1 {
            if let Some((commit_key, prev)) = before {
                let start_u8 = prev
                    .composing
                    .as_ref()
                    .map_or(prev.selection.start, |r| r.start);
                let end_u8 = start_u8.saturating_add(text.len());
                let tree = &mut self.tree;
                let ime_host = &mut self.ime_host;
                let _ = self.reactive_session.enter(|| {
                    if tree.focused_ime_node_key() != Some(commit_key) {
                        return false;
                    }
                    if let Some(after) = tree.focused_editing_state() {
                        let clamped_end =
                            after.text.floor_char_boundary(end_u8.min(after.text.len()));
                        let clamped_start =
                            after.text.floor_char_boundary(start_u8.min(clamped_end));
                        let pos = crate::ime_bridge::resolve_relative_utf16_cursor(
                            &after.text,
                            clamped_start..clamped_end,
                            new_cursor_pos,
                        );
                        let ok_sel = tree.dispatch_ime_event(ImeEvent::SetSelection(pos..pos));
                        tree.sync_text_input_host(ime_host);
                        ok_sel
                    } else {
                        false
                    }
                });
            }
        }
        ok
    }

    /// Dispatches `InputConnection.deleteSurroundingText` using UTF-16 code-unit lengths.
    pub fn delete_surrounding_text_utf16(&mut self, before_u16: i32, after_u16: i32) -> bool {
        let tree = &mut self.tree;
        let ime_host = &mut self.ime_host;
        self.reactive_session.enter(|| {
            if tree.has_active_ime_preedit() {
                let _ = tree.ime_finish_composing();
            }
            let Some(state) = tree.focused_editing_state() else {
                return false;
            };
            let (before_bytes, after_bytes) =
                compute_utf8_delete_surrounding(&state, before_u16, after_u16);
            let ok = tree.dispatch_ime_event(ImeEvent::DeleteSurrounding {
                before_bytes,
                after_bytes,
            });
            tree.sync_text_input_host(ime_host);
            ok
        })
    }

    /// Dispatches `InputConnection.setSelection(start, end)` using UTF-16 code-unit offsets.
    pub fn set_selection_utf16(&mut self, start_u16: i32, end_u16: i32) -> bool {
        let tree = &mut self.tree;
        let ime_host = &mut self.ime_host;
        self.reactive_session.enter(|| {
            if tree.has_active_ime_preedit() {
                let _ = tree.ime_finish_composing();
            }
            let Some(state) = tree.focused_editing_state() else {
                return false;
            };
            let a_u16 = start_u16.max(0) as usize;
            let b_u16 = end_u16.max(0) as usize;
            let (s_u16, e_u16) = (a_u16.min(b_u16), a_u16.max(b_u16));
            let range = utf16_to_utf8_range(&state.text, s_u16..e_u16);
            let ok = tree.dispatch_ime_event(ImeEvent::SetSelection(range));
            tree.sync_text_input_host(ime_host);
            ok
        })
    }

    /// Dispatches Android `InputConnection.finishComposingText`.
    pub fn finish_composing_text(&mut self) -> bool {
        self.dispatch_ime_synced(ImeEvent::FinishComposing)
    }

    /// Dispatches Android `InputConnection.performEditorAction(imeAction)`.
    pub fn perform_editor_action(&mut self, ime_action: i32) -> bool {
        self.dispatch_ime_synced(ImeEvent::EditorAction(editor_action_from_android_code(
            ime_action,
        )))
    }

    /// Stores a validated non-empty live-preview endpoint address sent by `TEXT_OP_CONNECT_PREVIEW`.
    pub fn set_preview_address(&mut self, address: &str) -> bool {
        let trimmed = address.trim();
        if trimmed.is_empty() {
            self.preview_address = None;
            return false;
        }
        self.preview_address = Some(trimmed.to_string());
        true
    }

    /// Returns the currently configured preview endpoint address, if any.
    pub fn preview_address(&self) -> Option<&str> {
        self.preview_address.as_deref()
    }

    /// Returns the current focused text [`krui_core::EditingState`] snapshot for JVM IME readback.
    pub fn editing_state(&self) -> Option<krui_core::EditingState> {
        self.tree.focused_editing_state()
    }

    /// Synchronizes `ime_host` and returns the active caret rectangle in logical coordinates.
    pub fn caret_rect(&mut self) -> Option<krui_core::LayoutRect> {
        let tree = &mut self.tree;
        let ime_host = &mut self.ime_host;
        self.reactive_session.enter(|| {
            tree.sync_text_input_host(ime_host);
            tree.focused_ime_cursor_area()
        })
    }

    fn dispatch_ime_synced(&mut self, event: ImeEvent) -> bool {
        let tree = &mut self.tree;
        let ime_host = &mut self.ime_host;
        self.reactive_session.enter(|| {
            let ok = tree.dispatch_ime_event(event);
            tree.sync_text_input_host(ime_host);
            ok
        })
    }
}
