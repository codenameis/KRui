//! Android `InputConnection` IME bridge methods forwarding through [`HostImeCommand`].

use super::AndroidSession;
use crate::ime_bridge::editor_action_from_android_code;
use krui_host_api::HostImeCommand;
use krui_style::LayoutRect;
use krui_ui_types::EditingState;

impl AndroidSession {
    /// Dispatches Android `InputConnection.setComposingText(text, newCursorPosition)`.
    pub fn set_composing_text(&mut self, text: &str, new_cursor_pos: i32) -> bool {
        self.dispatch_ime_command(HostImeCommand::SetComposingUtf16 {
            text: text.to_string(),
            new_cursor_pos,
        })
    }

    /// Dispatches Android `InputConnection.commitText(text, newCursorPosition)`.
    pub fn commit_text(&mut self, text: &str, new_cursor_pos: i32) -> bool {
        self.dispatch_ime_command(HostImeCommand::CommitUtf16 {
            text: text.to_string(),
            new_cursor_pos,
        })
    }

    /// Dispatches `InputConnection.deleteSurroundingText` using UTF-16 code-unit lengths.
    pub fn delete_surrounding_text_utf16(&mut self, before_u16: i32, after_u16: i32) -> bool {
        self.dispatch_ime_command(HostImeCommand::DeleteSurroundingUtf16 {
            before_u16,
            after_u16,
        })
    }

    /// Dispatches `InputConnection.setSelection(start, end)` using UTF-16 code-unit offsets.
    pub fn set_selection_utf16(&mut self, start_u16: i32, end_u16: i32) -> bool {
        self.dispatch_ime_command(HostImeCommand::SetSelectionUtf16 { start_u16, end_u16 })
    }

    /// Dispatches Android `InputConnection.finishComposingText`.
    pub fn finish_composing_text(&mut self) -> bool {
        self.dispatch_ime_command(HostImeCommand::FinishComposing)
    }

    /// Dispatches Android `InputConnection.performEditorAction(imeAction)`.
    pub fn perform_editor_action(&mut self, ime_action: i32) -> bool {
        self.dispatch_ime_command(HostImeCommand::EditorAction(
            editor_action_from_android_code(ime_action),
        ))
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

    /// Returns the live focused text [`EditingState`] snapshot for JVM IME readback.
    pub fn editing_state(&self) -> Option<EditingState> {
        self.app.ime_output().editing_state
    }

    /// Synchronizes `ime_host` from live app state and returns the active caret rectangle in logical coordinates.
    pub fn caret_rect(&mut self) -> Option<LayoutRect> {
        let ime = self.app.ime_output();
        self.sync_ime_from_output(&ime);
        ime.cursor_area
    }

    fn dispatch_ime_command(&mut self, cmd: HostImeCommand) -> bool {
        let outcome = self.app.input(crate::input_translate::translate_ime(cmd));
        self.sync_ime_from_output(&outcome.platform.ime);
        outcome.handled
    }
}
