#![cfg(test)]
//! E2E verification of 3-level nested `View` `Job` -> `Emit` propagation within a single turn
//! across both Native (`TestHarness` / `ViewTreeBridge`) and Web (`WebDomTreeBridge` / `MockDomBackend`).

mod support_nested_view {
    pub mod leaf_view;
    pub mod mid_view;
    pub mod outer_view;
}

use krui_native::TestHarness;
use krui_web::{DomNodeId, MockDomBackend, WebDomTree, WebDomTreeBridge};
use std::sync::Arc;
use support_nested_view::leaf_view::LeafSvc;
use support_nested_view::outer_view::OuterView;
use ui::{Async, ManualAsyncBridge, Provide, RuntimeHandle, UiTurnDriver, Use};

struct StaticLeafSvc {
    payload: &'static str,
}

impl LeafSvc for StaticLeafSvc {
    fn compute_leaf(&self) -> Async<String> {
        let value = self.payload.to_string();
        Async::new(async move { value })
    }
}

struct NestedApp {
    svc: Use<dyn LeafSvc>,
}

impl Provide<dyn LeafSvc> for NestedApp {
    fn provide(&self) -> Use<dyn LeafSvc> {
        self.svc.clone()
    }
}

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
fn three_level_nested_view_job_and_emit_propagate_in_one_turn_native() {
    let bridge = Arc::new(ManualAsyncBridge::new());
    let app = NestedApp {
        svc: Use::from_arc(Arc::new(StaticLeafSvc { payload: "ok" })),
    };
    let mut harness = TestHarness::<OuterView, NestedApp>::mount_with_bridge(&app, bridge.clone());
    let init_btn = harness.find_nodes_by_class("init-btn")[0];
    let trigger_btn = harness.find_nodes_by_class("leaf-trigger")[0];
    let result_node = harness.find_nodes_by_class("outer-result")[0];
    let count_node = harness.find_nodes_by_class("outer-count")[0];

    harness.click_node(init_btn);
    harness.click_node(trigger_btn);
    assert_eq!(bridge.poll_ready_once(), 1);
    assert_eq!(
        harness.node_text(count_node).as_deref(),
        Some("0"),
        "result must wait for turn flush"
    );

    assert!(harness.flush_turn());
    assert_eq!(
        harness.node_text(result_node).as_deref(),
        Some("nested:ok"),
        "single flush_turn must propagate LeafView -> MidView -> OuterView"
    );
    assert_eq!(harness.node_text(count_node).as_deref(), Some("1"));
}

#[test]
fn three_level_nested_view_job_and_emit_propagate_in_one_turn_web() {
    let async_bridge = Arc::new(ManualAsyncBridge::new());
    let runtime = RuntimeHandle::new(async_bridge.clone());
    let app = NestedApp {
        svc: Use::from_arc(Arc::new(StaticLeafSvc { payload: "web-ok" })),
    };
    let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let mut driver = UiTurnDriver::<OuterView, NestedApp>::new(runtime);
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        driver.mount_with_bridge(&mut bridge, &app);
    }

    let (init_btn, trigger_btn, result_node, count_node) = tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        let root = mock.roots()[0];
        (
            find_mock_by_class(mock, root, "init-btn").expect("init-btn"),
            find_mock_by_class(mock, root, "leaf-trigger").expect("leaf-trigger"),
            find_mock_by_class(mock, root, "outer-result").expect("outer-result"),
            find_mock_by_class(mock, root, "outer-count").expect("outer-count"),
        )
    });

    tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        mock.dispatch_click(init_btn);
        mock.dispatch_click(trigger_btn);
    });
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        assert!(driver.flush_turn_with_bridge(&mut bridge, &app));
    }

    assert_eq!(async_bridge.poll_ready_once(), 1);
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        assert!(driver.flush_turn_with_bridge(&mut bridge, &app));
    }

    tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        assert_eq!(
            mock.node(result_node).map(|n| n.text.as_str()),
            Some("nested:web-ok")
        );
        assert_eq!(mock.node(count_node).map(|n| n.text.as_str()), Some("1"));
    });

    let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
    driver.unmount_with_bridge(&mut bridge);
}
