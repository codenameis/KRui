//! Hover cards, go-to-definition resolution, and quick-fix code actions for `.htmlx`.

use super::catalog::{
    WorkspaceIntelCache, format_component_hover, format_seed_literal, load_sibling_rs,
    utf16_pos_to_byte_offset,
};
use super::diagnostics::{analyze_document_inner, opening_tag_end};
use super::{
    IntelCodeAction, IntelDefinition, IntelDiagnostic, IntelHover, IntelPosition, IntelSpan,
    IntelTextEdit,
};
use crate::workspace_index::VirtualBufferMap;
use krui_htmlx_parser::{LineIndex, find_dom_event, is_valid_custom_tag, kebab_to_snake};
use std::path::Path;

/// Computes Markdown hover information for the symbol under a 0-based UTF-16 LSP position.
pub(super) fn hover_at_inner(
    htmlx_path: &Path,
    src: &str,
    pos: IntelPosition,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
    cache: &mut WorkspaceIntelCache,
) -> Option<IntelHover> {
    let cursor = utf16_pos_to_byte_offset(src, pos.line, pos.col_utf16);
    let (word, start, end) = scan_word_at(src, cursor)?;
    let lines = LineIndex::new(src);
    let span = Some(IntelSpan::from_source_span(lines.span(start, end)));
    let (_, meta) = load_sibling_rs(htmlx_path, vbufs);

    if let Some(ev_name) = word.strip_prefix('@')
        && let Some(ev_base) = ev_name.split('.').next()
        && let Some(spec) = find_dom_event(ev_base)
    {
        return Some(IntelHover {
            markdown: format!(
                "**`@{}`** (DOM event)\n\n{}\n\n- Payload: `{:?}`\n- `.stop`: `{}` · `.prevent`: `{}`",
                spec.name, spec.summary, spec.payload, spec.allows_stop, spec.allows_prevent
            ),
            span,
        });
    }
    if let Some(md) = directive_hover_doc(word) {
        return Some(IntelHover {
            markdown: md.to_string(),
            span,
        });
    }
    let clean_tag = word.trim_start_matches('<').trim_start_matches('/');
    if is_valid_custom_tag(clean_tag)
        && let Some(entry) =
            cache.resolve_component(htmlx_path, clean_tag, workspace_root, &meta, vbufs)
    {
        return Some(IntelHover {
            markdown: format_component_hover(&entry),
            span,
        });
    }
    if let Some(ty) = meta.field_types.get(word) {
        let default_note = meta
            .scalar_defaults
            .get(word)
            .map(|d| format!("\n\nDefault: `{}`", format_seed_literal(d)))
            .unwrap_or_default();
        return Some(IntelHover {
            markdown: format!("```rust\n{word}: {ty}\n```{default_note}"),
            span,
        });
    }
    if meta.actions.iter().any(|a| a == word) {
        let param = meta
            .symbols
            .action_params
            .get(word)
            .and_then(Option::as_deref)
            .map_or_else(
                || "&mut self".to_string(),
                |t| format!("&mut self, arg: {t}"),
            );
        return Some(IntelHover {
            markdown: format!("```rust\nfn {word}({param})\n```"),
            span,
        });
    }
    None
}

/// Resolves Go-to-Definition targets for custom tags, child props/emits, handlers, and fields.
pub(super) fn definition_at_inner(
    htmlx_path: &Path,
    src: &str,
    pos: IntelPosition,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
    cache: &mut WorkspaceIntelCache,
) -> Option<IntelDefinition> {
    let cursor = utf16_pos_to_byte_offset(src, pos.line, pos.col_utf16);
    let (word, start, _) = scan_word_at(src, cursor)?;
    let (rs_path, meta) = load_sibling_rs(htmlx_path, vbufs);

    let clean_tag = word.trim_start_matches('<').trim_start_matches('/');
    if is_valid_custom_tag(clean_tag)
        && src
            .get(start.saturating_sub(2)..=start)
            .is_some_and(|p| p.contains('<'))
        && let Some(entry) =
            cache.resolve_component(htmlx_path, clean_tag, workspace_root, &meta, vbufs)
    {
        return Some(IntelDefinition {
            file_path: entry.htmlx_path,
            line: 1,
            column: 1,
        });
    }
    if let Some(prop_or_emit) = word.strip_prefix(':').or_else(|| word.strip_prefix('@'))
        && let Some((tag, _)) = find_enclosing_open_tag(src, cursor)
        && is_valid_custom_tag(&tag)
        && let Some(entry) = cache.resolve_component(htmlx_path, &tag, workspace_root, &meta, vbufs)
        && let Some(child_rs) = entry.rs_path
    {
        let snake = kebab_to_snake(prop_or_emit);
        if let Some(&line) = entry.meta.symbols.field_lines.get(&snake) {
            return Some(IntelDefinition {
                file_path: child_rs,
                line,
                column: 1,
            });
        }
    }
    let rs = rs_path?;
    if let Some(&line) = meta.symbols.action_lines.get(word) {
        return Some(IntelDefinition {
            file_path: rs,
            line,
            column: 1,
        });
    }
    if let Some(&line) = meta.symbols.field_lines.get(word) {
        return Some(IntelDefinition {
            file_path: rs,
            line,
            column: 1,
        });
    }
    None
}

