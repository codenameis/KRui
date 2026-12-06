//! Canvas element picking, Taffy box-model geometry extraction, component-scope gizmo overlays,
//! and bidirectional visual tree synchronization for the preview studio.

use crate::inspector::InspectorNodeMeta;
use crate::overlay_draw::decorate_preview_paint_scene;
use crate::protocol::PreviewOverlayFlags;
use crate::studio_artboard::DiagnosticBannerState;
use krui_compiler::CompileError;
use krui_core::{DrawPrimitive, InspectedNodeInfo, NodeId, PaintScene, ViewTree};
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color, FontFamilyStack};
use krui_text::TextEngine;
use serde::{Deserialize, Serialize};

const HOVER_BORDER_COLOR: Color = Color::rgb(56, 189, 248);
const MARGIN_FILL_COLOR: Color = Color::rgba(249, 115, 22, 46);
const MARGIN_BORDER_COLOR: Color = Color::rgba(249, 115, 22, 180);
const BORDER_FILL_COLOR: Color = Color::rgba(234, 179, 8, 52);
const PADDING_FILL_COLOR: Color = Color::rgba(34, 197, 94, 54);
const CONTENT_FILL_COLOR: Color = Color::rgba(59, 130, 246, 72);
const CONTENT_BORDER_COLOR: Color = Color::rgb(59, 130, 246);
const COMPONENT_SCOPE_BORDER: Color = Color::rgb(168, 85, 247);
const COMPONENT_PILL_BG: Color = Color::rgba(88, 28, 135, 232);
const COMPONENT_PILL_FG: Color = Color::rgb(243, 232, 255);

/// Taffy-resolved box-model edge geometry (`(x, y, width, height)`) for a selected node.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoxModelGeometry {
    /// Innermost content area rectangle inside padding and border.
    pub content_rect: (f32, f32, f32, f32),
    /// Padding box rectangle inside border edges.
    pub padding_rect: (f32, f32, f32, f32),
    /// Outer border box rectangle (`world_rect`).
    pub border_rect: (f32, f32, f32, f32),
    /// Expanded outer margin box rectangle.
    pub margin_rect: (f32, f32, f32, f32),
    /// Resolved padding edges `(top, right, bottom, left)`.
    pub padding: (f32, f32, f32, f32),
    /// Resolved border edges `(top, right, bottom, left)`.
    pub border: (f32, f32, f32, f32),
    /// Authored margin edges `(top, right, bottom, left)`.
    pub margin: (f32, f32, f32, f32),
}

impl BoxModelGeometry {
    /// Computes exact [`BoxModelGeometry`] rings from an inspected node snapshot.
    #[must_use]
    pub fn from_inspected(info: &InspectedNodeInfo) -> Self {
        let r = info.world_rect;
        let border_rect = (r.x, r.y, r.width.max(0.0), r.height.max(0.0));
        let padding_rect = inset_tuple_rect(border_rect, info.border);
        let content_rect = inset_tuple_rect(padding_rect, info.padding);
        let margin_rect = outset_tuple_rect(border_rect, info.margin);
        Self {
            content_rect,
            padding_rect,
            border_rect,
            margin_rect,
            padding: info.padding,
            border: info.border,
            margin: info.margin,
        }
    }
}

/// Compact computed style summary attached to the selected inspector detail payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComputedStyleSummary {
    /// CSS `display` mode keyword.
    pub display: String,
    /// CSS `flex-direction` keyword.
    pub flex_direction: String,
    /// Resolved opacity (`0.0..=1.0`).
    pub opacity: f32,
    /// Resolved solid background RGBA channels.
    pub background_rgba: [u8; 4],
    /// Resolved text RGBA channels.
    pub text_rgba: [u8; 4],
    /// Resolved font size in logical pixels.
    pub font_size: f32,
}

impl ComputedStyleSummary {
    /// Builds a [`ComputedStyleSummary`] from `InspectedNodeInfo`.
    #[must_use]
    pub fn from_inspected(info: &InspectedNodeInfo) -> Self {
        Self {
            display: info.display.clone(),
            flex_direction: info.flex_direction.clone(),
            opacity: info.opacity,
            background_rgba: info.background_color,
            text_rgba: info.text_color,
            font_size: info.font_size,
        }
    }
}

