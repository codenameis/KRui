//! Input routing and Android UTF-16 IME command execution for [`super::CoreApp`].

use super::CoreApp;
use krui_host_api::{ClipboardRequest, HostImeCommand, HostInputEvent};
use krui_ui_types::{
    composing_cursor_bytes, compute_utf8_delete_surrounding, resolve_relative_utf16_cursor,
    utf16_to_utf8_range, ImeEvent, KeyAction, PointerButton,
};

pub(super) fn dispatch_host_input(app: &mut CoreApp, event: HostInputEvent) -> bool {
    match event {
        HostInputEvent::PointerMove { x, y, mods } => {
            if !x.is_finite() || !y.is_finite() {
                return false;
            }
            app.lifecycle
                .session
                .enter(|| app.tree.dispatch_pointer_move_with_mods(x, y, mods))
        }
        HostInputEvent::PointerDrag { x, y, .. } => {
            if !x.is_finite() || !y.is_finite() {
                return false;
            }
            app.lifecycle
                .session
                .enter(|| app.tree.dispatch_pointer_drag(x, y))
        }
        HostInputEvent::PointerDown { x, y } => {
            if !x.is_finite() || !y.is_finite() {
                return false;
            }
            app.left_mouse_down = true;
            app.lifecycle
                .session
                .enter(|| app.tree.dispatch_pointer_down(x, y))
        }
        HostInputEvent::PointerUp { x, y } => handle_pointer_up(app, x, y),
        HostInputEvent::PointerButton {
            x,
            y,
            button,
            pressed,
            mods,
            now,
        } => handle_pointer_button(app, (x, y), button, pressed, mods, now),
        HostInputEvent::PointerLeave => app
            .lifecycle
            .session
            .enter(|| app.tree.dispatch_pointer_leave()),
        HostInputEvent::RelativePointerMotion { dx, dy, mods } => {
            if !dx.is_finite() || !dy.is_finite() {
                return false;
            }
            app.lifecycle
                .session
                .enter(|| app.tree.dispatch_relative_pointer_motion(dx, dy, mods))
        }
        HostInputEvent::Wheel { x, y, dx, dy, mods } => {
            if !x.is_finite() || !y.is_finite() || !dx.is_finite() || !dy.is_finite() {
                return false;
            }
            app.lifecycle
                .session
                .enter(|| app.tree.dispatch_wheel(x, y, dx, dy, mods))
        }
        HostInputEvent::Touch {
            id,
            phase,
            x,
            y,
            dt_secs,
        } => handle_touch(app, id, phase, (x, y), dt_secs),
        HostInputEvent::Key { info, mods, repeat } => app.lifecycle.session.enter(|| {
            let action = app.tree.dispatch_routed_key(&info, mods, repeat);
            apply_key_action(&mut app.tree, &mut app.pending.clipboard, action)
        }),
        HostInputEvent::ClipboardPaste(text) => {
            !text.is_empty()
                && app
                    .lifecycle
                    .session
                    .enter(|| app.tree.dispatch_text_input(&text))
        }
        HostInputEvent::TextInput(text) => app
            .lifecycle
            .session
            .enter(|| app.tree.dispatch_text_input(&text)),
        HostInputEvent::Backspace => app
            .lifecycle
            .session
            .enter(|| app.tree.dispatch_backspace()),
        HostInputEvent::KeyActivate => app
            .lifecycle
            .session
            .enter(|| app.tree.dispatch_key_activate()),
        HostInputEvent::KeySpace => app
            .lifecycle
            .session
            .enter(|| app.tree.dispatch_key_space()),
        HostInputEvent::Ime(cmd) => dispatch_ime_command(app, cmd),
        HostInputEvent::FocusNode(node_id) => app
            .lifecycle
            .session
            .enter(|| app.tree.set_focus_to_node(node_id)),
        HostInputEvent::A11yAction(req) => app
            .lifecycle
            .session
            .enter(|| app.tree.dispatch_neutral_a11y_action(&req)),
        HostInputEvent::WindowFocusChanged(focused) => handle_window_focus(app, focused),
        HostInputEvent::SetCaretVisible(visible) => app
            .lifecycle
            .session
            .enter(|| app.tree.set_caret_visible(visible)),
    }
}

