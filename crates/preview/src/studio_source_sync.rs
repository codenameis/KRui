//! Source-position <-> live `ViewTree` node resolution, repeated-match outlines, and
//! selected dimension/tag badge overlays for bidirectional VS Code studio sync.

use crate::inspector::InspectorNodeMeta;
use crate::studio_inspector::SelectedNodeDetail;
use krui_compiler::{source_paths_match, span_contains};
use krui_core::{DrawPrimitive, InspectedNodeInfo, NodeId, PaintScene, ViewTree};
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color, FontFamilyStack};
use krui_text::TextEngine;
use std::cmp::Reverse;
use std::collections::HashMap;

const SECONDARY_FILL_COLOR: Color = Color::rgba(168, 85, 247, 16);
const SECONDARY_BORDER_COLOR: Color = Color::rgba(168, 85, 247, 160);
const SCOPE_BORDER_COLOR: Color = Color::rgb(168, 85, 247);
const BADGE_BG_COLOR: Color = Color::rgba(15, 23, 42, 238);
const BADGE_BORDER_COLOR: Color = Color::rgb(59, 130, 246);
const BADGE_FG_COLOR: Color = Color::rgb(241, 245, 249);

type SpanRank = (bool, bool, u32, u32, Reverse<usize>, usize);
type CallSiteRank = (bool, bool, u32, u32, usize, usize);

/// Resolves the innermost live `NodeId` and any repeated `<for>`/`<component>` sibling
/// matches whose source span or `call_site` contains 1-based UTF-16 `(file, line, column)`.
#[must_use]
pub fn find_live_nodes_at_source(
    doc_meta: &[InspectorNodeMeta],
    tree: &ViewTree,
    watched_file: Option<&str>,
    file: Option<&str>,
    line: u32,
    column: u32,
) -> (Option<NodeId>, Vec<NodeId>) {
    if line == 0 {
        return (None, Vec::new());
    }
    let inspected = tree.inspect_nodes();
    let req_file = file.map(str::trim).filter(|s| !s.is_empty());
    let eff_file = req_file.or(watched_file);
    let best_direct = find_best_direct_match(&inspected, eff_file, req_file, line, column);
    let best_call = find_best_call_site_meta(doc_meta, eff_file, req_file, line, column);
    match (best_direct, best_call) {
        (Some((d_rank, win_idx)), Some((c_rank, win_meta)))
            if call_site_beats_direct(&c_rank, &d_rank) =>
        {
            let res = collect_call_site_live_matches(&inspected, win_meta);
            if res.0.is_some() {
                return res;
            }
            collect_sibling_matches(&inspected, &inspected[win_idx])
        }
        (Some((_, win_idx)), _) => collect_sibling_matches(&inspected, &inspected[win_idx]),
        (None, Some((_, win_meta))) => {
            let res = collect_call_site_live_matches(&inspected, win_meta);
            if res.0.is_some() {
                res
            } else {
                fallback_from_doc_meta(doc_meta, &inspected, eff_file, req_file, line, column)
            }
        }
        (None, None) => {
            fallback_from_doc_meta(doc_meta, &inspected, eff_file, req_file, line, column)
        }
    }
}

fn find_best_direct_match(
    inspected: &[InspectedNodeInfo],
    eff_file: Option<&str>,
    req_file: Option<&str>,
    line: u32,
    column: u32,
) -> Option<(SpanRank, usize)> {
    let mut best: Option<(SpanRank, usize)> = None;
    for (idx, info) in inspected.iter().enumerate() {
        if !source_paths_match(info.source_file.as_deref(), eff_file)
            || !span_contains(
                info.source_line,
                info.source_column,
                info.end_line,
                info.end_column,
                line,
                column,
            )
        {
            continue;
        }
        let rank = inspected_rank(info, req_file, idx);
        if best.is_none_or(|(prev, _)| rank < prev) {
            best = Some((rank, idx));
        }
    }
    best
}

fn call_site_beats_direct(call: &CallSiteRank, direct: &SpanRank) -> bool {
    (call.0, call.1, call.2, call.3) <= (direct.0, direct.1, direct.2, direct.3)
}