/// One row in the bidirectional visual node hierarchy panel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisualTreeRow {
    /// Structural path key uniquely identifying the node across reloads.
    pub path_key: String,
    /// HTML tag or custom element tag name.
    pub tag: String,
    /// Optional HTML `id` attribute.
    pub element_id: Option<String>,
    /// Visual tree depth (`0` for document roots).
    pub depth: usize,
    /// 1-based source line in the originating `.krui` document.
    pub source_line: u32,
    /// 1-based source column in the originating `.krui` document.
    pub source_column: u32,
    /// Enclosing `<component name="...">` scope if expanded from a component template.
    pub component_scope: Option<String>,
    /// Whether this node is currently selected in the studio inspector.
    pub selected: bool,
    /// Whether the artboard pointer is currently hovering over this node.
    pub hovered: bool,
}

/// Full inspector payload for the currently picked or selected element node.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SelectedNodeDetail {
    /// Structural path key.
    pub path_key: String,
    /// HTML tag name.
    pub tag: String,
    /// Optional HTML `id`.
    pub element_id: Option<String>,
    /// Applied CSS class names.
    pub classes: Vec<String>,
    /// 1-based `.krui` source line.
    pub source_line: u32,
    /// 1-based `.krui` source column.
    pub source_column: u32,
    /// Enclosing `<component name="...">` scope, if any.
    pub component_scope: Option<String>,
    /// Reactive `{...}` binding paths referenced on this element.
    pub binding_paths: Vec<String>,
    /// Computed Taffy box-model rectangles and edge thicknesses.
    pub box_model: BoxModelGeometry,
    /// Computed display, typography, and paint colors.
    pub computed_style: ComputedStyleSummary,
}

/// Mutable picking & selection state shared between the artboard canvas and visual tree panel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StudioInspectorState {
    /// When `true`, canvas clicks pick elements rather than activating app buttons.
    pub pick_mode: bool,
    /// Currently hovered live `NodeId`.
    pub hovered_node: Option<NodeId>,
    /// Currently selected live `NodeId`.
    pub selected_node: Option<NodeId>,
    /// Structural `path_key` retained across DOM remounts to keep selection synchronized.
    pub selected_path_key: Option<String>,
}

impl StudioInspectorState {
    /// Enables or disables canvas element pick mode.
    pub fn set_pick_mode(&mut self, enabled: bool) {
        self.pick_mode = enabled;
        if !enabled {
            self.hovered_node = None;
        }
    }

    /// Updates hover highlight from artboard-local `(x, y)` coordinates via `ViewTree::hit_test_preview_node`.
    pub fn hover_at(&mut self, tree: &ViewTree, x: f32, y: f32) -> Option<NodeId> {
        let hit = tree.hit_test_preview_node(x, y);
        self.hovered_node = hit;
        hit
    }

    /// Picks and selects the topmost node at artboard-local `(x, y)` coordinates.
    pub fn pick_at(&mut self, tree: &ViewTree, x: f32, y: f32) -> Option<NodeId> {
        let hit = tree.hit_test_preview_node(x, y);
        self.selected_node = hit;
        self.selected_path_key = hit.and_then(|nid| tree.node_preview_path_key(nid));
        hit
    }

    /// Selects a node from the visual tree panel by its structural `path_key`.
    pub fn select_by_path_key(&mut self, tree: &ViewTree, path_key: Option<&str>) -> bool {
        let Some(target) = path_key.filter(|s| !s.is_empty()) else {
            self.selected_node = None;
            self.selected_path_key = None;
            return false;
        };
        let nodes = tree.inspect_nodes();
        if let Some(found) = nodes.iter().find(|n| n.path_key == target) {
            self.selected_node = Some(found.id);
            self.selected_path_key = Some(found.path_key.clone());
            return true;
        }
        self.selected_node = None;
        self.selected_path_key = Some(target.to_string());
        false
    }

    /// Rebinds `selected_node` after a full DOM remount using the preserved `selected_path_key`.
    pub fn rebind_after_reload(&mut self, tree: &ViewTree) {
        self.hovered_node = None;
        let Some(path) = self.selected_path_key.as_deref() else {
            self.selected_node = None;
            return;
        };
        let nodes = tree.inspect_nodes();
        self.selected_node = nodes.iter().find(|n| n.path_key == path).map(|n| n.id);
        if self.selected_node.is_none() {
            self.selected_path_key = None;
        }
    }

