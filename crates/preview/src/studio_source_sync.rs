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

const SECONDARY_FILL_COLOR: Color = Color::rgba(168, 85, 247, 26);
const SECONDARY_BORDER_COLOR: Color = Color::rgb(168, 85, 247);
const SCOPE_BORDER_COLOR: Color = Color::rgb(168, 85, 247);
const BADGE_BG_COLOR: Color = Color::rgba(15, 23, 42, 238);
const BADGE_BORDER_COLOR: Color = Color::rgb(59, 130, 246);
const BADGE_FG_COLOR: Color = Color::rgb(241, 245, 249);

type SpanRank = (bool, bool, u32, u32, Reverse<usize>, usize);

/// Resolves the innermost live `NodeId` and any repeated `<for>`/`<component>` sibling
/// matches whose source span contains 1-based UTF-16 `(file, line, column)`.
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
    if let Some((_, win_idx)) = best {
        return collect_sibling_matches(&inspected, &inspected[win_idx]);
    }
    fallback_from_doc_meta(doc_meta, &inspected, eff_file, req_file, line, column)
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

pub(crate) fn match_node_meta<'a>(
    node: &InspectedNodeInfo,
    flat: &[&'a InspectorNodeMeta],
) -> Option<&'a InspectorNodeMeta> {
    if node.source_line > 0 {
        if let Some(m) = flat.iter().copied().find(|m| {
            m.source_line == node.source_line
                && m.source_column == node.source_column
                && m.tag == node.tag
                && source_paths_match(m.source_file.as_deref(), node.source_file.as_deref())
        }) {
            return Some(m);
        }
    }
    if let Some(eid) = node.element_id.as_deref() {
        return flat
            .iter()
            .copied()
            .find(|m| m.element_id.as_deref() == Some(eid) && m.tag == node.tag);
    }
    None
}