fn handle_pointer_up(app: &mut CoreApp, x: Option<f32>, y: Option<f32>) -> bool {
    app.left_mouse_down = false;
    app.lifecycle.session.enter(|| {
        let moved = match (x, y) {
            (Some(px), Some(py)) if px.is_finite() && py.is_finite() => {
                app.tree.dispatch_pointer_move(px, py)
            }
            _ => false,
        };
        let released = app.tree.dispatch_pointer_up();
        moved || released
    })
}

fn handle_pointer_button(
    app: &mut CoreApp,
    pos: (f32, f32),
    button: PointerButton,
    pressed: bool,
    mods: krui_ui_types::Mods,
    now: krui_ui_types::Timestamp,
) -> bool {
    if !pos.0.is_finite() || !pos.1.is_finite() {
        return false;
    }
    if button == PointerButton::Primary {
        app.left_mouse_down = pressed;
    }
    let ts_ms = now.as_micros() / 1_000;
    app.lifecycle.session.enter(|| {
        let handled = app
            .tree
            .dispatch_pointer_button(pos, button, pressed, mods, ts_ms);
        if button == PointerButton::Primary && !pressed {
            app.tree.end_pointer_drag();
        }
        handled
    })
}

fn handle_touch(
    app: &mut CoreApp,
    id: u64,
    phase: krui_ui_types::TouchPhaseKind,
    pos: (f32, f32),
    dt_secs: f32,
) -> bool {
    let dt = if dt_secs.is_finite() && dt_secs >= 0.0 {
        dt_secs
    } else {
        0.0
    };
    app.lifecycle
        .session
        .enter(|| app.tree.dispatch_touch(&mut app.clock, id, phase, pos, dt))
}

fn handle_window_focus(app: &mut CoreApp, focused: bool) -> bool {
    if !focused {
        app.left_mouse_down = false;
        app.lifecycle.session.enter(|| {
            let lost = app.tree.dispatch_window_focus_lost();
            let caret = app.tree.set_caret_visible(false);
            lost || caret
        })
    } else {
        app.lifecycle
            .session
            .enter(|| app.tree.set_caret_visible(true))
    }
}

fn dispatch_ime_command(app: &mut CoreApp, cmd: HostImeCommand) -> bool {
    let tree = &mut app.tree;
    app.lifecycle.session.enter(|| match cmd {
        HostImeCommand::Event(ev) => tree.dispatch_ime_event(ev),
        HostImeCommand::SetComposingUtf16 {
            text,
            new_cursor_pos,
        } => apply_set_composing_utf16(tree, &text, new_cursor_pos),
        HostImeCommand::CommitUtf16 {
            text,
            new_cursor_pos,
        } => apply_commit_utf16(tree, &text, new_cursor_pos),
        HostImeCommand::DeleteSurroundingUtf16 {
            before_u16,
            after_u16,
        } => {
            if tree.has_active_ime_preedit() {
                let _ = tree.ime_finish_composing();
            }
            let Some(state) = tree.focused_editing_state() else {
                return false;
            };
            let (before_bytes, after_bytes) =
                compute_utf8_delete_surrounding(&state, before_u16, after_u16);
            tree.dispatch_ime_event(ImeEvent::DeleteSurrounding {
                before_bytes,
                after_bytes,
            })
        }
        HostImeCommand::SetSelectionUtf16 { start_u16, end_u16 } => {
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
            tree.dispatch_ime_event(ImeEvent::SetSelection(range))
        }
        HostImeCommand::FinishComposing => tree.dispatch_ime_event(ImeEvent::FinishComposing),
        HostImeCommand::EditorAction(kind) => tree.dispatch_ime_event(ImeEvent::EditorAction(kind)),
    })
}

fn apply_set_composing_utf16(tree: &mut crate::ViewTree, text: &str, new_cursor_pos: i32) -> bool {
    let before_key = tree.ime_commit_target_state().map(|(k, _)| k);
    let cursor = composing_cursor_bytes(text, new_cursor_pos);
    let ok = tree.dispatch_ime_event(ImeEvent::SetComposing {
        text: text.to_string(),
        cursor,
    });
    if ok && (new_cursor_pos <= 0 || new_cursor_pos > 1) {
        if before_key.is_some() && tree.focused_ime_node_key() != before_key {
            return ok;
        }
        if let Some(after) = tree.focused_editing_state() {
            if let Some(comp_range) = after.composing.clone() {
                let pos =
                    resolve_relative_utf16_cursor(&after.text, comp_range.clone(), new_cursor_pos);
                if pos < comp_range.start || pos > comp_range.end {
                    let _ = tree.ime_finish_composing();
                    let _ = tree.dispatch_ime_event(ImeEvent::SetSelection(pos..pos));
                }
            }
        }
    }
    ok
}

