use super::*;
use crate::MockDomBackend;

#[test]
fn batched_fifo_preserves_svg_insert_validation_and_anchor_unmount_siblings() {
    let mut tree = WebDomTree::new_batched();
    let root = tree.create_html_element(None, "div");
    let other = tree.create_html_element(None, "div");
    let svg = tree.create_html_element(Some(root), "svg");
    let anchor = tree.create_anchor_node(Some(root));
    let sibling = tree.create_html_element(Some(root), "span");
    tree.place_dom_nodes_before_anchor(Some(root), anchor, &[sibling]);

    // Mismatched anchor parent must reject without mutating logical tree state (#3).
    assert!(!tree.insert_node_in_tree(Some(other), sibling, Some(anchor)));
    assert_eq!(
        tree.inner
            .borrow()
            .nodes
            .get(&sibling)
            .and_then(|m| m.parent),
        Some(root)
    );

    // Queue set_text("") then set_svg_template on the same node in one turn (#3 FIFO).
    tree.set_static_text(svg, "");
    let tpl = krui_ui_types::parse_svg_markup_to_template(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'></svg>",
    )
    .expect("valid svg template");
    tree.set_node_svg_template(svg, tpl.clone());
    assert!(tree.flush_dom_batch() > 0);
    let has_svg = tree.with_backend_ref(|b| {
        b.as_any()
            .and_then(|a| a.downcast_ref::<BatchedDomBackend<MockDomBackend>>())
            .and_then(|batched| batched.inner().node(svg))
            .is_some_and(|n| n.svg_template.as_ref() == Some(&tpl))
    });
    assert!(has_svg, "FIFO flush must keep SVG template after set_text");

    // Unmounting anchor under surviving parent removes anchor-mounted sibling (#1).
    tree.unmount_dom_node(anchor);
    assert!(tree.flush_dom_batch() > 0);
    let sibling_alive = tree.with_backend_ref(|b| {
        b.as_any()
            .and_then(|a| a.downcast_ref::<BatchedDomBackend<MockDomBackend>>())
            .is_some_and(|batched| batched.inner().node(sibling).is_some())
    });
    assert!(!sibling_alive, "anchor-mounted sibling must be detached");
}