    /// Produces visual tree rows synchronized with current selection and hover state.
    #[must_use]
    pub fn build_visual_tree(
        &self,
        tree: &ViewTree,
        doc_meta: &[InspectorNodeMeta],
    ) -> Vec<VisualTreeRow> {
        let flat_meta = flatten_doc_meta(doc_meta);
        tree.inspect_nodes()
            .into_iter()
            .map(|n| {
                let matched = match_node_meta(&n, &flat_meta);
                let selected = self.selected_node == Some(n.id)
                    || self.selected_path_key.as_deref() == Some(n.path_key.as_str());
                VisualTreeRow {
                    path_key: n.path_key,
                    tag: n.tag,
                    element_id: n.element_id,
                    depth: n.depth,
                    source_line: n.source_line,
                    source_column: n.source_column,
                    component_scope: matched.and_then(|m| m.component_scope.clone()),
                    selected,
                    hovered: self.hovered_node == Some(n.id),
                }
            })
            .collect()
    }

    /// Returns detailed box-model, source-span, scope, and style info for the selected node.
    #[must_use]
    pub fn selected_detail(
        &self,
        tree: &ViewTree,
        doc_meta: &[InspectorNodeMeta],
    ) -> Option<SelectedNodeDetail> {
        let nodes = tree.inspect_nodes();
        let node = nodes.iter().find(|n| {
            self.selected_node == Some(n.id)
                || self.selected_path_key.as_deref() == Some(n.path_key.as_str())
        })?;
        let flat_meta = flatten_doc_meta(doc_meta);
        let matched = match_node_meta(node, &flat_meta);
        Some(SelectedNodeDetail {
            path_key: node.path_key.clone(),
            tag: node.tag.clone(),
            element_id: node.element_id.clone(),
            classes: node.tokens.clone(),
            source_line: node.source_line,
            source_column: node.source_column,
            component_scope: matched.and_then(|m| m.component_scope.clone()),
            binding_paths: matched.map(|m| m.binding_paths.clone()).unwrap_or_default(),
            box_model: BoxModelGeometry::from_inspected(node),
            computed_style: ComputedStyleSummary::from_inspected(node),
        })
    }
}

/// Stateful studio overlay painter caching a `TextEngine` across frames.
#[derive(Default)]
pub struct StudioOverlayPainter {
    text_engine: Option<TextEngine>,
}

impl StudioOverlayPainter {
    /// Draws active hover/selection box-model gizmos and optional diagnostic banner onto `scene`.
    pub fn draw(
        &mut self,
        tree: &ViewTree,
        doc_meta: &[InspectorNodeMeta],
        inspector: &StudioInspectorState,
        banner: Option<&DiagnosticBannerState>,
        scene: &mut PaintScene,
    ) {
        if inspector.hovered_node.is_none()
            && inspector.selected_node.is_none()
            && inspector.selected_path_key.is_none()
            && banner.is_none()
        {
            return;
        }
        let te = self.text_engine.get_or_insert_with(TextEngine::new);
        draw_studio_overlays(tree, doc_meta, inspector, banner, scene, te);
    }
}

/// Appends hover highlight, Taffy box-model rings (`margin`/`border`/`padding`/`content`),
/// `component_scope` gizmo border, and non-destructive diagnostic banner onto `scene`.
pub fn draw_studio_overlays(
    tree: &ViewTree,
    doc_meta: &[InspectorNodeMeta],
    inspector: &StudioInspectorState,
    banner: Option<&DiagnosticBannerState>,
    scene: &mut PaintScene,
    text_engine: &mut TextEngine,
) {
    let nodes = tree.inspect_nodes();
    if let Some(hovered_id) = inspector.hovered_node {
        if inspector.selected_node != Some(hovered_id) {
            if let Some(hov) = nodes.iter().find(|n| n.id == hovered_id) {
                push_overlay_box(scene, hov.world_rect, Color::TRANSPARENT, HOVER_BORDER_COLOR, 1.5);
            }
        }
    }
    if let Some(detail) = inspector.selected_detail(tree, doc_meta) {
        draw_selected_box_gizmo(scene, text_engine, &detail);
    }
    if let Some(b) = banner {
        let err = CompileError::new(b.line as usize, b.column as usize, b.message.clone())
            .with_file(std::path::PathBuf::from(&b.file));
        decorate_preview_paint_scene(
            scene,
            text_engine,
            &[],
            Some(&err),
            PreviewOverlayFlags::default(),
            None,
            tree.relayout_passes(),
            0,
        );
    }
}

