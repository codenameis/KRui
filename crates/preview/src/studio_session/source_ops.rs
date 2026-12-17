//! Source-file IO, diagnostic banner builders, and cursor component isolation helpers for `StudioSession`.

use crate::design_context::{component_at_line, has_only_component_declarations, DesignContext};
use crate::reload_studio_document_unchecked;
use crate::studio_artboard::DiagnosticBannerState;
use crate::studio_shell::StudioReloadKind;
use crate::style_patch::apply_studio_style_patch_in_place;
use crate::synthetic_registry::compile_studio_krui_with_context;
use krui_compiler::{CompiledDocument, VirtualBufferMap};
use krui_core::{RegistryRef, ViewTree};
use std::path::Path;

pub(super) fn read_target_with_virtual(
    path: &Path,
    vbufs: Option<&VirtualBufferMap>,
) -> std::io::Result<String> {
    if let Some(map) = vbufs {
        let target_str = path.to_string_lossy();
        for (k, v) in map {
            let key_str = k.to_string_lossy();
            if krui_compiler::source_paths_match(Some(key_str.as_ref()), Some(target_str.as_ref()))
            {
                return Ok(v.clone());
            }
        }
    }
    std::fs::read_to_string(path)
}

pub(super) fn file_read_diagnostic(path: &Path, err: &std::io::Error) -> DiagnosticBannerState {
    DiagnosticBannerState {
        file: path.to_string_lossy().into_owned(),
        line: 1,
        column: 1,
        message: format!("Failed to read `{}`: {err}", path.display()),
        recovery_active: false,
    }
}

pub(super) fn compile_studio_or_banner(
    path: Option<&Path>,
    source: &str,
    vbufs: Option<&VirtualBufferMap>,
    isolate: Option<&str>,
) -> Result<(CompiledDocument, DesignContext), DiagnosticBannerState> {
    compile_studio_krui_with_context(path, source, vbufs, isolate)
        .map_err(|err| DiagnosticBannerState::from_compile_error(&err, path))
}

pub(super) fn resolve_cursor_component_isolation(
    source_path: Option<&Path>,
    file: Option<&str>,
    line: u32,
    (last_source, component_count, manual_isolate, current_isolated): (
        &str,
        usize,
        bool,
        Option<&str>,
    ),
) -> Option<Option<String>> {
    let same_target = match (source_path, file) {
        (Some(watched), Some(f)) => {
            let w_str = watched.to_string_lossy();
            krui_compiler::source_paths_match(Some(w_str.as_ref()), Some(f))
        }
        (_, None) | (None, Some(_)) => true,
    };
    if !(same_target
        && !manual_isolate
        && component_count > 1
        && has_only_component_declarations(last_source))
    {
        return None;
    }
    let desired = component_at_line(last_source, line);
    (desired.as_deref() != current_isolated).then_some(desired)
}

pub(super) fn try_fast_patch_or_remount_tree(
    tree: &mut ViewTree,
    last_doc: Option<&CompiledDocument>,
    doc: &CompiledDocument,
    registry: &RegistryRef,
    source_path: Option<&Path>,
    style_patch_count: &mut u64,
) -> Result<StudioReloadKind, DiagnosticBannerState> {
    if let Some(prev) = last_doc {
        match apply_studio_style_patch_in_place(tree, prev, doc, registry) {
            Ok(Some(_)) => {
                *style_patch_count += 1;
                return Ok(StudioReloadKind::CssFastPatch);
            }
            Ok(None) => {}
            Err(err) => {
                return Err(DiagnosticBannerState::from_compile_error(&err, source_path));
            }
        }
    }
    reload_studio_document_unchecked(tree, doc, registry.clone())
        .map_err(|err| DiagnosticBannerState::from_compile_error(&err, source_path))?;
    Ok(StudioReloadKind::FullRemount)
}
