//! # `krui-preview`
//!
//! Runtime `CompiledDocument` IR interpreter, `TemplateExpr` evaluator, structural-path state
//! preservation, and live `.krui`/`.css` file watcher (`preview` feature only).
//!
//! Shares the exact same `CompiledDocument` IR as `krui-macros` so preview rendering and
//! release macro codegen produce identical `ViewTree` nodes and `PaintScene` primitives.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

/// Automatic host-shell and UI-kit design context inheritance for standalone `.krui` previews.
pub mod design_context;
/// Device bezel frame wrapper for interactive mobile/tablet preview viewports.
pub mod device_frame;
/// Runtime expression evaluator and `<for>` scope registry for compiled `.krui` templates.
pub mod eval;
/// Run-length encoded framebuffer delta serializer for preview streaming.
pub mod frame_rle;
/// Preview inspector metadata & live `Registry` introspection helpers.
pub mod inspector;
mod media_slots;
/// Interactive inspector overlay rendering inside the preview canvas.
pub mod overlay;
mod overlay_draw;
/// VS Code preview panel JSON/binary protocol helpers.
pub mod panel_wire;
/// Preflight source validation before compiling live preview documents.
pub mod preflight;
mod preflight_slots;
/// Hot-reload TCP frame codecs and client/server message definitions.
pub mod protocol;
mod pseudo_mount;
mod select_slots;
mod slots;
mod slots_events;
/// Artboard viewport presets, drag resize, zoom/pan, and diagnostic banner models.
pub mod studio_artboard;
/// Canvas element picking, box-model geometry, and bidirectional inspector overlays.
pub mod studio_inspector;
/// Unified visual studio session orchestrating standalone and live-registry previews.
pub mod studio_session;
/// Bidirectional editor cursor <-> preview node resolution, secondary match outlines, and badge rendering.
pub mod studio_source_sync;
/// Stylesheet diff detection for in-place CSS hot-patching.
pub mod style_patch;

mod studio_shell;
/// Auto-synthesized `SyntheticRegistry` and standalone `<component>` compiler wrapper.
pub mod synthetic_registry;
mod synthetic_scan;
/// File-system watcher for live `.krui` and `.css` reload loops.
pub mod watcher;
mod watcher_fs;

