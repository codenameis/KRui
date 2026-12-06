//! Source-location span tracking (`SourceSpan`), UTF-16 column conversion for IDE cursors,
//! Windows/POSIX path normalization, and innermost AST lookup for `.krui` bidirectional sync.

use crate::html::RawHtmlNode;
use crate::{CompiledNode, CompiledNodeKind};
use std::cmp::Reverse;
use std::path::Path;

/// 1-based UTF-16 source range + originating `.krui` file path attached to compiled nodes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct SourceSpan {
    /// Canonical/normalized path of the originating `.krui` file, if known.
    pub file: Option<String>,
    /// 1-based opening line.
    pub start_line: u32,
    /// 1-based UTF-16 code-unit column of the opening `<`.
    pub start_column: u32,
    /// 1-based closing line (`0` if unknown).
    pub end_line: u32,
    /// 1-based exclusive UTF-16 code-unit column right after closing `>` (`0` if unknown).
    pub end_column: u32,
    /// Enclosing caller `.krui` tag span when expanded from a `<Component />` invocation.
    #[cfg_attr(feature = "preview", serde(default))]
    pub call_site: Option<Box<SourceSpan>>,
}

/// Computes `(1-based line, 1-based UTF-16 code-unit column)` at `byte_offset` in `source`.
#[must_use]
pub fn line_col_utf16_at(source: &str, byte_offset: usize) -> (u32, u32) {
    let mut clamped = byte_offset.min(source.len());
    while clamped > 0 && !source.is_char_boundary(clamped) {
        clamped -= 1;
    }
    let mut line = 1_u32;
    let mut col = 1_u32;
    for ch in source[..clamped].chars() {
        if ch == '\n' {
            line = line.saturating_add(1);
            col = 1;
        } else if ch != '\r' {
            col = col.saturating_add(ch.len_utf16() as u32);
        }
    }
    (line, col)
}

/// Normalizes Windows verbatim prefixes, slash separators, and drive casing for path matching.
#[must_use]
pub fn normalize_source_path(raw: &str) -> String {
    let slash = raw.trim().replace('\\', "/");
    let stripped = if slash.len() >= 8 && slash[..8].eq_ignore_ascii_case("//?/unc/") {
        format!("//{}", &slash[8..])
    } else if slash.len() >= 4 && slash[..4].eq_ignore_ascii_case("//?/") {
        slash[4..].to_string()
    } else {
        slash
    };
    normalize_path_case(&stripped)
}

#[cfg(windows)]
fn normalize_path_case(path: &str) -> String {
    path.to_ascii_lowercase()
}

#[cfg(not(windows))]
fn normalize_path_case(path: &str) -> String {
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return path.to_ascii_lowercase();
    }
    path.to_string()
}

/// Returns `true` when two optional `.krui` source paths refer to the same source file.
#[must_use]
pub fn source_paths_match(a: Option<&str>, b: Option<&str>) -> bool {
    let a = a.map(str::trim).filter(|s| !s.is_empty());
    let b = b.map(str::trim).filter(|s| !s.is_empty());
    let (Some(raw_a), Some(raw_b)) = (a, b) else {
        return a.is_none() || b.is_none();
    };
    let na = normalize_source_path(raw_a);
    let nb = normalize_source_path(raw_b);
    if na == nb || has_path_suffix_match(&na, &nb) || has_path_suffix_match(&nb, &na) {
        return true;
    }
    match (canonicalize_if_exists(&na), canonicalize_if_exists(&nb)) {
        (Some(ca), Some(cb)) => ca == cb,
        _ => false,
    }
}

fn canonicalize_if_exists(norm: &str) -> Option<String> {
    std::fs::canonicalize(Path::new(norm))
        .ok()
        .map(|p| normalize_source_path(&p.to_string_lossy()))
}

fn has_path_suffix_match(full: &str, candidate: &str) -> bool {
    if candidate.is_empty() || full.len() <= candidate.len() {
        return false;
    }
    let clean = candidate.trim_start_matches("./").trim_start_matches('/');
    !clean.is_empty()
        && full.ends_with(clean)
        && full.as_bytes().get(full.len() - clean.len() - 1) == Some(&b'/')
}

/// Returns `true` when 1-based `(line, col)` lies within the inclusive `[start, end]` source range.
#[must_use]
pub fn span_contains(
    start_line: u32,
    start_col: u32,
    end_line: u32,
    end_col: u32,
    line: u32,
    col: u32,
) -> bool {
    if start_line == 0 || line == 0 {
        return false;
    }
    let sc = start_col.max(1);
    let c = col.max(1);
    if (line, c) < (start_line, sc) {
        return false;
    }
    if end_line == 0 {
        return line == start_line;
    }
    (line, c) <= (end_line, end_col.max(1))
}

/// Stamps file-accurate `SourceSpan` ranges onto unstamped `RawHtmlNode`s after HTML parsing.
pub(crate) fn stamp_raw_node_spans(nodes: &mut [RawHtmlNode], source: &str, file: Option<&Path>) {
    let file_str = file.map(|p| {
        let canonical = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        normalize_source_path(&canonical.to_string_lossy())
    });
    for node in nodes {
        stamp_single_raw_node(node, source, file_str.as_deref());
    }
}

/// Builds a [`SourceSpan`] from raw byte offsets inside `source` when no resolved span exists.
pub(crate) fn build_span_from_offsets(
    source: &str,
    start_off: usize,
    end_off: usize,
    file: Option<&str>,
) -> SourceSpan {
    build_span(source, start_off, end_off, file)
}