fn find_best_call_site_meta<'a>(
    doc_meta: &'a [InspectorNodeMeta],
    eff_file: Option<&str>,
    req_file: Option<&str>,
    line: u32,
    column: u32,
) -> Option<(CallSiteRank, &'a InspectorNodeMeta)> {
    if doc_meta.is_empty() {
        return None;
    }
    let mut best: Option<(CallSiteRank, &'a InspectorNodeMeta)> = None;
    for (idx, (depth, meta)) in flatten_doc_meta_with_depth(doc_meta)
        .into_iter()
        .enumerate()
    {
        let Some(cs) = meta.call_site.as_ref() else {
            continue;
        };
        if !source_paths_match(cs.file.as_deref(), eff_file)
            || !span_contains(
                cs.start_line,
                cs.start_column,
                cs.end_line,
                cs.end_column,
                line,
                column,
            )
        {
            continue;
        }
        let exact = cs.file.is_some()
            && req_file.is_some_and(|f| source_paths_match(cs.file.as_deref(), Some(f)));
        let base = compute_span_rank(
            exact,
            cs.start_line,
            cs.start_column,
            cs.end_line,
            cs.end_column,
            depth,
            idx,
        );
        let rank = (base.0, base.1, base.2, base.3, depth, idx);
        if best.is_none_or(|(prev, _)| rank < prev) {
            best = Some((rank, meta));
        }
    }
    best
}

fn collect_call_site_live_matches(
    inspected: &[InspectedNodeInfo],
    win_meta: &InspectorNodeMeta,
) -> (Option<NodeId>, Vec<NodeId>) {
    let mut matches: Vec<NodeId> = inspected
        .iter()
        .filter(|n| normalize_template_path_key(&n.path_key) == win_meta.path_key)
        .map(|n| n.id)
        .collect();
    if matches.is_empty() {
        return (None, Vec::new());
    }
    let primary = matches.remove(0);
    (Some(primary), matches)
}

fn flatten_doc_meta_with_depth(roots: &[InspectorNodeMeta]) -> Vec<(usize, &InspectorNodeMeta)> {
    let mut flat = Vec::new();
    let mut stack: Vec<(usize, &InspectorNodeMeta)> =
        roots.iter().rev().map(|m| (0usize, m)).collect();
    while let Some((depth, cur)) = stack.pop() {
        flat.push((depth, cur));
        for ch in cur.children.iter().rev() {
            stack.push((depth + 1, ch));
        }
    }
    flat
}

fn inspected_rank(info: &InspectedNodeInfo, req_file: Option<&str>, idx: usize) -> SpanRank {
    let exact_file = info.source_file.is_some()
        && req_file.is_some_and(|f| source_paths_match(info.source_file.as_deref(), Some(f)));
    compute_span_rank(
        exact_file,
        info.source_line,
        info.source_column,
        info.end_line,
        info.end_column,
        info.depth,
        idx,
    )
}

fn compute_span_rank(
    exact_file: bool,
    start_line: u32,
    start_col: u32,
    end_line: u32,
    end_col: u32,
    depth: usize,
    idx: usize,
) -> SpanRank {
    let unbounded = end_line == 0;
    let lines = if unbounded {
        u32::MAX
    } else {
        end_line.saturating_sub(start_line)
    };
    let cols = if unbounded {
        u32::MAX
    } else if end_line == start_line {
        end_col.saturating_sub(start_col)
    } else {
        end_col
    };
    (!exact_file, unbounded, lines, cols, Reverse(depth), idx)
}

fn collect_sibling_matches(
    inspected: &[InspectedNodeInfo],
    winner: &InspectedNodeInfo,
) -> (Option<NodeId>, Vec<NodeId>) {
    let mut secondary = Vec::new();
    for info in inspected {
        if info.id != winner.id
            && info.source_line == winner.source_line
            && info.source_column == winner.source_column
            && info.end_line == winner.end_line
            && info.end_column == winner.end_column
            && source_paths_match(info.source_file.as_deref(), winner.source_file.as_deref())
        {
            secondary.push(info.id);
        }
    }
    (Some(winner.id), secondary)
}

fn fallback_from_doc_meta(
    doc_meta: &[InspectorNodeMeta],
    inspected: &[InspectedNodeInfo],
    eff_file: Option<&str>,
    req_file: Option<&str>,
    line: u32,
    column: u32,
) -> (Option<NodeId>, Vec<NodeId>) {
    if doc_meta.is_empty() {
        return (None, Vec::new());
    }
    let mut flat = Vec::new();
    let mut stack: Vec<(usize, &InspectorNodeMeta)> =
        doc_meta.iter().map(|m| (0usize, m)).collect();
    while let Some((depth, cur)) = stack.pop() {
        flat.push((depth, cur));
        for ch in cur.children.iter().rev() {
            stack.push((depth + 1, ch));
        }
    }
    let mut best: Option<(SpanRank, &InspectorNodeMeta)> = None;
    for (idx, (depth, meta)) in flat.iter().enumerate() {
        if !source_paths_match(meta.source_file.as_deref(), eff_file)
            || !span_contains(
                meta.source_line,
                meta.source_column,
                meta.end_line,
                meta.end_column,
                line,
                column,
            )
        {
            continue;
        }
        let exact = meta.source_file.is_some() && req_file.is_some();
        let rank = compute_span_rank(
            exact,
            meta.source_line,
            meta.source_column,
            meta.end_line,
            meta.end_column,
            *depth,
            idx,
        );
        if best.is_none_or(|(prev, _)| rank < prev) {
            best = Some((rank, *meta));
        }
    }
    let Some((_, meta)) = best else {
        return (None, Vec::new());
    };
    let mut matches: Vec<NodeId> = inspected
        .iter()
        .filter(|n| {
            n.source_line == meta.source_line
                && n.source_column == meta.source_column
                && source_paths_match(n.source_file.as_deref(), meta.source_file.as_deref())
        })
        .map(|n| n.id)
        .collect();
    if matches.is_empty() {
        return (None, Vec::new());
    }
    let primary = matches.remove(0);
    (Some(primary), matches)
}

/// Draws purple secondary highlight outlines around repeated `<for>` / `<component>` matches.
pub fn draw_secondary_match_outlines(
    scene: &mut PaintScene,
    nodes: &[InspectedNodeInfo],
    selected: Option<NodeId>,
    secondary: &[NodeId],
) {
    if secondary.is_empty() {
        return;
    }
    for node in nodes {
        if selected != Some(node.id)
            && secondary.contains(&node.id)
            && node.world_rect.width > 0.0
            && node.world_rect.height > 0.0
        {
            push_overlay_box(
                scene,
                node.world_rect,
                SECONDARY_FILL_COLOR,
                SECONDARY_BORDER_COLOR,
                1.5,
                2.0,
            );
        }
    }
}

/// Draws the active `<component>` scope ring (if any) plus `<tag#id.class · W×H>` pill badge.
pub fn draw_selected_dimension_badge(
    scene: &mut PaintScene,
    text_engine: &mut TextEngine,
    detail: &SelectedNodeDetail,
) {
    let br = detail.box_model.border_rect;
    let rect = LayoutRect {
        x: br.0,
        y: br.1,
        width: br.2,
        height: br.3,
    };
    if detail.component_scope.is_some() {
        push_overlay_box(
            scene,
            rect,
            Color::TRANSPARENT,
            SCOPE_BORDER_COLOR,
            2.0,
            0.0,
        );
    }
    if br.2 <= 0.0 && br.3 <= 0.0 {
        return;
    }
    let label = format_dimension_badge_label(detail);
    let max_w = (scene.width as f32 - 8.0).max(96.0);
    let pill_w = ((label.chars().count() as f32) * 6.8 + 14.0).clamp(84.0, max_w);
    let max_x = (scene.width as f32 - pill_w - 2.0).max(2.0);
    let pill_x = br.0.clamp(2.0, max_x);
    let pill_y = if br.1 >= 22.0 {
        br.1 - 20.0
    } else {
        (br.1 + 2.0).min((scene.height as f32 - 20.0).max(2.0))
    };
    let pill_rect = LayoutRect {
        x: pill_x,
        y: pill_y,
        width: pill_w,
        height: 18.0,
    };
    let border = if detail.component_scope.is_some() {
        SCOPE_BORDER_COLOR
    } else {
        BADGE_BORDER_COLOR
    };
    push_overlay_box(scene, pill_rect, BADGE_BG_COLOR, border, 1.0, 3.0);
    let shaped = text_engine.shape_and_rasterize_with_scale(
        &label,
        11.0,
        1.2,
        600,
        FontFamilyStack::default(),
        BADGE_FG_COLOR,
        Some((pill_w - 8.0).max(40.0)),
        scene.scale_factor,
    );
    scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x: pill_rect.x + 5.0,
        origin_y: pill_rect.y + 3.0,
        clip: Some(pill_rect),
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        color: BADGE_FG_COLOR,
        glyphs: shaped.glyphs,
    });
}