/// Computes quick-fix code actions for diagnostics intersecting `pos.line`.
pub(super) fn code_actions_at_inner(
    htmlx_path: &Path,
    src: &str,
    pos: IntelPosition,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
    cache: &mut WorkspaceIntelCache,
) -> Vec<IntelCodeAction> {
    let diags = analyze_document_inner(htmlx_path, src, workspace_root, vbufs, cache);
    let cursor_line_1 = pos.line.saturating_add(1);
    let lines = LineIndex::new(src);
    let mut actions = Vec::new();
    for diag in diags {
        if cursor_line_1 < diag.span.start_line || cursor_line_1 > diag.span.end_line {
            continue;
        }
        push_quick_fix_for_diag(src, &lines, &diag, &mut actions);
    }
    actions
}

fn push_quick_fix_for_diag(
    src: &str,
    lines: &LineIndex<'_>,
    diag: &IntelDiagnostic,
    out: &mut Vec<IntelCodeAction>,
) {
    if diag.code == "missing-each-key" {
        if let Some((insert_span, item_var)) = find_missing_each_key_edit(src, lines, diag.span) {
            out.push(IntelCodeAction {
                title: format!("Add `key=\"{item_var}.id\"` to `<template each>`"),
                edits: vec![IntelTextEdit {
                    span: insert_span,
                    new_text: format!(" key=\"{item_var}.id\""),
                }],
            });
        }
        return;
    }
    if let (Some(sug), Some(rep)) = (&diag.suggestion, diag.replacement_span) {
        let title = match diag.code.as_str() {
            "legacy-event-attr" => format!("Convert to `{sug}`"),
            "colon-ref" => "Use `ref` instead of `:ref`".to_string(),
            _ => format!("Replace with `{sug}`"),
        };
        out.push(IntelCodeAction {
            title,
            edits: vec![IntelTextEdit {
                span: rep,
                new_text: sug.clone(),
            }],
        });
    }
}

fn find_missing_each_key_edit(
    src: &str,
    lines: &LineIndex<'_>,
    diag_span: IntelSpan,
) -> Option<(IntelSpan, String)> {
    let start = utf16_pos_to_byte_offset(
        src,
        diag_span.start_line.saturating_sub(1),
        diag_span.start_col.saturating_sub(1),
    );
    let end = opening_tag_end(src, start);
    let tag = src.get(start..end)?;
    let each_val = tag
        .split_once("each=\"")
        .and_then(|(_, r)| r.split_once('"'))
        .map(|(v, _)| v)?;
    let item_var = each_val.split_once(" in ")?.0.trim();
    if item_var.is_empty() {
        return None;
    }
    let close_offset = tag.rfind('>').unwrap_or(tag.len());
    let insert_byte = start
        + if tag.get(..close_offset).is_some_and(|p| p.ends_with('/')) {
            close_offset.saturating_sub(1)
        } else {
            close_offset
        };
    Some((
        IntelSpan::from_source_span(lines.span(insert_byte, insert_byte)),
        item_var.to_string(),
    ))
}

fn find_enclosing_open_tag(src: &str, cursor: usize) -> Option<(String, usize)> {
    let before = src.get(..cursor)?;
    let lt = before.rfind('<')?;
    let rest = before.get(lt + 1..)?;
    if rest.contains('>') || rest.starts_with('/') {
        return None;
    }
    let len = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b':')
        .count();
    Some((rest.get(..len)?.to_string(), lt))
}

fn scan_word_at(src: &str, cursor: usize) -> Option<(&str, usize, usize)> {
    let bytes = src.as_bytes();
    let is_word =
        |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'@' | b'.');
    let mut start = cursor.min(bytes.len());
    while start > 0 && bytes.get(start - 1).is_some_and(|&b| is_word(b)) {
        start -= 1;
    }
    let mut end = cursor.min(bytes.len());
    while end < bytes.len() && bytes.get(end).is_some_and(|&b| is_word(b)) {
        end += 1;
    }
    (end > start)
        .then(|| src.get(start..end).map(|w| (w, start, end)))
        .flatten()
}

fn directive_hover_doc(word: &str) -> Option<&'static str> {
    if word == "bind:value" {
        return Some(
            "**`bind:value`** — Two-way binds `<input>`/`<textarea>` text to a writable local `String` field.",
        );
    }
    if word == "bind:checked" {
        return Some(
            "**`bind:checked`** — Two-way binds `<input type=\"checkbox\">` to a writable local `bool` field.",
        );
    }
    if word == "ref" {
        return Some("**`ref`** — Captures an imperative `NodeRef` handle to the element.");
    }
    if word.starts_with(":class.") {
        return Some(
            "**`:class.<name>`** — Conditionally toggles a CSS class when the expression evaluates to `true`.",
        );
    }
    if word.starts_with(":style.--") {
        return Some("**`:style.--<var>`** — Binds a CSS custom property dynamically.");
    }
    if word.starts_with("d:") {
        return Some(
            "**`d:*`** — Design-time Live Preview attribute (stripped from release codegen).",
        );
    }
    None
}