pub use design_context::{
    build_all_components_sheet_source, component_at_line, has_only_component_declarations,
    resolve_design_context, DesignContext, ALL_COMPONENTS_ISOLATE_KEY,
};
pub use eval::{
    eval_interpolated_parts, eval_template_expr, eval_truthy, resolve_signal_from_expr,
    try_eval_bool, try_eval_template_expr, validate_template_expr, EvalError, ForItemScopeRegistry,
};
pub use frame_rle::{
    decode_rle_rgba_frame, encode_rle_rgba_frame, FRAME_RLE_MAGIC, KRFR_PAYLOAD_OFFSET,
};
pub use inspector::{
    collect_document_node_metadata, inspect_registry_actions, inspect_registry_fields,
    invoke_registry_action, mutate_registry_field, InspectorNodeMeta,
};
pub use krui_compiler::{
    compile_krui_source, compile_krui_source_from_path, compile_krui_source_from_path_with_options,
    compile_krui_source_strict, compile_krui_source_with_options,
    compile_krui_source_with_virtual_buffers, decode_compiled_document, encode_compiled_document,
    encode_compiled_document_with_version, CompileError, CompileOptions, CompileWarning,
    CompileWarningKind, CompiledDirective, CompiledDocument, CompiledInputType, IrCodecError,
    UnknownComponentPolicy, VersionedIrBundle, VirtualBufferMap, IR_FORMAT_VERSION, IR_WIRE_MAGIC,
};
pub use overlay::{decorate_preview_paint_scene, PreviewTcpClient};
pub use panel_wire::{
    panel_key_to_key_info, PanelFrameState, PanelInputEvent, StudioCommand, KRUI_EMBED_PANEL_ENV,
};
pub use preflight::validate_compiled_document_against_registry;
pub use protocol::{
    encode_length_prefixed_vec, write_length_prefixed, DeviceFramePreset, FramedTcpConnection,
    InspectedNodeWire, PreviewCommand, PreviewOverlayFlags, PreviewOverlayKind, PreviewResponse,
    PreviewTcpServer, DEFAULT_PREVIEW_PORT, KRUI_DEVICE_FRAME_ENV, KRUI_SERVE_ADDR_ENV,
    PREVIEW_PROTOCOL_VERSION,
};
pub use studio_artboard::{
    clamp_studio_render_scale, ArtboardPreset, ArtboardViewport, DiagnosticBannerState,
    ResizeHandleKind, DEFAULT_STUDIO_RENDER_SCALE, MAX_STUDIO_PHYSICAL_DIM,
    MAX_STUDIO_PHYSICAL_PIXELS, MAX_STUDIO_RENDER_SCALE, MIN_STUDIO_RENDER_SCALE,
};
pub use studio_inspector::{
    draw_studio_overlays, BoxModelGeometry, ComputedStyleSummary, SelectedNodeDetail,
    StudioInspectorState, StudioOverlayPainter, VisualTreeRow,
};
pub use studio_session::{
    build_studio_snapshot, collect_field_snapshots, parse_studio_field_value, StudioFieldSnapshot,
    StudioInspectorShellRegistry, StudioReloadKind, StudioSession, StudioSnapshot,
};
pub use studio_source_sync::find_live_nodes_at_source;
pub use style_patch::{can_hot_patch_styles_only, try_hot_patch_compiled_styles_in_place};
pub use synthetic_registry::{
    compile_studio_krui_source, compile_studio_krui_with_context, list_declared_components,
    SyntheticFieldKind, SyntheticRegistry,
};
pub use watcher::{format_structural_key, resolve_krui_path, DevFileWatcher};
pub use watcher_fs::{read_bytes_with_atomic_retry, read_text_with_atomic_retry};

use krui_compiler::{CompiledNode, CompiledNodeKind, HtmlTag};
use krui_core::{NodeId, PreviewSavedNodes, RegistryRef, ScopeRegistry, ViewTree};
use krui_style::Color;
use pseudo_mount::{mount_for_node, mount_if_node};
use slots::{bind_event_slots, bind_paint_and_layout_slots, bind_text_and_class_slots};
use std::cell::RefCell;
use std::rc::Rc;

/// Structural identity of a mounted node across live preview reloads:
/// `(parent_path, tag, element_id, for_key, sibling_index)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StructuralPathKey<'a> {
    /// Structural path of the parent element/branch (`"root"` at the top level).
    pub parent_path: &'a str,
    /// HTML tag name (`"div"`, `"input"`, `"button"`, `"#if"`, `"#for"`).
    pub tag: &'a str,
    /// Optional HTML `id="..."` attribute.
    pub element_id: Option<&'a str>,
    /// Optional `<for key={...}>` item key when inside a keyed loop.
    pub for_key: Option<&'a str>,
    /// 0-based index among siblings under the same parent/branch.
    pub sibling_index: usize,
}

impl<'a> StructuralPathKey<'a> {
    /// Formats this structural identity into a canonical path string.
    pub fn to_path_string(&self) -> String {
        let mut out = String::with_capacity(self.parent_path.len() + 24);
        out.push_str(self.parent_path);
        out.push('/');
        if let Some(fk) = self.for_key {
            out.push_str("for[");
            out.push_str(fk);
            out.push_str("]/");
        }
        out.push_str(&self.sibling_index.to_string());
        out.push(':');
        out.push_str(self.tag);
        if let Some(id) = self.element_id {
            out.push('#');
            out.push_str(id);
        }
        out
    }
}