fn draw_selected_box_gizmo(
    scene: &mut PaintScene,
    text_engine: &mut TextEngine,
    detail: &SelectedNodeDetail,
) {
    let bm = detail.box_model;
    push_overlay_box(scene, tuple_to_rect(bm.margin_rect), MARGIN_FILL_COLOR, MARGIN_BORDER_COLOR, 1.0);
    push_overlay_box(scene, tuple_to_rect(bm.border_rect), BORDER_FILL_COLOR, Color::TRANSPARENT, 0.0);
    push_overlay_box(scene, tuple_to_rect(bm.padding_rect), PADDING_FILL_COLOR, Color::TRANSPARENT, 0.0);
    push_overlay_box(scene, tuple_to_rect(bm.content_rect), CONTENT_FILL_COLOR, CONTENT_BORDER_COLOR, 1.5);

    if let Some(scope) = &detail.component_scope {
        let br = tuple_to_rect(bm.border_rect);
        push_overlay_box(scene, br, Color::TRANSPARENT, COMPONENT_SCOPE_BORDER, 2.0);
        let label = format!("<{scope}> {}:{}", detail.source_line, detail.source_column);
        let pill_y = if br.y >= 22.0 { br.y - 20.0 } else { br.y + 2.0 };
        let pill_rect = LayoutRect {
            x: br.x.max(2.0),
            y: pill_y,
            width: 180.0,
            height: 18.0,
        };
        push_overlay_box(scene, pill_rect, COMPONENT_PILL_BG, COMPONENT_SCOPE_BORDER, 1.0);
        let shaped = text_engine.shape_and_rasterize_with_scale(
            &label,
            11.0,
            1.2,
            600,
            FontFamilyStack::default(),
            COMPONENT_PILL_FG,
            Some(172.0),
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
            color: COMPONENT_PILL_FG,
            glyphs: shaped.glyphs,
        });
    }
}

fn push_overlay_box(
    scene: &mut PaintScene,
    rect: LayoutRect,
    background_color: Color,
    border_color: Color,
    border_width: f32,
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
        border_radius: 0.0,
        corner_radii: [0.0; 4],
        box_shadow: None,
        backdrop_blur_px: 0.0,
    });
}

fn flatten_doc_meta(roots: &[InspectorNodeMeta]) -> Vec<&InspectorNodeMeta> {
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

fn match_node_meta<'a>(
    node: &InspectedNodeInfo,
    flat: &[&'a InspectorNodeMeta],
) -> Option<&'a InspectorNodeMeta> {
    if node.source_line > 0 {
        if let Some(m) = flat.iter().copied().find(|m| {
            m.source_line == node.source_line
                && m.source_column == node.source_column
                && m.tag == node.tag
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

fn inset_tuple_rect(r: (f32, f32, f32, f32), e: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    let (top, right, bottom, left) = e;
    (
        r.0 + left.max(0.0),
        r.1 + top.max(0.0),
        (r.2 - left.max(0.0) - right.max(0.0)).max(0.0),
        (r.3 - top.max(0.0) - bottom.max(0.0)).max(0.0),
    )
}

fn outset_tuple_rect(r: (f32, f32, f32, f32), e: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    let (top, right, bottom, left) = e;
    (
        r.0 - left.max(0.0),
        r.1 - top.max(0.0),
        (r.2 + left.max(0.0) + right.max(0.0)).max(0.0),
        (r.3 + top.max(0.0) + bottom.max(0.0)).max(0.0),
    )
}

const fn tuple_to_rect(r: (f32, f32, f32, f32)) -> LayoutRect {
    LayoutRect {
        x: r.0,
        y: r.1,
        width: r.2,
        height: r.3,
    }
}
