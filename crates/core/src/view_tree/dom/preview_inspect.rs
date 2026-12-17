//! Node inspection snapshot (`InspectedNodeInfo`) and source-span helpers (`#[cfg(feature = "preview")]`).

use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_style::{DisplayMode, Edges, FlexDirection};

/// Snapshot of an alive node in the `ViewTree` for `krui serve` (`inspect_tree`) and debug overlays.
#[derive(Clone, Debug, PartialEq)]
pub struct InspectedNodeInfo {
    /// Generational node handle (`NodeId`).
    pub id: NodeId,
    /// HTML tag name (`"div"`, `"input"`, `"button"`).
    pub tag: String,
    /// Optional HTML `id="..."` attribute.
    pub element_id: Option<String>,
    /// Structural path key (`"root/0:div/1:input"`).
    pub path_key: String,
    /// Tree depth (`0` for root elements).
    pub depth: usize,
    /// Computed world-space layout rectangle (`x`, `y`, `width`, `height`).
    pub world_rect: krui_layout::LayoutRect,
    /// Current text content.
    pub text: String,
    /// Whether this node is interactive (button or text input) for `hit` overlay visualization.
    pub is_interactive: bool,
    /// 1-based source line of the originating `.krui` opening tag (`0` if unknown).
    pub source_line: u32,
    /// 1-based source column of the originating `.krui` opening tag (`0` if unknown).
    pub source_column: u32,
    /// 1-based closing line covering `</tag>` or `/>` (`0` if unknown).
    pub end_line: u32,
    /// 1-based exclusive closing UTF-16 column after `>` (`0` if unknown).
    pub end_column: u32,
    /// Normalized originating `.krui` file path, when known.
    pub source_file: Option<String>,
    /// Computed padding `(top, right, bottom, left)` in logical pixels.
    pub padding: (f32, f32, f32, f32),
    /// Resolved or authored margin `(top, right, bottom, left)` in logical pixels.
    pub margin: (f32, f32, f32, f32),
    /// Resolved or authored border width `(top, right, bottom, left)` in logical pixels.
    pub border: (f32, f32, f32, f32),
    /// Computed CSS `display` keyword (`"flex"`, `"grid"`, `"block"`, etc.).
    pub display: String,
    /// Computed CSS `flex-direction` keyword (`"row"` or `"column"`).
    pub flex_direction: String,
    /// Computed box opacity (`0.0..=1.0`).
    pub opacity: f32,
    /// Computed solid background RGBA channels.
    pub background_color: [u8; 4],
    /// Computed text RGBA channels.
    pub text_color: [u8; 4],
    /// Computed font size in logical pixels.
    pub font_size: f32,
    /// Deduplicated `--krui-*` / app token names bound on this node.
    pub tokens: Vec<String>,
}

impl ViewTree {
    /// Returns a pre-order list of all alive non-anchor nodes for `inspect_tree` and debug overlays.
    pub fn inspect_nodes(&self) -> Vec<InspectedNodeInfo> {
        let inner = self.inner.borrow();
        let mut out = Vec::new();
        for &root_id in inner.dom.roots() {
            collect_inspected_nodes(&inner, root_id, 0, &mut out);
        }
        out
    }

    /// Hit-tests any visible non-anchor node at logical canvas coordinates `(x, y)` for studio picking.
    pub fn hit_test_preview_node(&self, x: f32, y: f32) -> Option<NodeId> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        crate::view_tree::input::hit_test::hit_test_any_node(&self.inner.borrow(), x, y)
    }

    /// Sets the 1-based `.krui` source line and column on `node_id` (`#[cfg(feature = "preview")]`).
    pub fn set_node_source_span(&mut self, node_id: NodeId, line: u32, column: u32) {
        self.set_node_source_span_full(node_id, None, line, column, 0, 0);
    }

    /// Sets the full originating `.krui` source span on `node_id` (`#[cfg(any(feature = "preview", feature = "studio-host"))]`).
    #[expect(
        clippy::too_many_arguments,
        reason = "Public preview span setter mirrors flat 1-based source coordinates"
    )]
    pub fn set_node_source_span_full(
        &mut self,
        node_id: NodeId,
        file: Option<&str>,
        line: u32,
        column: u32,
        end_line: u32,
        end_column: u32,
    ) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_none() {
            return;
        }
        let is_empty =
            file.is_none() && line == 0 && column == 0 && end_line == 0 && end_column == 0;
        let meta = &mut inner.dom.sparse_mut().preview_meta;
        if is_empty {
            let remove_entry = if let Some(entry) = meta.get_mut(&node_id) {
                entry.source_span = None;
                entry.path_key.is_empty()
            } else {
                false
            };
            if remove_entry {
                meta.remove(&node_id);
            }
            return;
        }
        meta.entry(node_id).or_default().source_span = Some(Box::new(
            crate::view_tree::sparse_tables::PreviewSourceSpan {
                file: file.map(str::to_owned),
                line,
                column,
                end_line,
                end_column,
            },
        ));
    }
}

