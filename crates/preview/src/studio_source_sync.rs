//! Bidirectional editor cursor <-> live `ViewTree` node resolution for `.htmlx` templates.

use crate::mounter::PreviewNodeMeta;
use crate::workspace_index::normalize_path_key;
use krui_ui_types::NodeId;
use std::collections::HashMap;
use std::path::Path;

/// Finds the innermost live `NodeId` and repeated `<template each>` siblings matching `(file, line, col)`.
#[must_use]
pub fn resolve_nodes_at_source(
    node_meta: &HashMap<NodeId, PreviewNodeMeta>,
    file: &Path,
    line: u32,
    column: u32,
) -> (Option<NodeId>, Vec<NodeId>) {
    let target_key = normalize_path_key(file);
    let mut def_hits: Vec<(usize, u32, usize, NodeId)> = Vec::new();
    let mut call_hits: Vec<(usize, u32, usize, NodeId)> = Vec::new();

    for (&id, meta) in node_meta {
        if normalize_path_key(&meta.source_file) == target_key
            && meta.span.contains_line_col(line, column)
        {
            let span_len = meta.span.end_byte.saturating_sub(meta.span.start_byte);
            def_hits.push((span_len, meta.span.line, meta.path_key.len(), id));
        }
        if let (Some(cf), Some(cs)) = (&meta.call_site_file, meta.call_site_span)
            && normalize_path_key(cf) == target_key
            && cs.contains_line_col(line, column)
        {
            let span_len = cs.end_byte.saturating_sub(cs.start_byte);
            call_hits.push((span_len, cs.line, meta.path_key.len(), id));
        }
    }

    let chosen = if !def_hits.is_empty() {
        &mut def_hits
    } else if !call_hits.is_empty() {
        &mut call_hits
    } else {
        return (None, Vec::new());
    };

    chosen.sort_by_key(|item| (item.0, item.1, item.2, item.3.index));
    let Some(first) = chosen.first() else {
        return (None, Vec::new());
    };
    let primary_len = first.0;
    let primary_id = first.3;
    let secondary = chosen
        .iter()
        .skip(1)
        .filter(|it| it.0 == primary_len)
        .map(|it| it.3)
        .collect();
    (Some(primary_id), secondary)
}
