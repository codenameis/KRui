#![cfg(test)]
//! E2E verification for `.htmlx` `bind:value` and `bind:checked` two-way form sugar (U4).

mod support_bind {
    pub mod bind_form;
}

use krui_native::TestHarness;
use krui_web::{DomNodeId, MockDomBackend, WebDomTree, WebDomTreeBridge};
use std::sync::Arc;
use support_bind::bind_form::BindForm;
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

#[test]
fn bind_value_and_checked_roundtrip_native() {
    let bridge = Arc::new(ManualAsyncBridge::new());
    let mut harness = TestHarness::<BindForm, ()>::mount_with_bridge(&(), bridge);
    harness.layout(320, 240);

    let name_inp = harness.find_nodes_by_class("name-input")[0];
    let notes_inp = harness.find_nodes_by_class("notes-input")[0];
    let accept_box = harness.find_nodes_by_class("accept-box")[0];
    let reset_btn = harness.find_nodes_by_class("reset-btn")[0];
    let summary = harness.find_nodes_by_class("bind-summary")[0];

    assert!(harness.tree_mut().set_focus_to_node(name_inp));
    assert!(harness.tree_mut().dispatch_text_input("Ada"));
    assert!(harness.tree_mut().set_focus_to_node(notes_inp));
    assert!(harness.tree_mut().dispatch_text_input("Line1"));
    let cb_rect = harness
        .tree()
        .node_layout(accept_box)
        .expect("checkbox layout rect");
    harness.tree_mut().dispatch_click(
        cb_rect.x + cb_rect.width * 0.5,
        cb_rect.y + cb_rect.height * 0.5,
    );
    assert!(harness.flush_turn());

    assert_eq!(
        harness.node_text(summary).as_deref(),
        Some("Ada|Line1|true")
    );
    assert_eq!(harness.node_text(name_inp).as_deref(), Some("Ada"));
    assert_eq!(harness.node_text(notes_inp).as_deref(), Some("Line1"));
    assert!(harness.tree().is_checked(accept_box));

    assert!(harness.tree_mut().dispatch_click_node(reset_btn));
    assert!(harness.flush_turn());

    assert_eq!(harness.node_text(summary).as_deref(), Some("||false"));
    assert_eq!(harness.node_text(name_inp).as_deref(), Some(""));
    assert_eq!(harness.node_text(notes_inp).as_deref(), Some(""));
    assert!(!harness.tree().is_checked(accept_box));
}

#[test]
fn bind_value_and_checked_roundtrip_web() {
    let runtime = RuntimeHandle::new(Arc::new(ManualAsyncBridge::new()));
    let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let mut driver = UiTurnDriver::<BindForm, ()>::new(runtime);
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        driver.mount_with_bridge(&mut bridge, &());
    }

    let (name_inp, notes_inp, accept_box, reset_btn, summary) = tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        let root = mock.roots()[0];
        (
            find_mock_by_class(mock, root, "name-input").expect("name-input"),
            find_mock_by_class(mock, root, "notes-input").expect("notes-input"),
            find_mock_by_class(mock, root, "accept-box").expect("accept-box"),
            find_mock_by_class(mock, root, "reset-btn").expect("reset-btn"),
            find_mock_by_class(mock, root, "bind-summary").expect("bind-summary"),
        )
    });

    tree.with_backend_mut(|b| {
        let mock = b
            .as_any_mut()
            .and_then(|a| a.downcast_mut::<MockDomBackend>())
            .expect("MockDomBackend");
        mock.dispatch_input(name_inp, "Grace");
        mock.dispatch_input(notes_inp, "Memo");
        mock.dispatch_checked_input(accept_box, true);
    });
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        assert!(driver.flush_turn_with_bridge(&mut bridge, &()));
    }
    tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        assert_eq!(
            mock.node(summary).map(|n| n.text.as_str()),
            Some("Grace|Memo|true")
        );
        assert_eq!(mock.node(name_inp).map(|n| n.value.as_str()), Some("Grace"));
        assert_eq!(mock.node(notes_inp).map(|n| n.value.as_str()), Some("Memo"));
        assert_eq!(mock.node(accept_box).map(|n| n.checked), Some(true));
        mock.dispatch_click(reset_btn);
    });
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        assert!(driver.flush_turn_with_bridge(&mut bridge, &()));
    }
    tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        assert_eq!(mock.node(summary).map(|n| n.text.as_str()), Some("||false"));
        assert_eq!(mock.node(name_inp).map(|n| n.value.as_str()), Some(""));
        assert_eq!(mock.node(notes_inp).map(|n| n.value.as_str()), Some(""));
        assert_eq!(mock.node(accept_box).map(|n| n.checked), Some(false));
    });

    let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
    driver.unmount_with_bridge(&mut bridge);
}
