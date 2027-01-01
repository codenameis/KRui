//! Read-only retained node inspection snapshots for IDE Live Preview Studio overlays.

use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_style::{DisplayMode, LayoutRect};

/// Immutable box-model, class, and computed-style snapshot of one alive `ViewTree` node.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeInspectSnapshot {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub tag: String,
    pub element_id: Option<String>,
    pub classes: Vec<String>,
    pub depth: usize,
    pub world_rect: LayoutRect,
    /// `[top, right, bottom, left]` resolved padding in logical pixels.
    pub padding_edges: [f32; 4],
    /// `[top, right, bottom, left]` border widths in logical pixels.
    pub border_edges: [f32; 4],
    /// `[top, right, bottom, left]` resolved margins in logical pixels.
    pub margin_edges: [f32; 4],
    pub display: DisplayMode,
    pub opacity: f32,
    pub font_size: f32,
    pub text: String,
    pub is_interactive: bool,
}

impl ViewTree {
    /// Returns the topmost visible non-anchor node at logical coordinates `(x, y)`.
    #[must_use]
    pub fn hit_test_any(&self, x: f32, y: f32) -> Option<NodeId> {
        crate::view_tree::hit_test::hit_test_any_node(&self.inner.borrow(), x, y)
    }

    /// Returns a read-only inspection snapshot for `node_id`, or `None` if stale or an anchor.
    #[must_use]
    pub fn inspect_node(&self, node_id: NodeId) -> Option<NodeInspectSnapshot> {
        let inner = self.inner.borrow();
        let depth = compute_element_depth(&inner, node_id);
        build_snapshot(&inner, node_id, depth)
    }

    /// Returns preorder inspection snapshots for all alive non-anchor nodes (flattening anchors).
    #[must_use]
    pub fn inspect_tree(&self) -> Vec<NodeInspectSnapshot> {
        let inner = self.inner.borrow();
        let mut out = Vec::new();
        for &root in inner.dom.roots() {
            collect_tree_snapshots(&inner, root, 0, &mut out);
        }
        out
    }
}

fn compute_element_depth(inner: &ViewTreeInner, node_id: NodeId) -> usize {
    let mut depth = 0_usize;
    let mut cur = inner.node(node_id).and_then(|n| n.parent);
    while let Some(pid) = cur {
        let Some(pnode) = inner.node(pid) else {
            break;
        };
        if !pnode.is_anchor() {
            depth = depth.saturating_add(1);
        }
        cur = pnode.parent;
    }
    depth
}

fn collect_tree_snapshots(
    inner: &ViewTreeInner,
    node_id: NodeId,
    depth: usize,
    out: &mut Vec<NodeInspectSnapshot>,
) {
    let Some(node) = inner.node(node_id) else {
        return;
    };
    if !node.alive() {
        return;
    }
    if node.is_anchor() {
        for &cid in &node.children {
            collect_tree_snapshots(inner, cid, depth, out);
        }
        return;
    }
    if let Some(snap) = build_snapshot(inner, node_id, depth) {
        out.push(snap);
    }
    for &cid in &node.children {
        collect_tree_snapshots(inner, cid, depth.saturating_add(1), out);
    }
}

fn build_snapshot(
    inner: &ViewTreeInner,
    node_id: NodeId,
    depth: usize,
) -> Option<NodeInspectSnapshot> {
    let node = inner.node(node_id)?;
    if !node.alive() || node.is_anchor() {
        return None;
    }
    let classes = node
        .stylo_node
        .map(|sid| inner.style.stylo().element_classes(sid))
        .unwrap_or_default();
    let parent_w = node
        .parent
        .and_then(|pid| inner.node(pid))
        .map_or(node.world_rect.width, |p| p.world_rect.width);
    let pad = node.style.layout.resolve_padding_px(parent_w);
    let border = node.style.layout.effective_border_edges();
    let margin = node
        .style
        .layout
        .effective_margin_dims()
        .resolve_px(parent_w);
    let has_listener = inner
        .listeners(node_id)
        .is_some_and(|l| l.has_interactive_pointer_or_focus());
    let is_interactive = has_listener
        || node.role == SemanticRole::Button
        || node.role.is_focusable()
        || node._tag == "label"
        || node._tag == "summary";
    Some(NodeInspectSnapshot {
        id: node_id,
        parent: node.parent,
        tag: node._tag.to_string(),
        element_id: node.element_id.as_deref().map(ToOwned::to_owned),
        classes,
        depth,
        world_rect: node.world_rect,
        padding_edges: [pad.top, pad.right, pad.bottom, pad.left],
        border_edges: [border.top, border.right, border.bottom, border.left],
        margin_edges: [margin.top, margin.right, margin.bottom, margin.left],
        display: node.style.layout.display,
        opacity: node.style.paint.opacity,
        font_size: node.style.text.font_size,
        text: node.text.clone(),
        is_interactive,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_tree::ElementRoleFlags;

    #[test]
    fn inspect_node_tree_and_hit_test_report_classes_depth_and_box_edges() {
        let mut tree = ViewTree::new();
        tree.add_author_stylesheet(
            ".outer { display: flex; width: 200px; height: 120px; padding: 10px 12px 14px 16px; border: 2px solid #111111; } \
             .inner { width: 80px; height: 40px; margin: 4px 6px 8px 10px; opacity: 0.75; font-size: 15px; }",
        );
        let root = tree.create_element_node(
            None,
            "div",
            Some("root".into()),
            None,
            ElementRoleFlags::NONE,
        );
        tree.set_element_classes(root, &["outer"]);
        let anchor = tree.create_anchor_node(Some(root));
        let btn =
            tree.create_element_node(Some(root), "button", None, None, ElementRoleFlags::BUTTON);
        tree.place_nodes_before_anchor(Some(root), anchor, &[btn]);
        tree.set_element_classes(btn, &["inner", "primary"]);
        tree.set_static_text(btn, "확인");

        drop(tree.build_paint_scene(320, 240));
        let snap = tree.inspect_node(btn).expect("btn snapshot");
        assert_eq!(snap.tag, "button");
        assert_eq!(snap.depth, 1, "anchor must not inflate depth");
        assert_eq!(snap.classes, vec!["inner", "primary"]);
        assert_eq!(snap.margin_edges, [4.0, 6.0, 8.0, 10.0]);
        assert!((snap.opacity - 0.75).abs() < 1e-4);
        assert!((snap.font_size - 15.0).abs() < 1e-4);
        assert_eq!(snap.text, "확인");
        assert!(snap.is_interactive);

        let root_snap = tree.inspect_node(root).expect("root snapshot");
        assert_eq!(root_snap.padding_edges, [10.0, 12.0, 14.0, 16.0]);
        assert_eq!(root_snap.border_edges, [2.0, 2.0, 2.0, 2.0]);

        let tree_rows = tree.inspect_tree();
        assert_eq!(tree_rows.len(), 2);
        assert_eq!(tree_rows[0].id, root);
        assert_eq!(tree_rows[1].id, btn);

        let cx = snap.world_rect.x + snap.world_rect.width * 0.5;
        let cy = snap.world_rect.y + snap.world_rect.height * 0.5;
        assert_eq!(tree.hit_test_any(cx, cy), Some(btn));
        assert!(tree.inspect_node(anchor).is_none());
    }
}