fn format_dimension_badge_label(detail: &SelectedNodeDetail) -> String {
    let mut sel = detail.tag.clone();
    if let Some(id) = detail.element_id.as_deref().filter(|s| !s.is_empty()) {
        sel.push('#');
        sel.push_str(id);
    }
    for cls in detail.classes.iter().filter(|c| !c.is_empty()).take(2) {
        sel.push('.');
        sel.push_str(cls);
    }
    let w = detail.box_model.border_rect.2.round() as i32;
    let h = detail.box_model.border_rect.3.round() as i32;
    if let Some(scope) = detail.component_scope.as_deref().filter(|s| !s.is_empty()) {
        format!("[{scope}] <{sel} · {w}×{h}>")
    } else {
        format!("<{sel} · {w}×{h}>")
    }
}

pub(crate) fn push_overlay_box(
    scene: &mut PaintScene,
    rect: LayoutRect,
    background_color: Color,
    border_color: Color,
    border_width: f32,
    border_radius: f32,
) {
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect,
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color,
        border_width,
        border_radius,
        corner_radii: [border_radius; 4],
        box_shadow: None,
        backdrop_blur_px: 0.0,
    });
}

pub(crate) struct MetaLookup<'a> {
    by_path: HashMap<&'a str, &'a InspectorNodeMeta>,
    by_loc_tag: HashMap<(u32, u32, &'a str), Vec<&'a InspectorNodeMeta>>,
    by_id_tag: HashMap<(&'a str, &'a str), &'a InspectorNodeMeta>,
}