/// Patches a node's text literal in-place during a dev preview session.
pub fn hot_patch_text_literal(tree: &mut ViewTree, node_id: NodeId, new_literal: &str) {
    if !cfg!(debug_assertions) {
        return;
    }
    tree.set_static_text(node_id, new_literal);
}

/// Patches a node's background color in-place during a dev preview session.
pub fn hot_patch_background_color(tree: &mut ViewTree, node_id: NodeId, new_color: Color) {
    if !cfg!(debug_assertions) {
        return;
    }
    let css = format!(
        "background-color: rgba({}, {}, {}, {:.6});",
        new_color.r,
        new_color.g,
        new_color.b,
        new_color.a as f32 / 255.0
    );
    tree.set_inline_style(node_id, &css);
}

/// Mounts a `CompiledDocument` IR onto `tree` with an empty `ScopeRegistry`.
pub fn mount_compiled_document(tree: &mut ViewTree, doc: &CompiledDocument) -> Vec<NodeId> {
    mount_compiled_document_with_registry(tree, doc, Rc::new(ScopeRegistry::new()))
}

/// Mounts a `CompiledDocument` IR onto `tree`, evaluating all `{...}` template expressions,
/// `<if>`/`<else-if>`/`<else>` branches, and `<for each={item in list} key={item.id}>` loops
/// against `registry` inside `tree`'s `root_scope`.
pub fn mount_compiled_document_with_registry(
    tree: &mut ViewTree,
    doc: &CompiledDocument,
    registry: RegistryRef,
) -> Vec<NodeId> {
    tree.set_preview_registry(registry.clone());
    let base_dir = doc.source_path.as_deref().and_then(|p| p.parent());
    media_slots::with_preview_doc_base_dir(base_dir, || {
        tree.run_in_root_scope(|tree| {
            style_patch::apply_document_styles(tree, doc, false);
            tree.begin_mount_batch();
            let mut roots = Vec::with_capacity(doc.roots.len());
            for (idx, root) in doc.roots.iter().enumerate() {
                roots.push(mount_node_with_ctx(
                    tree, None, root, &registry, "root", None, idx, None,
                ));
            }
            tree.end_mount_batch();
            roots
        })
    })
}

/// Atomically validates all bindings and branches in `doc` against `registry`, and **only if
/// validation succeeds** tears down the previous `ViewTree` scope and remounts `doc` while
/// preserving interactive `<input>` state (`text`, caret, selection, IME, focus) and scroll offsets
/// by [`StructuralPathKey`].
///
/// If validation fails, returns `Err(CompileError)` with the previous `ViewTree`, `root_scope`,
/// and reactive `Effect`s completely untouched.
pub(crate) fn reload_studio_document_unchecked(
    tree: &mut ViewTree,
    doc: &CompiledDocument,
    registry: RegistryRef,
) -> Result<usize, CompileError> {
    validate_compiled_document_against_registry(doc, registry.as_ref())?;
    Ok(reload_compiled_document_unchecked(tree, doc, registry))
}

pub fn try_reload_compiled_document_with_registry(
    tree: &mut ViewTree,
    doc: &CompiledDocument,
    registry: RegistryRef,
) -> Result<usize, CompileError> {
    if !cfg!(debug_assertions) {
        return Ok(tree.node_count());
    }
    reload_studio_document_unchecked(tree, doc, registry)
}

/// Reloads a `CompiledDocument` IR into `tree`, disposing the old page `Scope` and all previous
/// `Effect`s while preserving interactive `<input>` state (`text`, caret, selection, IME, focus)
/// and scroll offsets by [`StructuralPathKey`].
///
/// If `doc` fails preflight validation against `registry`, leaves `tree` untouched and returns
/// the existing `tree.node_count()`.
pub fn reload_compiled_document_with_registry(
    tree: &mut ViewTree,
    doc: &CompiledDocument,
    registry: RegistryRef,
) -> usize {
    match try_reload_compiled_document_with_registry(tree, doc, registry) {
        Ok(count) => count,
        Err(_) => tree.node_count(),
    }
}

