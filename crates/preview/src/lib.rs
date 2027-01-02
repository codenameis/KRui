//! # `krui-preview`
//!
//! Standalone `.htmlx` + sibling `.css` + `.rs` live preview studio engine powering `krui serve --panel`.
//! Uses the shared `krui-htmlx-parser` AST and `krui-css-engine::css_scope` so preview rendering
//! matches compile-time `#[derive(Widget)]` / `#[derive(View)]` output without compiling the host app.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

mod component_contract;
mod device_frame;
mod eval_state;
mod frame_rle;
mod language_intel;
mod mounter;
mod overlay;
mod panel_wire;
mod studio_artboard;
mod studio_inspector;
mod studio_session;
mod studio_source_sync;
mod studio_workbench;
mod workspace_index;

pub use component_contract::{ComponentContract, EmitContract, PropContract, PropValueKind};
pub use device_frame::{
    BackdropCache, CanvasBackground, CheckerPalette, DeviceFramePreset, PreviewOverlayFlags,
    PreviewOverlayKind, PreviewThemeChoice,
};
pub use eval_state::{PreviewStateStore, PreviewValue, StudioFieldSnapshot};
pub use frame_rle::{
    FRAME_RLE_MAGIC, KRFR_PAYLOAD_OFFSET, decode_rle_rgba_frame, encode_rle_rgba_frame,
};
pub use language_intel::{
    IntelCodeAction, IntelCompletion, IntelCompletionKind, IntelDefinition, IntelDiagnostic,
    IntelHover, IntelPosition, IntelSeverity, IntelSpan, IntelTextEdit, WorkspaceIntelCache,
    analyze_document, build_component_scaffold_snippet, code_actions_at, complete_at,
    definition_at, hover_at, list_widget_catalog,
};
pub use mounter::preview_stage_base_css;
pub use panel_wire::{PanelFrameState, PreviewDiagnostic, StudioCommand, panel_key_to_key_info};
pub use studio_artboard::{
    ArtboardPreset, ArtboardViewport, DiagnosticBannerState, clamp_studio_render_scale,
};
pub use studio_inspector::{
    BoxModelGeometry, SelectedNodeDetail, StudioInspectorState, StudioSnapshot, VisualTreeRow,
};
pub use studio_session::{ReloadOutcome, StudioImeState, StudioSession};
pub use studio_workbench::{
    ContextShellKind, HostCallerInfo, MatrixThemeSplit, WorkbenchMode, WorkbenchSnapshot,
};
pub use workspace_index::{
    VirtualBufferMap, find_workspace_root, normalize_path_key, read_with_virtual,
};
