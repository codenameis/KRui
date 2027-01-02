//! Wire state models, Studio commands, and key translation between IDE panels and `StudioSession`.

use crate::device_frame::PreviewOverlayFlags;
use krui_ui_types::{KeyInfo, Mods};

/// Frame metadata streamed to the VS Code webview (`stateSync`).
#[derive(Clone, Debug, PartialEq)]
pub struct PanelFrameState {
    pub seq: u32,
    pub width: u16,
    pub height: u16,
    pub backend_name: String,
    pub theme_code: String,
    pub device_frame_code: Option<String>,
    pub overlays: PreviewOverlayFlags,
    pub node_count: usize,
    pub relayout_passes: u64,
    pub reload_count: u64,
    pub frame_us: u128,
    pub cursor_kind: String,
    pub ime_focused: bool,
    pub is_password: bool,
    pub caret_rect: Option<(f32, f32, f32, f32)>,
}

/// Non-fatal `.htmlx` / `.css` preview diagnostic reported to the IDE banner and Problems panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewDiagnostic {
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

/// Commands accepted over `OP_CMD_STUDIO_JSON` (`0x12`).
#[derive(Clone, Debug, PartialEq)]
pub enum StudioCommand {
    SetPreset {
        slug: String,
    },
    SetCustomSize {
        width: u32,
        height: u32,
    },
    SetRenderScale {
        scale: f32,
    },
    SetTheme {
        slug: String,
    },
    SetPickMode {
        enabled: bool,
    },
    PickAt {
        x: f32,
        y: f32,
    },
    HoverAt {
        x: f32,
        y: f32,
    },
    SelectNode {
        path_key: String,
    },
    SelectAtSource {
        file: String,
        line: u32,
        column: u32,
    },
    MutateField {
        path: String,
        kind: String,
        value: String,
    },
    PushListItem {
        path: String,
    },
    PopListItem {
        path: String,
    },
    InvokeAction {
        path: String,
    },
    SetWorkbenchMode {
        mode: String,
    },
    SetContainerWidth {
        width: Option<u32>,
    },
    SetMatrixThemeSplit {
        enabled: bool,
    },
    ResetState,
    SetHostPreview {
        file: Option<String>,
    },
    RequestSync,
}

/// Converts browser `KeyboardEvent.key` + modifier bits into `(KeyInfo, Mods)` for `krui-core`.
#[must_use]
pub fn panel_key_to_key_info(key: &str, mod_bits: u8) -> (KeyInfo, Mods) {
    let shift = (mod_bits & 1) != 0;
    let ctrl = (mod_bits & 2) != 0;
    let alt = (mod_bits & 4) != 0;
    let mods = Mods::NONE.with_shift(shift).with_ctrl(ctrl).with_alt(alt);
    let info = match key {
        "Escape" => KeyInfo::Escape,
        "Tab" => KeyInfo::Tab,
        "Backspace" => KeyInfo::Backspace,
        "Delete" => KeyInfo::Delete,
        "Enter" => KeyInfo::Enter,
        " " | "Spacebar" => KeyInfo::Space,
        "ArrowLeft" => KeyInfo::ArrowLeft,
        "ArrowRight" => KeyInfo::ArrowRight,
        "ArrowUp" => KeyInfo::ArrowUp,
        "ArrowDown" => KeyInfo::ArrowDown,
        "Home" => KeyInfo::Home,
        "End" => KeyInfo::End,
        "PageUp" => KeyInfo::PageUp,
        "PageDown" => KeyInfo::PageDown,
        other if other.chars().count() == 1 => KeyInfo::Character {
            logical: other.to_string(),
            text: Some(other.to_string()),
        },
        other => KeyInfo::Other(other.to_string()),
    };
    (info, mods)
}
