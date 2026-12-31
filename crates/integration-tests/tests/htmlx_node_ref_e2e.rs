#![cfg(test)]
//! E2E verification for `.htmlx` `ref="name"` -> `ui::NodeRef` imperative command handles (U5).

mod support_node_ref {
    pub mod ref_form;
}

use krui::NodeCommand;
use krui_native::TestHarness;
use krui_web::{DomNodeId, MockDomBackend, WebDomTree, WebDomTreeBridge};
use std::sync::Arc;
use support_node_ref::ref_form::RefForm;
use ui::{ManualAsyncBridge, RuntimeHandle, UiTurnDriver};

fn find_mock_by_class(mock: &MockDomBackend, root: DomNodeId, cls: &str) -> Option<DomNodeId> {
    let node = mock.node(root)?;
    if node.classes.iter().any(|c| c == cls) {
        return Some(root);
    }
    for &child in &node.children {
        if let Some(found) = find_mock_by_class(mock, child, cls) {
            return Some(found);
        }
    }
    None
}

fn with_mock_ref<R>(tree: &WebDomTree, f: impl FnOnce(&MockDomBackend) -> R) -> R {
    tree.with_backend_ref(|b| {
        let mock = b
            .inner_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        f(mock)
    })
}

fn with_mock_mut<R>(tree: &mut WebDomTree, f: impl FnOnce(&mut MockDomBackend) -> R) -> R {
    let mut ids_and_fn = Some(f);
    // Dispatch through inner backend directly for unbatched MockDomBackend, or queue via click.
    tree.with_backend_mut(|b| {
        let mock = b
            .as_any_mut()
            .and_then(|a| a.downcast_mut::<MockDomBackend>())
            .expect("MockDomBackend");
        ids_and_fn.take().expect("fn")(mock)
    })
}

#[test]
fn node_ref_focus_select_all_and_hidden_noop_native() {
    let bridge = Arc::new(ManualAsyncBridge::new());
    let mut harness = TestHarness::<RefForm, ()>::mount_with_bridge(&(), bridge);
    harness.tree_mut().add_author_stylesheet(
        ".scroll-box { overflow-y: auto; height: 80px; width: 200px; } \
         .spacer { height: 220px; width: 100px; } \
         .target-input { height: 24px; width: 120px; }",
    );
    harness.layout(240, 240);

    let email = harness.find_nodes_by_class("email-input")[0];
    let seed_btn = harness.find_nodes_by_class("seed-btn")[0];
    let focus_email_btn = harness.find_nodes_by_class("focus-email-btn")[0];
    let focus_hidden_btn = harness.find_nodes_by_class("focus-hidden-btn")[0];
    let reveal_only_btn = harness.find_nodes_by_class("reveal-only-btn")[0];

    assert!(harness.tree_mut().dispatch_click_node(seed_btn));
    assert!(harness.flush_turn());
    assert!(harness.tree_mut().dispatch_click_node(focus_email_btn));
    assert!(harness.flush_turn());
    assert_eq!(harness.tree().focused_node_id(), Some(email));
    assert_eq!(
        harness.tree().selected_text().as_deref(),
        Some("hello@krui.dev")
    );

    // Command queued while unmounted must be dropped and must NOT leak onto a later reveal.
    assert!(harness.tree_mut().dispatch_click_node(focus_hidden_btn));
    assert!(harness.flush_turn());
    assert_eq!(harness.tree().focused_node_id(), Some(email));
    assert!(harness.tree_mut().dispatch_click_node(reveal_only_btn));
    assert!(harness.flush_turn());
    assert_eq!(harness.tree().focused_node_id(), Some(email));
}