impl<'a> MetaLookup<'a> {
    pub(crate) fn from_roots(roots: &'a [InspectorNodeMeta]) -> Self {
        let flat = flatten_doc_meta_refs(roots);
        let mut by_path = HashMap::with_capacity(flat.len());
        let mut by_loc_tag: HashMap<(u32, u32, &'a str), Vec<&'a InspectorNodeMeta>> =
            HashMap::with_capacity(flat.len());
        let mut by_id_tag = HashMap::new();
        for m in flat {
            if !m.path_key.is_empty() {
                by_path.entry(m.path_key.as_str()).or_insert(m);
            }
            if m.source_line > 0 {
                by_loc_tag
                    .entry((m.source_line, m.source_column, m.tag.as_str()))
                    .or_default()
                    .push(m);
            }
            if let Some(eid) = m.element_id.as_deref() {
                by_id_tag.entry((eid, m.tag.as_str())).or_insert(m);
            }
        }
        Self {
            by_path,
            by_loc_tag,
            by_id_tag,
        }
    }

    pub(crate) fn find(&self, node: &InspectedNodeInfo) -> Option<&'a InspectorNodeMeta> {
        if !node.path_key.is_empty() {
            let norm_path = normalize_template_path_key(&node.path_key);
            if let Some(m) = self.by_path.get(norm_path.as_str()) {
                return Some(*m);
            }
        }
        if node.source_line > 0 {
            if let Some(bucket) =
                self.by_loc_tag
                    .get(&(node.source_line, node.source_column, node.tag.as_str()))
            {
                if let Some(m) = bucket.iter().copied().find(|m| {
                    source_paths_match(m.source_file.as_deref(), node.source_file.as_deref())
                }) {
                    return Some(m);
                }
            }
        }
        node.element_id
            .as_deref()
            .and_then(|eid| self.by_id_tag.get(&(eid, node.tag.as_str())).copied())
    }
}

pub(crate) fn flatten_doc_meta_refs(roots: &[InspectorNodeMeta]) -> Vec<&InspectorNodeMeta> {
    let mut out = Vec::new();
    let mut stack: Vec<&InspectorNodeMeta> = roots.iter().collect();
    while let Some(cur) = stack.pop() {
        out.push(cur);
        for child in &cur.children {
            stack.push(child);
        }
    }
    out
}

pub(crate) fn normalize_template_path_key(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut rest = path;
    while let Some(pos) = rest.find("/for[") {
        out.push_str(&rest[..pos]);
        let after_start = &rest[pos + 5..];
        if let Some(close) = after_start.find("]/") {
            out.push('/');
            rest = &after_start[close + 2..];
        } else {
            rest = &rest[pos..];
            break;
        }
    }
    out.push_str(rest);
    out
}
