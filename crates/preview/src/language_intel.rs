//! Editor-agnostic `.htmlx` language intelligence facade shared by `krui lsp` and tests.

mod catalog;
mod completions;
mod component_assist;
mod diagnostics;
mod navigation;

pub use catalog::WorkspaceIntelCache;
pub use component_assist::build_component_scaffold as build_component_scaffold_snippet;

use crate::workspace_index::VirtualBufferMap;
use krui_htmlx_parser::SourceSpan;
use std::path::{Path, PathBuf};

/// 0-based LSP cursor position (`line`, UTF-16 `col_utf16`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntelPosition {
    pub line: u32,
    pub col_utf16: u32,
}

/// 1-based UTF-16 source span matching `krui-htmlx-parser` coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntelSpan {
    pub start_line: u32,
    pub start_col: u32,
    pub end_line: u32,
    pub end_col: u32,
}

impl IntelSpan {
    pub(crate) fn from_source_span(span: SourceSpan) -> Self {
        Self {
            start_line: span.line.max(1),
            start_col: span.column.max(1),
            end_line: span.end_line.max(span.line.max(1)),
            end_col: span.end_column.max(span.column.max(1)),
        }
    }
}

/// Diagnostic severity mapped cleanly to LSP `DiagnosticSeverity` (`1..=4`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntelSeverity {
    Error,
    Warning,
    Information,
    Hint,
}

/// Single syntax, semantic, component-contract, or CSS Warning/Hint diagnostic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntelDiagnostic {
    pub span: IntelSpan,
    pub severity: IntelSeverity,
    pub code: String,
    pub message: String,
    pub suggestion: Option<String>,
    pub replacement_span: Option<IntelSpan>,
}

/// Completion item category mapped cleanly to LSP `CompletionItemKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntelCompletionKind {
    Tag,
    Component,
    Attribute,
    Event,
    Field,
    Method,
    CssClass,
    CssVar,
    Snippet,
    Keyword,
}

/// Single context-aware `.htmlx` completion entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntelCompletion {
    pub label: String,
    pub kind: IntelCompletionKind,
    pub detail: String,
    pub documentation: Option<String>,
    pub insert_text: String,
    pub is_snippet: bool,
    pub sort_text: Option<String>,
}

/// Markdown hover card payload anchored to an optional token span.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntelHover {
    pub markdown: String,
    pub span: Option<IntelSpan>,
}

/// Go-to-Definition target location (`1`-based line and UTF-16 column).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntelDefinition {
    pub file_path: PathBuf,
    pub line: u32,
    pub column: u32,
}

/// Single replacement edit belonging to an [`IntelCodeAction`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntelTextEdit {
    pub file_path: Option<PathBuf>,
    pub span: IntelSpan,
    pub new_text: String,
}

/// Quick-fix code action offered for an `.htmlx` diagnostic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntelCodeAction {
    pub title: String,
    pub edits: Vec<IntelTextEdit>,
}

/// Analyzes an `.htmlx` buffer and returns syntax, semantic, component, and CSS diagnostics.
#[must_use]
pub fn analyze_document(
    htmlx_path: &Path,
    src: &str,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
    cache: &mut WorkspaceIntelCache,
) -> Vec<IntelDiagnostic> {
    diagnostics::analyze_document_inner(htmlx_path, src, workspace_root, vbufs, cache)
}

/// Returns context-aware completions at a 0-based LSP [`IntelPosition`].
#[must_use]
pub fn complete_at(
    htmlx_path: &Path,
    src: &str,
    pos: IntelPosition,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
    cache: &mut WorkspaceIntelCache,
) -> Vec<IntelCompletion> {
    completions::complete_at_inner(htmlx_path, src, pos, workspace_root, vbufs, cache)
}

/// Returns hover documentation at a 0-based LSP [`IntelPosition`].
#[must_use]
pub fn hover_at(
    htmlx_path: &Path,
    src: &str,
    pos: IntelPosition,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
    cache: &mut WorkspaceIntelCache,
) -> Option<IntelHover> {
    navigation::hover_at_inner(htmlx_path, src, pos, workspace_root, vbufs, cache)
}

/// Resolves the Go-to-Definition location at a 0-based LSP [`IntelPosition`].
#[must_use]
pub fn definition_at(
    htmlx_path: &Path,
    src: &str,
    pos: IntelPosition,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
    cache: &mut WorkspaceIntelCache,
) -> Option<IntelDefinition> {
    navigation::definition_at_inner(htmlx_path, src, pos, workspace_root, vbufs, cache)
}

/// Returns quick-fix code actions for diagnostics intersecting `pos.line`.
#[must_use]
pub fn code_actions_at(
    htmlx_path: &Path,
    src: &str,
    pos: IntelPosition,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
    cache: &mut WorkspaceIntelCache,
) -> Vec<IntelCodeAction> {
    navigation::code_actions_at_inner(htmlx_path, src, pos, workspace_root, vbufs, cache)
}

/// Lists all discovered custom widgets and their shared [`crate::ComponentContract`] metadata.
#[must_use]
pub fn list_widget_catalog(
    doc_path: &Path,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
    cache: &mut WorkspaceIntelCache,
) -> Vec<crate::ComponentContract> {
    cache
        .components_for(doc_path, workspace_root, vbufs)
        .values()
        .map(|entry| entry.contract.clone())
        .collect()
}
