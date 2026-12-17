//! Platform-neutral IME state machine, text editing, cursor navigation, and grapheme segmentation.

pub(crate) mod cursor_nav;
pub(crate) mod grapheme;
pub(crate) use krui_ui_types::hangul_automaton;
pub(crate) mod ime_actions;
pub(crate) mod ime_host;
pub(crate) mod text_edit;
pub(crate) mod text_selection_granularity;
