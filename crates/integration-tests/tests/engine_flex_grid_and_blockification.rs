//! Engine regression suite: flex centering, flex item blockification, grid `1fr 1fr`, and paint-only zero-relayout.

#![forbid(unsafe_code)]

use krui_core::{ElementRoleFlags, ViewTree};
use krui_style::LayoutRect;
use krui_ui_types::NodeId;

fn elem(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    tag: &'static str,
    classes: &[&str],
) -> NodeId {
    let id = tree.create_element_node(parent, tag, None, None, ElementRoleFlags::NONE);
    tree.set_element_classes(id, classes);
    id
}

fn assert_approx(actual: f32, expected: f32, tol: f32, ctx: &str) {
    assert!(
        (actual - expected).abs() <= tol,
        "{ctx}: actual={actual:.2}, expected={expected:.2} (diff={:.2}, tol={tol})",
        (actual - expected).abs()
    );
}

fn assert_centered(outer: LayoutRect, inner: LayoutRect, label: &str) {
    assert_approx(
        inner.x + inner.width * 0.5,
        outer.x + outer.width * 0.5,
        0.5,
        &format!("{label} center_x"),
    );
    assert_approx(
        inner.y + inner.height * 0.5,
        outer.y + outer.height * 0.5,
        0.5,
        &format!("{label} center_y"),
    );
}

#[test]
fn flex_row_col_centering_and_inline_item_blockification() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .stage { display: flex; flex-direction: column; gap: 10px; width: 400px; }
        .row-box {
            display: flex; flex-direction: row;
            align-items: center; justify-content: center;
            width: 200px; height: 80px; flex-shrink: 0;
        }
        .col-box {
            display: flex; flex-direction: column;
            align-items: center; justify-content: center;
            width: 160px; height: 100px; flex-shrink: 0;
        }
        .inline-pill { width: 64px; height: 24px; background-color: #3b82f6; }
        "#,
    );
    let stage = elem(&mut tree, None, "div", &["stage"]);
    let row = elem(&mut tree, Some(stage), "div", &["row-box"]);
    let row_span = elem(&mut tree, Some(row), "span", &["inline-pill"]);
    let col = elem(&mut tree, Some(stage), "div", &["col-box"]);
    let col_span = elem(&mut tree, Some(col), "span", &["inline-pill"]);

    drop(tree.build_paint_scene(400, 300));
    let row_r = tree.node_layout(row).expect("row layout");
    let row_sr = tree.node_layout(row_span).expect("row span layout");
    assert_approx(row_sr.width, 64.0, 0.5, "blockified span width");
    assert_approx(row_sr.height, 24.0, 0.5, "blockified span height");
    assert_centered(row_r, row_sr, "row");

    let col_r = tree.node_layout(col).expect("col layout");
    let col_sr = tree.node_layout(col_span).expect("col span layout");
    assert_approx(col_sr.width, 64.0, 0.5, "col blockified span width");
    assert_approx(col_sr.height, 24.0, 0.5, "col blockified span height");
    assert_centered(col_r, col_sr, "col");
}

#[test]
fn grid_two_equal_fr_tracks_and_color_only_update_skips_relayout() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .grid { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; width: 210px; height: 80px; }
        .cell { height: 40px; background-color: #1e293b; }
        .cell.alt { background-color: #22c55e; }
        "#,
    );
    let grid = elem(&mut tree, None, "div", &["grid"]);
    let c0 = elem(&mut tree, Some(grid), "div", &["cell"]);
    let c1 = elem(&mut tree, Some(grid), "div", &["cell"]);

    drop(tree.build_paint_scene(300, 120));
    let r0 = tree.node_layout(c0).expect("c0 layout");
    let r1 = tree.node_layout(c1).expect("c1 layout");
    assert_approx(r0.width, 100.0, 0.5, "left 1fr track");
    assert_approx(r1.width, 100.0, 0.5, "right 1fr track");
    assert_approx(r1.x - (r0.x + r0.width), 10.0, 0.5, "grid column gap");

    let relayouts_before = tree.relayout_passes();
    tree.set_element_classes(c1, &["cell", "alt"]);
    let (_scene, did_relayout) = tree.build_paint_scene(300, 120);
    assert!(!did_relayout, "color-only class change must not relayout");
    assert_eq!(tree.relayout_passes(), relayouts_before);
}
