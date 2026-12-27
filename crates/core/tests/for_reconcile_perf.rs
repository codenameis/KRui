#![forbid(unsafe_code)]

use krui_core::{NodeId, PaintScene, ViewTree};
use krui_signals::{ReactiveSession, Signal};
use krui_style::{Color, DamageTrackingMode};
use krui_ui_types::{with_krui_for_source, KruiEqProbe, KruiForKey, KruiForKeyProbe};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, PartialEq)]
struct RowItem {
    id: u32,
    text: String,
    checked: bool,
}

const TEST_CSS: &str = r#"
.scroll { display: flex; flex-direction: column; width: 800px; height: 400px; overflow-y: auto; }
.row { display: flex; flex-direction: row; width: 100%; height: 32px; flex-shrink: 0; background-color: #1e293b; }
.inp { width: 160px; height: 24px; background-color: #0f172a; color: #f8fafc; }
.chk { width: 18px; height: 18px; background-color: #1e293b; }
.col { display: flex; flex-direction: column; width: 200px; height: 200px; }
.item { height: 24px; }
"#;

fn make_initial_rows(count: u32) -> Vec<RowItem> {
    (0..count)
        .map(|id| RowItem {
            id,
            text: format!("val-{id}"),
            checked: id % 2 == 0,
        })
        .collect()
}

fn mount_perf_row(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    row_sig: Signal<RowItem>,
    text_runs: &Rc<Cell<usize>>,
) -> Vec<NodeId> {
    let row =
        tree.create_element_node(parent, "div", None, None, krui_core::ElementRoleFlags::NONE);
    tree.set_element_classes(row, &["row"]);
    let inp = tree.create_element_node(
        Some(row),
        "input",
        None,
        None,
        krui_core::ElementRoleFlags::INPUT,
    );
    tree.set_element_classes(inp, &["inp"]);
    let runs = Rc::clone(text_runs);
    tree.bind_dynamic_text(inp, move || {
        runs.set(runs.get() + 1);
        row_sig.try_with(|it| it.text.clone()).unwrap_or_default()
    });
    let chk = tree.create_element_node(
        Some(row),
        "input",
        None,
        None,
        krui_core::ElementRoleFlags::INPUT,
    );
    tree.set_element_classes(chk, &["chk"]);
    tree.set_checkbox_role(chk);
    tree.bind_checked(chk, move || {
        row_sig.try_with(|it| it.checked).unwrap_or(false)
    });
    vec![row]
}

fn eq_row_item(a: &RowItem, b: &RowItem) -> bool {
    KruiEqProbe(a, b).krui_items_equal()
}

fn key_row_item(it: &RowItem) -> KruiForKey {
    KruiForKeyProbe(&it.id).to_krui_for_key()
}

#[test]
fn for_same_keys_skips_unchanged_items_and_avoids_relayout() {
    let session = ReactiveSession::new();
    session.enter(|| {
        let rows = Signal::new(make_initial_rows(200));
        let text_runs = Rc::new(Cell::new(0_usize));
        let mut tree = ViewTree::new();
        tree.add_author_stylesheet(TEST_CSS);
        tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 32,
        });
        let scroll =
            tree.create_element_node(None, "div", None, None, krui_core::ElementRoleFlags::NONE);
        tree.set_element_classes(scroll, &["scroll"]);
        let runs_clone = Rc::clone(&text_runs);
        tree.mount_for_sliced(
            Some(scroll),
            move |cb| with_krui_for_source(&rows, cb),
            (key_row_item, eq_row_item),
            move |t, p, sig| mount_perf_row(t, p, sig, &runs_clone),
            None,
        );

        let mut scene = PaintScene::new(800, 400, Color::BLACK);
        drop(tree.build_paint_scene_with_damage_into(800, 400, &mut scene));
        let relayout0 = tree.relayout_passes();
        let runs0 = text_runs.get();
        assert_eq!(runs0, 200);

        tree.reset_perf_scene_stats();
        rows.update(|list| {
            for (offset, item) in list.iter_mut().take(10).enumerate() {
                if offset < 8 {
                    item.text = format!("next-{offset}");
                } else {
                    item.checked = !item.checked;
                }
            }
        });

        let (did_relayout1, _dmg1) = tree.build_paint_scene_with_damage_into(800, 400, &mut scene);
        let stats = tree.perf_scene_stats();
        let runs_delta = text_runs.get() - runs0;
        assert!(
            runs_delta <= 10,
            "190 unchanged rows should not re-run closures (ran {runs_delta})"
        );
        assert!(!did_relayout1);
        assert_eq!(
            tree.relayout_passes(),
            relayout0,
            "fixed-size control updates under same-order <for> must cause 0 Taffy relayouts"
        );
        assert!(
            stats.cached_subtree_replays > 0 || stats.culled_subtrees > 100,
            "retained paint cache must not be globally wiped (replays={}, culled={})",
            stats.cached_subtree_replays,
            stats.culled_subtrees
        );
    });
}

fn mount_labeled_row(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    sig: Signal<(u32, &'static str)>,
    mounted_map: &Rc<RefCell<Vec<(u32, NodeId)>>>,
) -> Vec<NodeId> {
    let id_val = sig.with_untracked(|v| v.0);
    let node =
        tree.create_element_node(parent, "div", None, None, krui_core::ElementRoleFlags::NONE);
    tree.set_element_classes(node, &["item"]);
    tree.bind_dynamic_text(node, move || {
        sig.try_with(|v| v.1.to_string()).unwrap_or_default()
    });
    mounted_map.borrow_mut().push((id_val, node));
    vec![node]
}

fn mount_empty_placeholder(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    empty_slot: &Rc<Cell<Option<NodeId>>>,
) -> Vec<NodeId> {
    let empty = tree.create_element_node(
        parent,
        "span",
        None,
        None,
        krui_core::ElementRoleFlags::NONE,
    );
    tree.set_element_classes(empty, &["item"]);
    tree.set_static_text(empty, "EMPTY");
    empty_slot.set(Some(empty));
    vec![empty]
}

#[test]
fn for_sliced_reorder_insert_duplicate_and_remove_preserves_identity_and_order() {
    let session = ReactiveSession::new();
    session.enter(|| {
        let items: Signal<Vec<(u32, &'static str)>> = Signal::new(Vec::new());
        let mounted = Rc::new(RefCell::new(Vec::<(u32, NodeId)>::new()));
        let empty_node = Rc::new(Cell::new(None::<NodeId>));
        let mut tree = ViewTree::new();
        tree.add_author_stylesheet(TEST_CSS);
        let parent =
            tree.create_element_node(None, "div", None, None, krui_core::ElementRoleFlags::NONE);
        tree.set_element_classes(parent, &["col"]);
        let mounted_c = Rc::clone(&mounted);
        let empty_c = Rc::clone(&empty_node);
        tree.mount_for_sliced(
            Some(parent),
            move |cb| with_krui_for_source(&items, cb),
            (
                |it: &(u32, &'static str)| KruiForKeyProbe(&it.0).to_krui_for_key(),
                |a, b| KruiEqProbe(a, b).krui_items_equal(),
            ),
            move |t, p, s| mount_labeled_row(t, p, s, &mounted_c),
            Some(Rc::new(move |t, p| mount_empty_placeholder(t, p, &empty_c))),
        );
        let e0 = empty_node.get().expect("empty mounted initially");
        assert_eq!(tree.node_text(e0).as_deref(), Some("EMPTY"));

        items.set(vec![(1, "A"), (2, "B"), (1, "A2")]);
        assert!(tree.node_text(e0).is_none());
        let initial_nodes = mounted.borrow().clone();
        assert_eq!(initial_nodes.len(), 3);
        drop(tree.build_paint_scene(200, 200));
        let y0 = tree.node_layout(initial_nodes[0].1).expect("y0").y;
        let y1 = tree.node_layout(initial_nodes[1].1).expect("y1").y;
        let y2 = tree.node_layout(initial_nodes[2].1).expect("y2").y;
        assert!(y0 < y1 && y1 < y2);

        items.set(vec![(3, "C"), (2, "B-upd"), (1, "A-fifo")]);
        let all_mounted = mounted.borrow().clone();
        assert_eq!(all_mounted.len(), 4);
        let node_3 = all_mounted[3].1;
        drop(tree.build_paint_scene(200, 200));
        let ny3 = tree.node_layout(node_3).expect("ny3").y;
        let ny2 = tree.node_layout(initial_nodes[1].1).expect("ny2").y;
        let ny1 = tree.node_layout(initial_nodes[0].1).expect("ny1").y;
        assert!(
            ny3 < ny2 && ny2 < ny1,
            "reordered y positions: {ny3}, {ny2}, {ny1}"
        );
        assert_eq!(tree.node_text(initial_nodes[1].1).as_deref(), Some("B-upd"));
        assert_eq!(
            tree.node_text(initial_nodes[0].1).as_deref(),
            Some("A-fifo")
        );
        assert!(tree.node_text(initial_nodes[2].1).is_none());

        items.set(Vec::new());
        let e1 = empty_node.get().expect("empty re-mounted");
        assert_eq!(tree.node_text(e1).as_deref(), Some("EMPTY"));
    });
}