#[test]
fn node_ref_same_turn_class_unhide_and_standalone_select_native() {
    let bridge = Arc::new(ManualAsyncBridge::new());
    let mut harness = TestHarness::<RefForm, ()>::mount_with_bridge(&(), bridge);
    harness.tree_mut().add_author_stylesheet(
        ".hidden-panel { display: none; } \
         .scroll-box { overflow-y: auto; height: 80px; width: 200px; } \
         .spacer { height: 220px; width: 100px; } \
         .fixed-box { position: fixed; top: 300px; left: 0px; width: 40px; height: 20px; } \
         .target-input { height: 24px; width: 120px; }",
    );
    harness.layout(240, 240);

    let panel_input = harness.find_nodes_by_class("panel-input")[0];
    let seed_btn = harness.find_nodes_by_class("seed-btn")[0];
    let select_only_btn = harness.find_nodes_by_class("select-only-btn")[0];
    let touch_hidden_btn = harness.find_nodes_by_class("touch-hidden-panel-btn")[0];
    let open_panel_btn = harness.find_nodes_by_class("open-panel-btn")[0];

    // Hidden node cannot be focused or selected via NodeRef.
    assert!(harness.tree_mut().dispatch_click_node(seed_btn));
    assert!(harness.flush_turn());
    assert!(harness.tree_mut().dispatch_click_node(touch_hidden_btn));
    assert!(harness.flush_turn());
    assert_eq!(harness.tree().focused_node_id(), None);
    assert_eq!(harness.tree().selected_text(), None);

    // Same-turn removal of `.hidden-panel` (`display: none`) lets `focus()` + `select_all()` succeed.
    assert!(harness.tree_mut().dispatch_click_node(open_panel_btn));
    assert!(harness.flush_turn());
    assert_eq!(harness.tree().focused_node_id(), Some(panel_input));
    assert_eq!(
        harness.tree().selected_text().as_deref(),
        Some("ready-panel")
    );

    // Standalone `select_all()` on `email` WITHOUT `focus()` clears `panel_input` selection
    // and exposes `email` via `selected_text()` even while `select_only_btn` has focus.
    assert!(harness.tree_mut().set_focus_to_node(select_only_btn));
    assert!(harness.tree_mut().dispatch_click_node(select_only_btn));
    assert!(harness.flush_turn());
    assert_eq!(harness.tree().focused_node_id(), Some(select_only_btn));
    assert_eq!(
        harness.tree().node_selection_anchor_char_idx(panel_input),
        None
    );
    assert_eq!(
        harness.tree().selected_text().as_deref(),
        Some("hello@krui.dev")
    );
}

#[test]
fn node_ref_fixed_element_does_not_scroll_container_native() {
    let bridge = Arc::new(ManualAsyncBridge::new());
    let mut harness = TestHarness::<RefForm, ()>::mount_with_bridge(&(), bridge);
    harness.tree_mut().add_author_stylesheet(
        ".hidden-panel { display: none; } \
         .scroll-box { overflow-y: auto; height: 80px; width: 200px; } \
         .spacer { height: 220px; width: 100px; } \
         .fixed-box { position: fixed; top: 300px; left: 0px; width: 40px; height: 20px; } \
         .target-input { height: 24px; width: 120px; }",
    );
    harness.layout(240, 240);

    let scroll_box = harness.find_nodes_by_class("scroll-box")[0];
    let reveal_focus_btn = harness.find_nodes_by_class("reveal-focus-btn")[0];
    let scroll_fixed_btn = harness.find_nodes_by_class("scroll-fixed-btn")[0];
    assert!(harness.tree_mut().dispatch_click_node(reveal_focus_btn));
    assert!(harness.flush_turn());
    harness.layout(240, 240);
    let scrolled_y = harness.tree().node_scroll_y(scroll_box).unwrap_or(0.0);
    assert!(scrolled_y > 0.0);
    assert!(harness.tree_mut().dispatch_click_node(scroll_fixed_btn));
    assert!(harness.flush_turn());
    assert_eq!(harness.tree().node_scroll_y(scroll_box), Some(scrolled_y));
}

#[test]
fn node_ref_same_turn_reveal_focus_and_scroll_native() {
    let bridge = Arc::new(ManualAsyncBridge::new());
    let mut harness = TestHarness::<RefForm, ()>::mount_with_bridge(&(), bridge);
    harness.tree_mut().add_author_stylesheet(
        ".scroll-box { overflow-y: auto; height: 80px; width: 200px; } \
         .spacer { height: 220px; width: 100px; } \
         .target-input { height: 24px; width: 120px; }",
    );
    harness.layout(240, 240);

    let scroll_box = harness.find_nodes_by_class("scroll-box")[0];
    let reveal_focus_btn = harness.find_nodes_by_class("reveal-focus-btn")[0];
    assert!(harness.tree_mut().dispatch_click_node(reveal_focus_btn));
    assert!(harness.flush_turn());
    harness.layout(240, 240);

    let target = harness.find_nodes_by_class("target-input")[0];
    assert_eq!(harness.tree().focused_node_id(), Some(target));
    let scroll_y = harness.tree().node_scroll_y(scroll_box).unwrap_or(0.0);
    assert!(
        scroll_y > 0.0,
        "expected scroll_into_view to scroll .scroll-box down, got {scroll_y}"
    );
}