fn apply_commit_utf16(tree: &mut crate::ViewTree, text: &str, new_cursor_pos: i32) -> bool {
    let before = tree.ime_commit_target_state();
    let ok = tree.dispatch_ime_event(ImeEvent::Commit(text.to_string()));
    if ok && new_cursor_pos != 1 {
        if let Some((commit_key, prev)) = before {
            let start_u8 = prev
                .composing
                .as_ref()
                .map_or(prev.selection.start, |r| r.start);
            let end_u8 = start_u8.saturating_add(text.len());
            if tree.focused_ime_node_key() != Some(commit_key) {
                return ok;
            }
            if let Some(after) = tree.focused_editing_state() {
                let clamped_end = after.text.floor_char_boundary(end_u8.min(after.text.len()));
                let clamped_start = after.text.floor_char_boundary(start_u8.min(clamped_end));
                let pos = resolve_relative_utf16_cursor(
                    &after.text,
                    clamped_start..clamped_end,
                    new_cursor_pos,
                );
                let _ = tree.dispatch_ime_event(ImeEvent::SetSelection(pos..pos));
            }
        }
    }
    ok
}

fn apply_key_action(
    tree: &mut crate::ViewTree,
    clipboard: &mut ClipboardRequest,
    action: KeyAction,
) -> bool {
    match action {
        KeyAction::None => false,
        KeyAction::ClearFocus => tree.clear_focus(),
        KeyAction::FocusTab { shift } => tree.dispatch_key_tab(shift).is_some(),
        KeyAction::Backspace => tree.dispatch_backspace(),
        KeyAction::Delete => tree.dispatch_delete(),
        KeyAction::DeleteWordBackward => tree.dispatch_delete_word_backward(),
        KeyAction::DeleteWordForward => tree.dispatch_delete_word_forward(),
        KeyAction::CursorLeft => tree.dispatch_cursor_left(),
        KeyAction::CursorRight => tree.dispatch_cursor_right(),
        KeyAction::CursorUp => tree.dispatch_cursor_up(),
        KeyAction::CursorDown => tree.dispatch_cursor_down(),
        KeyAction::CursorHome => tree.dispatch_cursor_home(),
        KeyAction::CursorEnd => tree.dispatch_cursor_end(),
        KeyAction::SelectLeft => tree.dispatch_select_left(),
        KeyAction::SelectRight => tree.dispatch_select_right(),
        KeyAction::SelectUp => tree.dispatch_select_up(),
        KeyAction::SelectDown => tree.dispatch_select_down(),
        KeyAction::SelectHome => tree.dispatch_select_home(),
        KeyAction::SelectEnd => tree.dispatch_select_end(),
        KeyAction::WordLeft => tree.dispatch_word_left(),
        KeyAction::WordRight => tree.dispatch_word_right(),
        KeyAction::SelectWordLeft => tree.dispatch_select_word_left(),
        KeyAction::SelectWordRight => tree.dispatch_select_word_right(),
        KeyAction::Enter => tree.dispatch_key_enter(),
        KeyAction::Space => tree.dispatch_key_space(),
        KeyAction::InsertText(txt) => tree.dispatch_text_input(&txt),
        KeyAction::SelectAll => tree.select_all(),
        KeyAction::Copy => tree.selected_text().is_some_and(|txt| {
            *clipboard = ClipboardRequest::Write(txt);
            true
        }),
        KeyAction::Cut => tree.cut_selected_text().is_some_and(|txt| {
            *clipboard = ClipboardRequest::Write(txt);
            true
        }),
        KeyAction::Paste => {
            *clipboard = ClipboardRequest::Read;
            true
        }
        KeyAction::Undo => tree.dispatch_undo(),
        KeyAction::Redo => tree.dispatch_redo(),
        KeyAction::PageUp => tree.dispatch_page_up(),
        KeyAction::PageDown => tree.dispatch_page_down(),
        KeyAction::ScrollUp => tree.dispatch_scroll_up(),
        KeyAction::ScrollDown => tree.dispatch_scroll_down(),
    }
}
