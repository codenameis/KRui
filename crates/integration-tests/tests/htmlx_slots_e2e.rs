#![cfg(test)]
//! E2E verification of symmetric `<slot name="..." />` declaration + `<slot:name>` caller fill,
//! parent scope binding, `<template if>` conditional slot mounting + `Job` cancellation, and
//! wrapper slot forwarding across Native (`TestHarness`) and Web (`WebDomTreeBridge` / `MockDomBackend`).

mod support_slots {
    pub mod confirm_dialog;
    pub mod preview_view;
    pub mod slots_page;
    pub mod ui_card;
    pub mod ui_dialog;
}

use krui_native::TestHarness;
use krui_web::{DomNodeId, MockDomBackend, WebDomTree, WebDomTreeBridge};
use std::sync::Arc;
use support_slots::preview_view::PreviewSvc;
use support_slots::slots_page::SlotsPage;
use ui::{Async, ManualAsyncBridge, Provide, RuntimeHandle, UiTurnDriver, Use};

struct PendingPreviewSvc;

impl PreviewSvc for PendingPreviewSvc {
    fn load_preview(&self, target_id: u64) -> Async<String> {
        Async::new_cancellable(move |cancel| async move {
            if cancel.is_cancelled() {
                return "cancelled".to_string();
            }
            std::future::pending::<()>().await;
            format!("preview-{target_id}")
        })
    }
}

struct SlotsApp {
    svc: Use<dyn PreviewSvc>,
}

impl Provide<dyn PreviewSvc> for SlotsApp {
    fn provide(&self) -> Use<dyn PreviewSvc> {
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

fn collect_mock_by_class(
    mock: &MockDomBackend,
    root: DomNodeId,
    cls: &str,
    out: &mut Vec<DomNodeId>,
) {
    let Some(node) = mock.node(root) else {
        return;
    };
    if node.classes.iter().any(|c| c == cls) {
        out.push(root);
    }
    for &child in &node.children {
        collect_mock_by_class(mock, child, cls, out);
    }
}

#[test]
fn card_dialog_and_forwarded_slots_work_with_job_cancel_native() {
    let async_bridge = Arc::new(ManualAsyncBridge::new());
    let app = SlotsApp {
        svc: Use::from_arc(Arc::new(PendingPreviewSvc)),
    };
    let mut harness =
        TestHarness::<SlotsPage, SlotsApp>::mount_with_bridge(&app, async_bridge.clone());
    let seed = harness.find_nodes_by_class("seed-btn")[0];
    let toggle = harness.find_nodes_by_class("toggle-dialog-btn")[0];
    let counters = harness.find_nodes_by_class("counters")[0];

    harness.click_node(seed);
    let title = harness.find_nodes_by_class("slotted-title")[0];
    assert_eq!(
        harness.node_text(title).as_deref(),
        Some("Header From Parent")
    );
    assert_eq!(
        harness.node_attr(title, "data-c").as_deref(),
        Some("slots-page"),
        "slotted node must inherit parent CSS scope"
    );
    let items = harness.find_nodes_by_class("slotted-item");
    assert_eq!(items.len(), 2);
    assert_eq!(harness.node_text(items[0]).as_deref(), Some("Alpha"));
    assert_eq!(harness.node_text(items[1]).as_deref(), Some("Beta"));

    let refresh = harness.find_nodes_by_class("slotted-refresh")[0];
    harness.click_node(refresh);
    assert_eq!(harness.node_text(counters).as_deref(), Some("1:0:0:0"));

    assert!(harness.find_nodes_by_class("preview-load-btn").is_empty());
    assert!(harness.find_nodes_by_class("extra-btn").is_empty());

    harness.click_node(toggle);
    let load_btn = harness.find_nodes_by_class("preview-load-btn")[0];
    let extra_btn = harness.find_nodes_by_class("extra-btn")[0];

    harness.click_node(extra_btn);
    assert_eq!(harness.node_text(counters).as_deref(), Some("1:1:0:0"));

    harness.click_node(load_btn);
    assert_eq!(async_bridge.live_pending_task_count(), 1);

    harness.click_node(toggle);
    assert_eq!(
        async_bridge.live_pending_task_count(),
        0,
        "closing conditional dialog must unmount projected View and cancel its Job"
    );
    assert!(harness.find_nodes_by_class("preview-load-btn").is_empty());

    harness.click_node(toggle);
    let confirm_btn = harness.find_nodes_by_class("confirm-ok")[0];
    harness.click_node(confirm_btn);
    assert_eq!(harness.node_text(counters).as_deref(), Some("1:1:1:0"));
    assert!(harness.find_nodes_by_class("dialog-panel").is_empty());
}

#[test]
fn card_dialog_and_forwarded_slots_order_and_cancel_web() {
    let async_bridge = Arc::new(ManualAsyncBridge::new());
    let runtime = RuntimeHandle::new(async_bridge.clone());
    let app = SlotsApp {
        svc: Use::from_arc(Arc::new(PendingPreviewSvc)),
    };
    let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let mut driver = UiTurnDriver::<SlotsPage, SlotsApp>::new(runtime);
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        driver.mount_with_bridge(&mut bridge, &app);
    }

    let (seed, toggle, refresh, counters) = tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        let root = mock.roots()[0];
        (
            find_mock_by_class(mock, root, "seed-btn").expect("seed"),
            find_mock_by_class(mock, root, "toggle-dialog-btn").expect("toggle"),
            find_mock_by_class(mock, root, "slotted-refresh").expect("refresh"),
            find_mock_by_class(mock, root, "counters").expect("counters"),
        )
    });

    tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        mock.dispatch_click(seed);
        mock.dispatch_click(refresh);
        mock.dispatch_click(toggle);
    });
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        assert!(driver.flush_turn_with_bridge(&mut bridge, &app));
    }

    let (extra_btn, load_btn) = tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        let root = mock.roots()[0];
        let mut items = Vec::new();
        collect_mock_by_class(mock, root, "slotted-item", &mut items);
        assert_eq!(items.len(), 2);
        assert_eq!(
            mock.node(counters).map(|n| n.text.as_str()),
            Some("1:0:0:0")
        );

        let footer = find_mock_by_class(mock, root, "dialog-footer").expect("footer");
        let extra = find_mock_by_class(mock, footer, "extra-btn").expect("extra inside footer");
        let cancel =
            find_mock_by_class(mock, footer, "confirm-cancel").expect("cancel inside footer");
        let extra_pos = mock
            .children_of(footer)
            .iter()
            .position(|&id| id == extra)
            .expect("extra pos");
        let cancel_pos = mock
            .children_of(footer)
            .iter()
            .position(|&id| id == cancel)
            .expect("cancel pos");
        assert!(
            extra_pos < cancel_pos,
            "forwarded <slot name=\"extra-actions\"> must appear before Cancel button"
        );
        let load = find_mock_by_class(mock, root, "preview-load-btn").expect("load btn");
        (extra, load)
    });

    tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        mock.dispatch_click(extra_btn);
        mock.dispatch_click(load_btn);
    });
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        assert!(driver.flush_turn_with_bridge(&mut bridge, &app));
    }
    assert_eq!(async_bridge.live_pending_task_count(), 1);

    tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        mock.dispatch_click(toggle);
    });
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        assert!(driver.flush_turn_with_bridge(&mut bridge, &app));
    }
    assert_eq!(async_bridge.live_pending_task_count(), 0);
    tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        assert_eq!(
            mock.node(counters).map(|n| n.text.as_str()),
            Some("1:1:0:0")
        );
    });

    let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
    driver.unmount_with_bridge(&mut bridge);
}