#[test]
fn node_ref_records_commands_fifo_web_mock_and_batched() {
    // 1. Direct MockDomBackend
    let runtime = RuntimeHandle::new(Arc::new(ManualAsyncBridge::new()));
    let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let mut driver = UiTurnDriver::<RefForm, ()>::new(runtime);
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        driver.mount_with_bridge(&mut bridge, &());
    }
    let (email, focus_email_btn, focus_hidden_btn, reveal_only_btn) = with_mock_ref(&tree, |m| {
        let root = m.roots()[0];
        (
            find_mock_by_class(m, root, "email-input").expect("email-input"),
            find_mock_by_class(m, root, "focus-email-btn").expect("focus-email-btn"),
            find_mock_by_class(m, root, "focus-hidden-btn").expect("focus-hidden-btn"),
            find_mock_by_class(m, root, "reveal-only-btn").expect("reveal-only-btn"),
        )
    });
    with_mock_mut(&mut tree, |m| m.dispatch_click(focus_email_btn));
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        assert!(driver.flush_turn_with_bridge(&mut bridge, &()));
    }
    with_mock_ref(&tree, |m| {
        assert_eq!(m.focused_node, Some(email));
        assert_eq!(m.last_selected_all, Some(email));
        assert_eq!(
            m.executed_commands,
            vec![(email, NodeCommand::Focus), (email, NodeCommand::SelectAll),]
        );
    });
    with_mock_mut(&mut tree, |m| m.dispatch_click(focus_hidden_btn));
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        assert!(driver.flush_turn_with_bridge(&mut bridge, &()));
    }
    with_mock_mut(&mut tree, |m| m.dispatch_click(reveal_only_btn));
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        assert!(driver.flush_turn_with_bridge(&mut bridge, &()));
    }
    with_mock_ref(&tree, |m| {
        assert_eq!(m.focused_node, Some(email));
        assert_eq!(m.executed_commands.len(), 2);
    });
    let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
    driver.unmount_with_bridge(&mut bridge);

    // 2. BatchedDomBackend preserves FIFO reveal -> focus -> scroll_into_view order.
    let runtime = RuntimeHandle::new(Arc::new(ManualAsyncBridge::new()));
    let mut batched_tree = WebDomTree::new_batched();
    let mut batched_driver = UiTurnDriver::<RefForm, ()>::new(runtime);
    {
        let mut bridge = WebDomTreeBridge::new(&mut batched_tree, batched_driver.event_queue());
        batched_driver.mount_with_bridge(&mut bridge, &());
    }
    assert!(batched_tree.flush_dom_batch() > 0);
    let reveal_focus_btn = with_mock_ref(&batched_tree, |m| {
        let root = m.roots()[0];
        find_mock_by_class(m, root, "reveal-focus-btn").expect("reveal-focus-btn")
    });
    with_mock_ref(&batched_tree, |m| m.dispatch_click(reveal_focus_btn));
    {
        let mut bridge = WebDomTreeBridge::new(&mut batched_tree, batched_driver.event_queue());
        assert!(batched_driver.flush_turn_with_bridge(&mut bridge, &()));
    }
    assert!(batched_tree.flush_dom_batch() > 0);
    with_mock_ref(&batched_tree, |m| {
        let root = m.roots()[0];
        let target = find_mock_by_class(m, root, "target-input").expect("target-input");
        assert_eq!(m.focused_node, Some(target));
        assert_eq!(m.last_scrolled_into_view, Some(target));
        assert_eq!(
            m.executed_commands,
            vec![
                (target, NodeCommand::Focus),
                (target, NodeCommand::ScrollIntoView),
            ]
        );
    });
    let mut bridge = WebDomTreeBridge::new(&mut batched_tree, batched_driver.event_queue());
    batched_driver.unmount_with_bridge(&mut bridge);
}
