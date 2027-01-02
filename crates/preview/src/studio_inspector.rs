//! Studio inspector data models (`BoxModelGeometry`, `SelectedNodeDetail`, `StudioSnapshot`).

use crate::eval_state::StudioFieldSnapshot;
use crate::mounter::PreviewNodeMeta;
use crate::studio_workbench::WorkbenchSnapshot;
use krui_core::{NodeInspectSnapshot, ViewTree};
use krui_style::LayoutRect;
use krui_ui_types::NodeId;
use std::collections::HashMap;

/// Resolved box-model rectangles and edge tuples for a selected node overlay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxModelGeometry {
    pub content_rect: LayoutRect,
    pub padding_rect: LayoutRect,
    pub border_rect: LayoutRect,
    pub margin_rect: LayoutRect,
    pub padding_edges: [f32; 4],
    pub border_edges: [f32; 4],
    pub margin_edges: [f32; 4],
}

impl BoxModelGeometry {
    #[must_use]
    pub fn from_snapshot(snap: &NodeInspectSnapshot) -> Self {
        let r = snap.world_rect;
        let border_rect = LayoutRect {
            x: r.x,
            y: r.y,
            width: r.width.max(0.0),
            height: r.height.max(0.0),
        };
        let padding_rect = inset_rect(border_rect, snap.border_edges);
        let content_rect = inset_rect(padding_rect, snap.padding_edges);
        let margin_rect = outset_rect(border_rect, snap.margin_edges);
        Self {
            content_rect,
            padding_rect,
            border_rect,
            margin_rect,
            padding_edges: snap.padding_edges,
            border_edges: snap.border_edges,
            margin_edges: snap.margin_edges,
        }
    }
}

/// Selected node payload serialized into `studioSync.selected`.
#[derive(Clone, Debug, PartialEq)]
pub struct SelectedNodeDetail {
    pub path_key: String,
    pub tag: String,
    pub id: Option<String>,
    pub component: Option<String>,
    pub classes: Vec<String>,
    pub bindings: Vec<String>,
    pub source_file: String,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
    pub call_site_file: Option<String>,
    pub call_site_line: u32,
    pub call_site_column: u32,
    pub call_site_end_line: u32,
    pub call_site_end_column: u32,
    pub box_model: BoxModelGeometry,
    pub display: String,
    pub opacity: f32,
    pub font_size: f32,
}

/// Compact row in the Studio Visual Tree outline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisualTreeRow {
    pub path_key: String,
    pub tag: String,
    pub id: Option<String>,
    pub component: Option<String>,
    pub depth: usize,
    pub selected: bool,
    pub source_file: String,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
    pub call_site_file: Option<String>,
    pub call_site_line: u32,
    pub call_site_column: u32,
    pub call_site_end_line: u32,
    pub call_site_end_column: u32,
}

/// Full Studio drawer snapshot serialized to JSON (`studioSync`).
#[derive(Clone, Debug, PartialEq)]
pub struct StudioSnapshot {
    pub preset: String,
    pub width: u32,
    pub height: u32,
    pub render_scale: f32,
    pub theme: String,
    pub resolved_theme: Option<String>,
    pub canvas_background: String,
    pub effective_color_scheme: String,
    pub pick_mode: bool,
    pub reload_count: u64,
    pub style_patch_count: u64,
    pub selected: Option<SelectedNodeDetail>,
    pub visual_tree: Vec<VisualTreeRow>,
    pub fields: Vec<StudioFieldSnapshot>,
    pub actions: Vec<String>,
    pub workbench: WorkbenchSnapshot,
}

/// Mutable hover and selection state tracked across frames.
#[derive(Clone, Debug, Default)]
pub struct StudioInspectorState {
    pub pick_mode: bool,
    pub hovered: Option<NodeId>,
    pub selected: Option<NodeId>,
    pub secondary_matches: Vec<NodeId>,
}

