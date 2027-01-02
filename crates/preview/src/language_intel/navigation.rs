//! Hover cards, go-to-definition resolution, and quick-fix code actions for `.htmlx`.

use super::catalog::{
    ComponentCatalogEntry, WorkspaceIntelCache, format_component_hover, format_emit_hover,
    format_prop_hover, format_seed_literal, load_sibling_rs, opening_tag_end,
    utf16_pos_to_byte_offset,
};
use super::component_assist::collect_present_attr_names;
use super::diagnostics::{SiblingRsContext, analyze_document_with_meta};
use super::{
    IntelCodeAction, IntelDefinition, IntelDiagnostic, IntelHover, IntelPosition, IntelSpan,
    IntelTextEdit,
};
use crate::component_contract::PropValueKind;
use crate::workspace_index::{VirtualBufferMap, read_with_virtual};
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
    if let Some((encl_tag, _)) = find_enclosing_open_tag(src, cursor)
        && is_valid_custom_tag(&encl_tag)
        && let Some(entry) =
            cache.resolve_component(htmlx_path, &encl_tag, workspace_root, &meta, vbufs)
    {
        if let Some(ev_name) = word.strip_prefix('@') {
            return Some(IntelHover {
                markdown: format_emit_hover(&entry, ev_name),
                span,
            });
        }
        if let Some(dp) = word.strip_prefix("d:prop.") {
            return Some(IntelHover {
                markdown: format_prop_hover(&entry, dp),
                span,
            });
        }
        if entry.contract.props.iter().any(|p| p.kebab_name == word) {
            return Some(IntelHover {
                markdown: format_prop_hover(&entry, word),
                span,
            });
        }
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
    if let Some((tag, _)) = find_enclosing_open_tag(src, cursor)
        && is_valid_custom_tag(&tag)
        && let Some(entry) = cache.resolve_component(htmlx_path, &tag, workspace_root, &meta, vbufs)
        && let Some(child_rs) = entry.rs_path
    {
        let prop_or_emit = word
            .strip_prefix("d:prop.")
            .or_else(|| word.strip_prefix('@'))
            .unwrap_or(word);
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
    let (rs_path, meta) = load_sibling_rs(htmlx_path, vbufs);
    let diags = analyze_document_with_meta(
        htmlx_path,
        src,
        workspace_root,
        SiblingRsContext {
            rs_path: rs_path.as_deref(),
            meta: &meta,
        },
        vbufs,
        cache,
    );
    let cursor_line_1 = pos.line.saturating_add(1);
    let cursor = utf16_pos_to_byte_offset(src, pos.line, pos.col_utf16);
    let lines = LineIndex::new(src);
    let mut actions = Vec::new();
    for diag in diags {
        if cursor_line_1 < diag.span.start_line || cursor_line_1 > diag.span.end_line {
            continue;
        }
        if diag.code == "missing-component-import"
            && let (Some(rs), Some(sug)) = (rs_path.as_deref(), diag.suggestion.as_deref())
            && let Some(imp) = sug.strip_prefix("use ").and_then(|s| s.strip_suffix(';'))
            && let Some(act) = build_missing_import_action(rs, workspace_root, vbufs, imp)
        {
            actions.push(act);
            continue;
        }
        push_quick_fix_for_diag(src, &lines, &diag, &mut actions);
    }
    if let Some((tag, _)) = find_enclosing_open_tag(src, cursor)
        && is_valid_custom_tag(&tag)
        && let Some(entry) = cache.resolve_component(htmlx_path, &tag, workspace_root, &meta, vbufs)
        && let Some(fill) = build_fill_missing_props_action(src, cursor, &lines, &entry)
    {
        actions.push(fill);
    }
    actions
}

fn build_missing_import_action(
    rs_path: &Path,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
    raw_import: &str,
) -> Option<IntelCodeAction> {
    let rs_src = read_with_virtual(rs_path, vbufs).ok()?;
    let rust_import = crate::component_contract::adapt_rust_import_for_caller(
        raw_import,
        rs_path,
        workspace_root,
        vbufs,
    );
    let mut insert_line_0 = 0_u32;
    let mut in_use = false;
    for (idx, line) in rs_src.lines().enumerate() {
        let t = line.trim();
        if in_use {
            insert_line_0 = u32::try_from(idx + 1).unwrap_or(0);
            if t.contains(';') {
                in_use = false;
            }
            continue;
        }
        if t.starts_with("//!") || t.starts_with("#![") || t.is_empty() {
            if !t.is_empty() {
                insert_line_0 = u32::try_from(idx + 1).unwrap_or(0);
            }
            continue;
        }
        if t.starts_with("use ") || t.starts_with("pub use ") {
            insert_line_0 = u32::try_from(idx + 1).unwrap_or(0);
            if !t.contains(';') {
                in_use = true;
            }
            continue;
        }
        break;
    }
    let line_1 = insert_line_0.saturating_add(1);
    Some(IntelCodeAction {
        title: format!("Import `use {rust_import};` in sibling `.rs`"),
        edits: vec![IntelTextEdit {
            file_path: Some(rs_path.to_path_buf()),
            span: IntelSpan {
                start_line: line_1,
                start_col: 1,
                end_line: line_1,
                end_col: 1,
            },
            new_text: format!("use {rust_import};\n"),
        }],
    })
}

fn build_fill_missing_props_action(
    src: &str,
    cursor: usize,
    lines: &LineIndex<'_>,
    entry: &ComponentCatalogEntry,
) -> Option<IntelCodeAction> {
    let lt = src.get(..cursor)?.rfind('<')?;
    let end = opening_tag_end(src, lt);
    let tag_slice = src.get(lt..end)?;
    let tag_prefix = format!("<{}", entry.contract.kebab_tag);
    if !tag_slice.starts_with(&tag_prefix)
        || tag_slice
            .as_bytes()
            .get(tag_prefix.len())
            .is_some_and(|&b| !b.is_ascii_whitespace() && b != b'>' && b != b'/')
    {
        return None;
    }
    let present = collect_present_attr_names(tag_slice);
    let missing: Vec<String> = entry
        .contract
        .props
        .iter()
        .filter(|p| !present.contains(&p.kebab_name))
        .map(|prop| match &prop.value_kind {
            PropValueKind::StringUnion { literals, .. } if !literals.is_empty() => {
                format!("{}=\"{}\"", prop.kebab_name, literals[0])
            }
            PropValueKind::IconName => format!("{}=\"check\"", prop.kebab_name),
            PropValueKind::Bool => format!("{}={{false}}", prop.kebab_name),
            PropValueKind::Number => format!("{}={{0}}", prop.kebab_name),
            PropValueKind::String if prop.accepts_static_str => format!("{}=\"\"", prop.kebab_name),
            _ => format!("{}={{{}}}", prop.kebab_name, prop.field_name),
        })
        .collect();
    if missing.is_empty() {
        return None;
    }
    let close_off = tag_slice.rfind('>')?;
    let ins_rel = if tag_slice.get(..close_off).is_some_and(|p| p.ends_with('/')) {
        close_off.saturating_sub(1)
    } else {
        close_off
    };
    let span = IntelSpan::from_source_span(lines.span(lt + ins_rel, lt + ins_rel));
    Some(IntelCodeAction {
        title: format!("Fill missing props on `<{}>`", entry.contract.kebab_tag),
        edits: vec![IntelTextEdit {
            file_path: None,
            span,
            new_text: format!(" {}", missing.join(" ")),
        }],
    })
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
                title: format!("Add `key={{{item_var}.id}}` to `<template each>`"),
                edits: vec![IntelTextEdit {
                    file_path: None,
                    span: insert_span,
                    new_text: format!(" key={{{item_var}.id}}"),
                }],
            });
        }
        return;
    }
    if let (Some(sug), Some(rep)) = (&diag.suggestion, diag.replacement_span) {
        let title = match diag.code.as_str() {
            "legacy-event-attr" => format!("Convert to `{sug}`"),
            "colon-ref" => "Use `ref` instead of `:ref`".to_string(),
            "static-str-non-string-prop" => format!("Wrap expression in braces: `{sug}`"),
            _ => format!("Replace with `{sug}`"),
        };
        out.push(IntelCodeAction {
            title,
            edits: vec![IntelTextEdit {
                file_path: None,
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
        .split_once("each={")
        .and_then(|(_, r)| r.split_once('}'))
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
    let bytes = before.as_bytes();
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut brace_depth = 0_usize;
    let mut open_lt: Option<usize> = None;
    for (i, &b) in bytes.iter().enumerate() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                quote = None;
            }
            continue;
        }
        match b {
            b'"' | b'\'' if open_lt.is_some() || brace_depth > 0 => quote = Some(b),
            b'{' => brace_depth += 1,
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b'<' if brace_depth == 0 => open_lt = Some(i),
            b'>' if brace_depth == 0 => open_lt = None,
            _ => {}
        }
    }
    let lt = open_lt?;
    let rest = before.get(lt + 1..)?;
    if rest.starts_with('/') {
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
    if word == "ref" {
        return Some("**`ref`** — Captures an imperative `NodeRef` handle to the element.");
    }
    if word.starts_with("class.") {
        return Some(
            "**`class.<name>`** — Conditionally toggles a CSS class when `{cond}` evaluates to `true`.",
        );
    }
    if word.starts_with("style.--") {
        return Some("**`style.--<var>`** — Binds a CSS custom property dynamically via `{expr}`.");
    }
    if word.starts_with("d:prop.") {
        return Some(
            "**`d:prop.<name>`** — Design-time Live Preview prop seed/override (stripped from release codegen).",
        );
    }
    if word.starts_with("d:") {
        return Some(
            "**`d:*`** — Design-time Live Preview attribute (quoted string, stripped from release codegen).",
        );
    }
    None
}