fn format_display_mode(mode: DisplayMode) -> &'static str {
    match mode {
        DisplayMode::Flex => "flex",
        DisplayMode::InlineFlex => "inline-flex",
        DisplayMode::Grid => "grid",
        DisplayMode::InlineGrid => "inline-grid",
        DisplayMode::Block => "block",
        DisplayMode::Inline => "inline",
        DisplayMode::InlineBlock => "inline-block",
        DisplayMode::Contents => "contents",
        DisplayMode::None => "none",
    }
}

fn format_flex_direction(dir: FlexDirection) -> &'static str {
    match dir {
        FlexDirection::Row => "row",
        FlexDirection::Column => "column",
    }
}

fn resolve_inspected_edges(
    taffy_node: Option<krui_layout::LayoutNodeId>,
    authored: Edges,
    resolved_fn: impl FnOnce(krui_layout::LayoutNodeId) -> [f32; 4],
) -> (f32, f32, f32, f32) {
    if let Some(tn) = taffy_node {
        let r = resolved_fn(tn);
        if r != [0.0; 4] || authored == Edges::default() {
            return (r[0], r[1], r[2], r[3]);
        }
    }
    (authored.top, authored.right, authored.bottom, authored.left)
}

fn collect_inspected_node_tokens(inner: &ViewTreeInner, node_id: NodeId) -> Vec<String> {
    inner
        .node(node_id)
        .and_then(|n| n.stylo_node)
        .map(|sid| inner.style.stylo().element_classes(sid))
        .unwrap_or_default()
}

fn collect_inspected_nodes(
    inner: &ViewTreeInner,
    node_id: NodeId,
    depth: usize,
    out: &mut Vec<InspectedNodeInfo>,
) {
    let Some(node) = inner.node(node_id) else {
        return;
    };
    let next_depth = if node.is_anchor() {
        depth
    } else {
        let padding = resolve_inspected_edges(node.taffy_node, node.style.layout.padding, |tn| {
            inner.layout_engine.resolved_padding(tn)
        });
        let authored_border = node.style.paint.effective_border_edges(&node.style.layout);
        let border = resolve_inspected_edges(node.taffy_node, authored_border, |tn| {
            inner.layout_engine.resolved_border(tn)
        });
        let mar = node.style.layout.margin;
        let bg = node.style.paint.background_color;
        let tc = node.style.paint.text_color;
        let meta = inner.dom.sparse().preview_meta.get(&node_id);
        let span = meta.and_then(|m| m.source_span.as_deref());
        out.push(InspectedNodeInfo {
            id: node.id,
            tag: node._tag.to_string(),
            element_id: node.element_id.as_deref().map(str::to_string),
            path_key: meta.map(|m| m.path_key.clone()).unwrap_or_default(),
            depth,
            world_rect: node.world_rect,
            text: node.text.clone(),
            is_interactive: node.role == SemanticRole::Button || node.role.is_focusable(),
            source_line: span.map_or(0, |s| s.line),
            source_column: span.map_or(0, |s| s.column),
            end_line: span.map_or(0, |s| s.end_line),
            end_column: span.map_or(0, |s| s.end_column),
            source_file: span.and_then(|s| s.file.clone()),
            padding,
            margin: (mar.top, mar.right, mar.bottom, mar.left),
            border,
            display: format_display_mode(node.style.layout.display).to_string(),
            flex_direction: format_flex_direction(node.style.layout.flex_direction).to_string(),
            opacity: node.style.paint.opacity,
            background_color: [bg.r, bg.g, bg.b, bg.a],
            text_color: [tc.r, tc.g, tc.b, tc.a],
            font_size: node.style.text.font_size,
            tokens: collect_inspected_node_tokens(inner, node_id),
        });
        depth + 1
    };
    for &child_id in &node.children {
        collect_inspected_nodes(inner, child_id, next_depth, out);
    }
}
