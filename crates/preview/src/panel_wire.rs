//! Embedded IDE panel input events, studio commands, and streamed framebuffer state payloads.

use crate::device_frame::PreviewOverlayFlags;
use serde::{Deserialize, Serialize};

/// Environment variable (`"1"`) set by `krui serve --panel` to run the target app headlessly and
/// stream real `krui-renderer` frames back into the IDE side panel instead of opening an OS window.
pub const KRUI_EMBED_PANEL_ENV: &str = "KRUI_EMBED_PANEL";

/// Interactive input or host control event forwarded from an embedded IDE preview panel to the live app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PanelInputEvent {
    /// Forces the running app to emit a fresh `PanelFrameState` + `KRFR` framebuffer.
    RequestRefresh,
    /// Resizes the target logical viewport (ignored for layout while a `DeviceFramePreset` is active).
    Resize { width: u16, height: u16 },
    /// Dispatches a pointer-down event in outer canvas logical coordinates.
    PointerDown {
        x: f32,
        y: f32,
        button: u8,
        shift: bool,
        ctrl: bool,
        alt: bool,
        time_ms: u64,
    },
    /// Dispatches a pointer-move (hover / drag) event in outer canvas logical coordinates.
    PointerMove { x: f32, y: f32 },
    /// Dispatches a pointer-up / drag-end event.
    PointerUp { x: f32, y: f32 },
    /// Clears pointer hover state when leaving the canvas.
    PointerLeave,
    /// Dispatches a mouse-wheel scroll delta (`delta_y > 0` = DOM scroll down).
    Wheel { x: f32, y: f32, delta_y: f32 },
    /// Dispatches a non-text key press or accelerator shortcut.
    KeyDown {
        key: String,
        shift: bool,
        ctrl: bool,
        alt: bool,
        repeat: bool,
    },
    /// Updates active OS IME preedit text in `<input>`/`<textarea>`.
    ImePreedit {
        text: String,
        cursor_start: usize,
        cursor_end: usize,
    },
    /// Commits composed or direct printable text into the focused field.
    ImeCommit { text: String },
    /// Updates pure-CSS `ColorSchemePreference` (`System`, `Light`, or `Dark`).
    SetColorScheme(krui_style::ColorSchemePreference),
}

/// Real `krui-renderer` framebuffer and engine state streamed from the live app back to `krui serve --panel`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PanelFrameState {
    /// Monotonic frame sequence number.
    pub seq: u32,
    /// Rendered physical pixel width.
    pub width: u16,
    /// Rendered physical pixel height.
    pub height: u16,
    /// Active renderer backend label (`"Wgpu"` or `"TinySkia"`).
    pub backend_name: String,
    /// Active resolved CSS color scheme slug (`"light"` or `"dark"`).
    pub theme_code: String,
    /// Active device frame slug (`"iphone-15"`, `"pixel-8"`, `"rpi-800x480"`), if any.
    pub device_frame_code: Option<String>,
    /// Active preview diagnostic overlay flags.
    pub overlays: PreviewOverlayFlags,
    /// Live element count in `ViewTree`.
    pub node_count: usize,
    /// Cumulative Taffy layout pass count.
    pub relayout_passes: u64,
    /// Cumulative live-preview reload count.
    pub reload_count: u64,
    /// Frame render duration in microseconds.
    pub frame_us: u64,
    /// Hovered pointer cursor (`"default"`, `"pointer"`, `"text"`).
    pub cursor_kind: String,
    /// Whether a text input currently accepts IME composition (`!is_password`).
    pub ime_focused: bool,
    /// Whether the currently focused input is `type="password"`.
    pub is_password: bool,
    /// Outer-canvas coordinates `(x, y, w, h)` of the focused IME caret/cursor area.
    pub caret_rect: Option<(f32, f32, f32, f32)>,
    /// Compressed `"KRFR"` RGBA8 frame payload (empty when unchanged since previous non-forced frame).
    pub krfr_bytes: Vec<u8>,
}

/// Interactive preview studio command sent from VS Code panel or test harness.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum StudioCommand {
    /// Requests an immediate `StudioSnapshot` synchronization packet.
    RequestSync,
    /// Switches artboard preset by slug (`hmi-800x480`, `hmi-1024x600`, `desktop-1280x800`, `desktop-1920x1080`).
    SetPreset { slug: String },
    /// Sets custom artboard width and height in logical CSS pixels.
    SetCustomSize { width: u32, height: u32 },
    /// Sets outer canvas zoom scale factor (`0.25..=4.0`).
    SetZoom { zoom: f32 },
    /// Sets physical rasterization scale factor (`1.0..=3.0`, bounded by pixel budget) for Hi-Res zoom.
    SetRenderScale { scale: f32 },
    /// Applies an outer canvas pan delta `(dx, dy)`.
    Pan { dx: f32, dy: f32 },
    /// Resets artboard zoom (`1.0`) and pan (`(0, 0)`).
    ResetView,
    /// Sets or clears single `<component name="...">` isolation mode.
    IsolateComponent { name: Option<String> },
    /// Enables or disables canvas element pick mode.
    SetPickMode { enabled: bool },
    /// Reports canvas pointer hover in outer coordinates.
    HoverAt { x: f32, y: f32 },
    /// Picks the node under outer canvas coordinates `(x, y)`.
    PickAt { x: f32, y: f32 },
    /// Selects or clears a node from the visual hierarchy tree by structural `path_key`.
    SelectNodePath { path_key: Option<String> },
    /// Selects the innermost live node (and repeated siblings) matching `.krui` source `(file, line, column)`.
    SelectAtSource {
        file: Option<String>,
        line: u32,
        column: u32,
    },
    /// Mutates a reactive registry field addressed by `path` (`kind`: `bool|int|float|string`).
    MutateField {
        path: String,
        kind: String,
        value: String,
    },
    /// Appends a synthesized item to a `<for>` list field.
    PushListItem { path: String },
    /// Removes the last synthesized item from a `<for>` list field.
    PopListItem { path: String },
    /// Invokes a zero-arg command or action method on the active `Registry`.
    InvokeAction { path: String },
}

/// Converts a browser DOM `KeyboardEvent.key` string into a platform-neutral [`krui_core::KeyInfo`].
#[must_use]
pub fn panel_key_to_key_info(key: &str) -> krui_core::KeyInfo {
    match key {
        "Escape" => krui_core::KeyInfo::Escape,
        "Tab" => krui_core::KeyInfo::Tab,
        "Backspace" => krui_core::KeyInfo::Backspace,
        "Delete" => krui_core::KeyInfo::Delete,
        "ArrowLeft" => krui_core::KeyInfo::ArrowLeft,
        "ArrowRight" => krui_core::KeyInfo::ArrowRight,
        "ArrowUp" => krui_core::KeyInfo::ArrowUp,
        "ArrowDown" => krui_core::KeyInfo::ArrowDown,
        "Home" => krui_core::KeyInfo::Home,
        "End" => krui_core::KeyInfo::End,
        "PageUp" => krui_core::KeyInfo::PageUp,
        "PageDown" => krui_core::KeyInfo::PageDown,
        "Enter" => krui_core::KeyInfo::Enter,
        " " | "Spacebar" => krui_core::KeyInfo::Space,
        other => single_printable_or_other(other),
    }
}

fn single_printable_or_other(key: &str) -> krui_core::KeyInfo {
    let mut chars = key.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        if !ch.is_control() {
            return krui_core::KeyInfo::Character {
                logical: key.to_string(),
                text: Some(key.to_string()),
            };
        }
    }
    krui_core::KeyInfo::Other(key.to_string())
}