impl StudioInspectorState {
    #[must_use]
    pub fn build_selected_detail(
        &self,
        tree: &ViewTree,
        node_meta: &HashMap<NodeId, PreviewNodeMeta>,
    ) -> Option<SelectedNodeDetail> {
        let id = self.selected?;
        let snap = tree.inspect_node(id)?;
        let meta = node_meta.get(&id);
        let (call_file, call_line, call_col, call_end_l, call_end_c) = meta
            .and_then(|m| {
                let s = m.call_site_span?;
                let f = m.call_site_file.as_ref()?.to_string_lossy().to_string();
                Some((Some(f), s.line, s.column, s.end_line, s.end_column))
            })
            .unwrap_or((None, 0, 0, 0, 0));
        Some(SelectedNodeDetail {
            path_key: meta.map_or_else(|| format!("node:{}", id.index), |m| m.path_key.clone()),
            tag: snap.tag.clone(),
            id: snap.element_id.clone(),
            component: meta.and_then(|m| m.component_tag.clone()),
            classes: snap.classes.clone(),
            bindings: meta.map_or_else(Vec::new, |m| m.bindings.clone()),
            source_file: meta
                .map_or_else(String::new, |m| m.source_file.to_string_lossy().to_string()),
            line: meta.map_or(0, |m| m.span.line),
            column: meta.map_or(0, |m| m.span.column),
            end_line: meta.map_or(0, |m| m.span.end_line),
            end_column: meta.map_or(0, |m| m.span.end_column),
            call_site_file: call_file,
            call_site_line: call_line,
            call_site_column: call_col,
            call_site_end_line: call_end_l,
            call_site_end_column: call_end_c,
            box_model: BoxModelGeometry::from_snapshot(&snap),
            display: format!("{:?}", snap.display).to_ascii_lowercase(),
            opacity: snap.opacity,
            font_size: snap.font_size,
        })
    }

    #[must_use]
    pub fn build_visual_tree(
        &self,
        tree: &ViewTree,
        node_meta: &HashMap<NodeId, PreviewNodeMeta>,
    ) -> Vec<VisualTreeRow> {
        let snaps = tree.inspect_tree();
        let filter_synthetic = !node_meta.is_empty();
        let base_depth = if filter_synthetic {
            snaps
                .iter()
                .filter(|s| node_meta.contains_key(&s.id))
                .map(|s| s.depth)
                .min()
                .unwrap_or(0)
        } else {
            0
        };
        let mut rows = Vec::new();
        for snap in snaps {
            if filter_synthetic && !node_meta.contains_key(&snap.id) {
                continue;
            }
            let meta = node_meta.get(&snap.id);
            let (call_file, call_line, call_col, call_end_l, call_end_c) = meta
                .and_then(|m| {
                    let s = m.call_site_span?;
                    let f = m.call_site_file.as_ref()?.to_string_lossy().to_string();
                    Some((Some(f), s.line, s.column, s.end_line, s.end_column))
                })
                .unwrap_or((None, 0, 0, 0, 0));
            rows.push(VisualTreeRow {
                path_key: meta
                    .map_or_else(|| format!("node:{}", snap.id.index), |m| m.path_key.clone()),
                tag: snap.tag,
                id: snap.element_id,
                component: meta.and_then(|m| m.component_tag.clone()),
                depth: snap.depth.saturating_sub(base_depth),
                selected: self.selected == Some(snap.id),
                source_file: meta
                    .map_or_else(String::new, |m| m.source_file.to_string_lossy().to_string()),
                line: meta.map_or(0, |m| m.span.line),
                column: meta.map_or(0, |m| m.span.column),
                end_line: meta.map_or(0, |m| m.span.end_line),
                end_column: meta.map_or(0, |m| m.span.end_column),
                call_site_file: call_file,
                call_site_line: call_line,
                call_site_column: call_col,
                call_site_end_line: call_end_l,
                call_site_end_column: call_end_c,
            });
        }
        rows
    }
}

fn inset_rect(r: LayoutRect, e: [f32; 4]) -> LayoutRect {
    let (top, right, bottom, left) = (e[0].max(0.0), e[1].max(0.0), e[2].max(0.0), e[3].max(0.0));
    LayoutRect {
        x: r.x + left,
        y: r.y + top,
        width: (r.width - left - right).max(0.0),
        height: (r.height - top - bottom).max(0.0),
    }
}

fn outset_rect(r: LayoutRect, e: [f32; 4]) -> LayoutRect {
    let (top, right, bottom, left) = (e[0].max(0.0), e[1].max(0.0), e[2].max(0.0), e[3].max(0.0));
    LayoutRect {
        x: r.x - left,
        y: r.y - top,
        width: (r.width + left + right).max(0.0),
        height: (r.height + top + bottom).max(0.0),
    }
}