/// Attaches the caller `call_site` (flattened to outermost caller) while preserving the template definition span.
pub(crate) fn stamp_call_site(span: Option<&SourceSpan>, call_site: &SourceSpan) -> SourceSpan {
    let outer = call_site.call_site.as_deref().unwrap_or(call_site);
    let flat_outer = SourceSpan {
        call_site: None,
        ..outer.clone()
    };
    match span {
        Some(tpl) => SourceSpan {
            call_site: Some(Box::new(flat_outer)),
            ..tpl.clone()
        },
        None => flat_outer,
    }
}

fn build_span(source: &str, start_off: usize, end_off: usize, file: Option<&str>) -> SourceSpan {
    let (sl, sc) = line_col_utf16_at(source, start_off);
    let (el, ec) = line_col_utf16_at(source, end_off.max(start_off));
    SourceSpan {
        file: file.map(str::to_string),
        start_line: sl,
        start_column: sc,
        end_line: el,
        end_column: ec,
        call_site: None,
    }
}

fn stamp_single_raw_node(node: &mut RawHtmlNode, source: &str, file: Option<&str>) {
    match node {
        RawHtmlNode::Element {
            tag_offset,
            end_offset,
            resolved_span,
            children,
            ..
        } => {
            if resolved_span.is_none() {
                *resolved_span = Some(build_span(source, *tag_offset, *end_offset, file));
            }
            for ch in children {
                stamp_single_raw_node(ch, source, file);
            }
        }
        RawHtmlNode::TextRun {
            offset,
            end_offset,
            resolved_span,
            ..
        } => {
            if resolved_span.is_none() {
                *resolved_span = Some(build_span(source, *offset, *end_offset, file));
            }
        }
        RawHtmlNode::Component {
            tag_offset,
            end_offset,
            resolved_span,
            children,
            ..
        } => {
            if resolved_span.is_none() {
                *resolved_span = Some(build_span(source, *tag_offset, *end_offset, file));
            }
            for ch in children {
                stamp_single_raw_node(ch, source, file);
            }
        }
        RawHtmlNode::Slot {
            tag_offset,
            end_offset,
            resolved_span,
            fallback,
            ..
        } => {
            if resolved_span.is_none() {
                *resolved_span = Some(build_span(source, *tag_offset, *end_offset, file));
            }
            for ch in fallback {
                stamp_single_raw_node(ch, source, file);
            }
        }
        RawHtmlNode::If {
            tag_offset,
            end_offset,
            resolved_span,
            branches,
        } => {
            if resolved_span.is_none() {
                *resolved_span = Some(build_span(source, *tag_offset, *end_offset, file));
            }
            for br in branches {
                for ch in &mut br.children {
                    stamp_single_raw_node(ch, source, file);
                }
            }
        }
        RawHtmlNode::For {
            tag_offset,
            end_offset,
            resolved_span,
            body,
            empty_body,
            ..
        } => {
            if resolved_span.is_none() {
                *resolved_span = Some(build_span(source, *tag_offset, *end_offset, file));
            }
            for ch in body.iter_mut().chain(empty_body.iter_mut()) {
                stamp_single_raw_node(ch, source, file);
            }
        }
    }
}

/// Finds the innermost [`CompiledNode`] containing 1-based `(file, line, column)`.
type SourceMatchCandidate<'a> = ((bool, u32, u32, Reverse<usize>), &'a CompiledNode);

#[must_use]
pub fn find_innermost_node_at_source<'a>(
    roots: &'a [CompiledNode],
    file: Option<&str>,
    line: u32,
    column: u32,
) -> Option<&'a CompiledNode> {
    let mut best: Option<SourceMatchCandidate<'a>> = None;
    for root in roots {
        visit_compiled_for_source(root, file, line, column, 0, &mut best);
    }
    best.map(|(_, node)| node)
}

fn span_rank(node: &CompiledNode, depth: usize) -> (bool, u32, u32, Reverse<usize>) {
    let unbounded = node.end_line == 0;
    let lines = if unbounded {
        u32::MAX
    } else {
        node.end_line.saturating_sub(node.source_line)
    };
    let cols = if unbounded {
        u32::MAX
    } else if node.end_line == node.source_line {
        node.end_column.saturating_sub(node.source_column)
    } else {
        node.end_column
    };
    (unbounded, lines, cols, Reverse(depth))
}

fn visit_compiled_for_source<'a>(
    node: &'a CompiledNode,
    file: Option<&str>,
    line: u32,
    col: u32,
    depth: usize,
    best: &mut Option<SourceMatchCandidate<'a>>,
) {
    if source_paths_match(node.source_file.as_deref(), file)
        && span_contains(
            node.source_line,
            node.source_column,
            node.end_line,
            node.end_column,
            line,
            col,
        )
    {
        let rank = span_rank(node, depth);
        if best.as_ref().is_none_or(|(prev, _)| rank < *prev) {
            *best = Some((rank, node));
        }
    }
    match &node.kind {
        CompiledNodeKind::Element => {
            for ch in &node.children {
                visit_compiled_for_source(ch, file, line, col, depth + 1, best);
            }
        }
        CompiledNodeKind::If(cif) => {
            for br in &cif.branches {
                for ch in &br.children {
                    visit_compiled_for_source(ch, file, line, col, depth + 1, best);
                }
            }
        }
        CompiledNodeKind::For(cfor) => {
            for ch in cfor.body.iter().chain(cfor.empty_body.iter()) {
                visit_compiled_for_source(ch, file, line, col, depth + 1, best);
            }
        }
        CompiledNodeKind::ComponentCall(call) => {
            for ch in &call.children {
                visit_compiled_for_source(ch, file, line, col, depth + 1, best);
            }
        }
    }
}
