//! Pure, platform-agnostic key router (`route_key`, `KeyInfo`, `Mods`, `FocusState`, `KeyAction`)
//! and unified `<input>` caret rectangle geometry (`caret_rect`).

pub(crate) use krui_ui_types::{
    FocusState, ImeFocusMode, KeyAction, KeyInfo, KeydownOutcome, Mods, scope_prevent_default_key,
};

/// Pure, platform-agnostic key router that maps `(event, mods, state)` to a [`KeyAction`].
///
/// Enforces KRui's keyboard invariants:
/// - While `state.has_ime_preedit` is `true`, keys are owned by the OS IME (`KeyAction::None`).
/// - `AltGr` (`Ctrl + Alt`) is treated as character input rather than a `Ctrl` shortcut.
/// - `Escape` only clears focus/selection (`KeyAction::ClearFocus`) and **never** exits the app.
/// - Number keys `1..=4` outside inputs do **not** implicitly switch themes in the framework.
/// - When `state.is_ime_enabled` is `true`, character insertion waits for `Ime::Commit` (ignoring `KeyEvent.text`),
///   except for `AltGr` character combinations which bypass IME on Windows.
pub fn route_key(event: &KeyInfo, mods: Mods, state: &FocusState) -> KeyAction {
    route_key_with_repeat(event, mods, state, false)
}

/// Pure, platform-agnostic key router that maps `(event, mods, state, repeat)` to a [`KeyAction`].
///
/// Suppresses repeated `Enter` and non-input `Space` activations (`repeat == true`) so holding
/// `Space` or `Enter` on a `<button>` activates its command only once.
pub fn route_key_with_repeat(
    event: &KeyInfo,
    mods: Mods,
    state: &FocusState,
    repeat: bool,
) -> KeyAction {
    if state.ime.has_preedit() {
        return KeyAction::None;
    }
    if mods.is_shortcut_ctrl() {
        return route_ctrl_shortcut(event, mods, state);
    }
    match event {
        KeyInfo::Escape => KeyAction::ClearFocus,
        KeyInfo::Tab => KeyAction::FocusTab {
            shift: mods.shift(),
        },
        KeyInfo::Backspace if state.is_input_focused => KeyAction::Backspace,
        KeyInfo::Delete if state.is_input_focused => KeyAction::Delete,
        KeyInfo::ArrowLeft
        | KeyInfo::ArrowRight
        | KeyInfo::ArrowUp
        | KeyInfo::ArrowDown
        | KeyInfo::Home
        | KeyInfo::End
            if state.is_input_focused =>
        {
            route_input_navigation_key(event, mods.shift())
        }
        KeyInfo::PageUp => KeyAction::PageUp,
        KeyInfo::PageDown => KeyAction::PageDown,
        KeyInfo::ArrowUp if !state.is_input_focused && !mods.alt() => KeyAction::ScrollUp,
        KeyInfo::ArrowDown if !state.is_input_focused && !mods.alt() => KeyAction::ScrollDown,
        KeyInfo::Enter if !repeat => KeyAction::Enter,
        KeyInfo::Space
            if !(state.is_input_focused && state.ime.is_enabled())
                && !(!state.is_input_focused && repeat) =>
        {
            KeyAction::Space
        }
        KeyInfo::Character { logical, text } if state.is_input_focused => {
            if state.ime.is_enabled() && !mods.is_altgr() {
                return KeyAction::None;
            }
            let c = text.as_deref().unwrap_or(logical.as_str());
            if !c.is_empty() && !c.chars().any(|ch| ch.is_control()) {
                KeyAction::InsertText(c.to_string())
            } else {
                KeyAction::None
            }
        }
        _ => KeyAction::None,
    }
}

/// Returns the canonical key name string passed to `onkeydown` handlers for `event`.
pub fn key_name_for_keydown(event: &KeyInfo) -> String {
    match event {
        KeyInfo::Escape => "Escape".to_string(),
        KeyInfo::Tab => "Tab".to_string(),
        KeyInfo::Backspace => "Backspace".to_string(),
        KeyInfo::Delete => "Delete".to_string(),
        KeyInfo::ArrowLeft => "ArrowLeft".to_string(),
        KeyInfo::ArrowRight => "ArrowRight".to_string(),
        KeyInfo::ArrowUp => "ArrowUp".to_string(),
        KeyInfo::ArrowDown => "ArrowDown".to_string(),
        KeyInfo::Home => "Home".to_string(),
        KeyInfo::End => "End".to_string(),
        KeyInfo::PageUp => "PageUp".to_string(),
        KeyInfo::PageDown => "PageDown".to_string(),
        KeyInfo::Enter => "Enter".to_string(),
        KeyInfo::Space => " ".to_string(),
        KeyInfo::Character { logical, .. } => logical.clone(),
        KeyInfo::Other(name) => krui_ui_types::normalize_keydown_key(name).unwrap_or_default(),
    }
}

fn route_ctrl_shortcut(event: &KeyInfo, mods: Mods, state: &FocusState) -> KeyAction {
    if let KeyInfo::Character { logical, .. } = event {
        return match logical.to_ascii_lowercase().as_str() {
            "a" => KeyAction::SelectAll,
            "c" => KeyAction::Copy,
            "x" => KeyAction::Cut,
            "v" => KeyAction::Paste,
            "z" if state.is_input_focused => {
                if mods.shift() {
                    KeyAction::Redo
                } else {
                    KeyAction::Undo
                }
            }
            "y" if state.is_input_focused && !mods.shift() => KeyAction::Redo,
            _ => KeyAction::None,
        };
    }
    if !state.is_input_focused {
        return KeyAction::None;
    }
    match event {
        KeyInfo::Backspace => KeyAction::DeleteWordBackward,
        KeyInfo::Delete => KeyAction::DeleteWordForward,
        KeyInfo::ArrowLeft => {
            if mods.shift() {
                KeyAction::SelectWordLeft
            } else {
                KeyAction::WordLeft
            }
        }
        KeyInfo::ArrowRight => {
            if mods.shift() {
                KeyAction::SelectWordRight
            } else {
                KeyAction::WordRight
            }
        }
        KeyInfo::ArrowUp | KeyInfo::Home => {
            if mods.shift() {
                KeyAction::SelectHome
            } else {
                KeyAction::CursorHome
            }
        }
        KeyInfo::ArrowDown | KeyInfo::End => {
            if mods.shift() {
                KeyAction::SelectEnd
            } else {
                KeyAction::CursorEnd
            }
        }
        _ => KeyAction::None,
    }
}

fn route_input_navigation_key(event: &KeyInfo, shift: bool) -> KeyAction {
    match (event, shift) {
        (KeyInfo::ArrowLeft, false) => KeyAction::CursorLeft,
        (KeyInfo::ArrowLeft, true) => KeyAction::SelectLeft,
        (KeyInfo::ArrowRight, false) => KeyAction::CursorRight,
        (KeyInfo::ArrowRight, true) => KeyAction::SelectRight,
        (KeyInfo::ArrowUp, false) => KeyAction::CursorUp,
        (KeyInfo::ArrowUp, true) => KeyAction::SelectUp,
        (KeyInfo::ArrowDown, false) => KeyAction::CursorDown,
        (KeyInfo::ArrowDown, true) => KeyAction::SelectDown,
        (KeyInfo::Home, false) => KeyAction::CursorHome,
        (KeyInfo::Home, true) => KeyAction::SelectHome,
        (KeyInfo::End, false) => KeyAction::CursorEnd,
        (KeyInfo::End, true) => KeyAction::SelectEnd,
        _ => KeyAction::None,
    }
}
