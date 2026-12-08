//! # `krui::preview` (`#[cfg(feature = "preview")]`)
//!
//! Re-exports the `krui-preview` runtime `CompiledDocument` interpreter, `TemplateExpr` evaluator,
//! structural-path state preservation, and `DevFileWatcher`.
//! Compiled **only** when the `preview` Cargo feature is enabled so release builds
//! contain zero symbols from `krui_compiler` or `krui_preview`.

#[cfg(debug_assertions)]
use crate::window_helpers::KruiWinitEvent;
pub use krui_preview::{
    build_all_components_sheet_source, build_studio_snapshot, collect_document_node_metadata,
    collect_field_snapshots, compile_krui_source, compile_krui_source_from_path,
    compile_krui_source_from_path_with_options, compile_krui_source_strict,
    compile_krui_source_with_options, compile_studio_krui_source, compile_studio_krui_with_context,
    component_at_line, decode_compiled_document, decode_rle_rgba_frame,
    decorate_preview_paint_scene, draw_studio_overlays, encode_compiled_document,
    encode_compiled_document_with_version, encode_rle_rgba_frame, eval_interpolated_parts,
    eval_template_expr, eval_truthy, format_structural_key, has_only_component_declarations,
    hot_patch_background_color, hot_patch_text_literal, inspect_registry_actions,
    inspect_registry_fields, invoke_registry_action, list_declared_components,
    mount_compiled_document, mount_compiled_document_with_registry, mutate_registry_field,
    parse_studio_field_value, reload_compiled_document_with_registry, resolve_design_context,
    resolve_krui_path, resolve_signal_from_expr, try_eval_bool, try_eval_template_expr,
    try_reload_compiled_document_with_registry, validate_compiled_document_against_registry,
    validate_template_expr, write_length_prefixed, ArtboardPreset, ArtboardViewport,
    BoxModelGeometry, CompileError, CompileOptions, CompileWarning, CompileWarningKind,
    CompiledDocument, ComputedStyleSummary, DesignContext, DevFileWatcher, DeviceFramePreset,
    DiagnosticBannerState, EvalError, ForItemScopeRegistry, FramedTcpConnection, InspectedNodeWire,
    InspectorNodeMeta, IrCodecError, PanelFrameState, PanelInputEvent, PreviewCommand,
    PreviewOverlayFlags, PreviewOverlayKind, PreviewResponse, PreviewTcpClient, PreviewTcpServer,
    ResizeHandleKind, SelectedNodeDetail, StructuralPathKey, StudioCommand, StudioFieldSnapshot,
    StudioInspectorShellRegistry, StudioInspectorState, StudioOverlayPainter, StudioReloadKind,
    StudioSession, StudioSnapshot, SyntheticFieldKind, SyntheticRegistry, VersionedIrBundle,
    VisualTreeRow, ALL_COMPONENTS_ISOLATE_KEY, DEFAULT_PREVIEW_PORT, FRAME_RLE_MAGIC,
    IR_FORMAT_VERSION, IR_WIRE_MAGIC, KRFR_PAYLOAD_OFFSET, KRUI_DEVICE_FRAME_ENV,
    KRUI_EMBED_PANEL_ENV, KRUI_SERVE_ADDR_ENV, PREVIEW_PROTOCOL_VERSION,
};
#[cfg(debug_assertions)]
use winit::event_loop::EventLoopProxy;

#[cfg(debug_assertions)]
pub(crate) fn init_window_hot_reloader(
    path: Option<&str>,
    proxy: &EventLoopProxy<KruiWinitEvent>,
) -> Option<DevFileWatcher> {
    let mut watcher = path.and_then(DevFileWatcher::new);
    if let Some(w) = &mut watcher {
        let proxy_for_worker = proxy.clone();
        if w.has_tcp_client() {
            w.start_tcp_wakeup_listener(move || {
                let _ = proxy_for_worker.send_event(KruiWinitEvent::WakeUi);
            });
        } else {
            w.start_background_worker(move || {
                let _ = proxy_for_worker.send_event(KruiWinitEvent::WakeUi);
            });
        }
    }
    watcher
}