fn reload_compiled_document_unchecked(
    tree: &mut ViewTree,
    doc: &CompiledDocument,
    registry: RegistryRef,
) -> usize {
    tree.set_preview_registry(registry.clone());
    let saved_rc = Rc::new(RefCell::new(tree.take_nodes_for_preview_remount()));
    let base_dir = doc.source_path.as_deref().and_then(|p| p.parent());
    media_slots::with_preview_doc_base_dir(base_dir, || {
        tree.run_in_root_scope(|tree| {
            style_patch::apply_document_styles(tree, doc, true);
            tree.begin_mount_batch();
            for (idx, root) in doc.roots.iter().enumerate() {
                mount_node_with_ctx(
                    tree,
                    None,
                    root,
                    &registry,
                    "root",
                    None,
                    idx,
                    Some(&saved_rc),
                );
            }
            tree.end_mount_batch();
        });
    });
    tree.node_count()
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
pub(crate) fn mount_node_with_ctx(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    node: &CompiledNode,
    registry: &RegistryRef,
    parent_path: &str,
    for_key: Option<&str>,
    sibling_index: usize,
    saved: Option<&Rc<RefCell<PreviewSavedNodes>>>,
) -> NodeId {
    match &node.kind {
        CompiledNodeKind::If(cif) => {
            let path = StructuralPathKey {
                parent_path,
                tag: "#if",
                element_id: None,
                for_key,
                sibling_index,
            }
            .to_path_string();
            mount_if_node(tree, parent, cif, registry, &path, saved)
        }
        CompiledNodeKind::For(cfor) => {
            let path = StructuralPathKey {
                parent_path,
                tag: "#for",
                element_id: None,
                for_key,
                sibling_index,
            }
            .to_path_string();
            mount_for_node(tree, parent, cfor, registry, &path, saved)
        }
        CompiledNodeKind::ComponentCall(call) => pseudo_mount::mount_component_call_node(
            tree,
            parent,
            node,
            call,
            registry,
            parent_path,
            for_key,
            sibling_index,
            saved,
        ),
        CompiledNodeKind::Element => pseudo_mount::mount_element_node(
            tree,
            parent,
            node,
            registry,
            parent_path,
            for_key,
            sibling_index,
            saved,
        ),
    }
}

#[cfg_attr(debug_assertions, inline(never))]
#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
pub(crate) fn spawn_and_bind_element_node(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    node: &CompiledNode,
    registry: &RegistryRef,
    parent_path: &str,
    for_key: Option<&str>,
    sibling_index: usize,
    saved: Option<&Rc<RefCell<PreviewSavedNodes>>>,
) -> (NodeId, String) {
    let tag_str = node.tag.as_str();
    let path_str = StructuralPathKey {
        parent_path,
        tag: tag_str,
        element_id: node.id.as_deref(),
        for_key,
        sibling_index,
    }
    .to_path_string();

    let node_id = tree.create_element_node(
        parent,
        tag_str,
        node.id.clone(),
        node.aria_label.clone(),
        node.tag == HtmlTag::Button,
        node.tag == HtmlTag::Input,
        node.tag == HtmlTag::Canvas,
        node.is_secret_input,
    );
    tree.set_node_preview_path_key(node_id, path_str.clone());
    tree.set_node_source_span_full(
        node_id,
        node.source_file.as_deref(),
        node.source_line,
        node.source_column,
        node.end_line,
        node.end_column,
    );
    bind_text_and_class_slots(tree, node_id, node, registry);
    bind_paint_and_layout_slots(tree, node_id, node, registry);
    bind_event_slots(tree, node_id, node, registry);
    pseudo_mount::bind_custom_tag_and_attrs(tree, node_id, node, registry);
    if let Some(saved_node) = saved.and_then(|s| s.borrow_mut().take(node.id.as_deref(), &path_str))
    {
        tree.restore_saved_preview_node(node_id, saved_node);
    }
    (node_id, path_str)
}
