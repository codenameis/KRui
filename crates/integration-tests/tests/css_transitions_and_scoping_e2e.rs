#![cfg(test)]
//! Integration tests for 120-frame zero-relayout Tier-1 transitions, keyed list leak checks,
//! cooperative `Async::new_cancellable` cancellation, and CSS scoping (`@layer`, `::part()`, `:has()`).

mod support_scoping {
    pub mod scoped_chip;
    pub mod scoped_host;
}

use krui_core::{ElementRoleFlags, ViewTree};
use krui_native::TestHarness;
use std::sync::{Arc, Mutex};
use support_scoping::scoped_host::{CancelProbeService, ScopedHost};
use ui::{Async, CancelFlag, ManualAsyncBridge, Provide, Use};

struct CaptureProbeService {
    flags: Arc<Mutex<Vec<CancelFlag>>>,
}

impl CancelProbeService for CaptureProbeService {
    fn run_probe(&self) -> Async<Result<String, String>> {
        let store = Arc::clone(&self.flags);
        Async::new_cancellable(move |flag| {
            store.lock().expect("flags").push(flag.clone());
            async move {
                if flag.is_cancelled() {
                    Err("cancelled".into())
                } else {
                    Ok("done".into())
                }
            }
        })
    }
}

struct ScopedApp {
    svc: Use<dyn CancelProbeService>,
}

impl Provide<dyn CancelProbeService> for ScopedApp {
    fn provide(&self) -> Use<dyn CancelProbeService> {
        self.svc.clone()
    }
}

#[test]
fn tier1_transition_runs_120_frames_with_zero_relayouts() {
    let mut tree = ViewTree::new();
    tree.add_author_stylesheet(
        ".box { width: 120px; height: 48px; background: #38bdf8; opacity: 1.0; transform: translateX(0px); transition: opacity 0.5s linear, transform 0.5s linear; } .box.moved { opacity: 0.25; transform: translateX(80px); }",
    );
    let box_id = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
    tree.set_element_classes(box_id, &["box"]);

    let (_scene0, relayout0) = tree.build_paint_scene(640, 480);
    assert!(relayout0, "initial layout must run once");

    tree.set_element_classes(box_id, &["box", "moved"]);
    let mut saw_mid_opacity = false;
    let mut final_scene = None;
    for _ in 0..120 {
        let _ = tree.tick_transitions(1.0 / 120.0);
        let (scene, did_relayout) = tree.build_paint_scene(640, 480);
        assert!(
            !did_relayout,
            "Tier-1 opacity/transform transition must trigger 0 Taffy relayouts"
        );
        if let Some(paint) = tree.node_effective_paint(box_id)
            && paint.opacity > 0.3
            && paint.opacity < 0.95
        {
            saw_mid_opacity = true;
        }
        final_scene = Some(scene);
    }
    assert!(
        saw_mid_opacity,
        "expected interpolated intermediate opacity"
    );
    let final_opacity = tree
        .node_effective_paint(box_id)
        .expect("effective paint")
        .opacity;
    assert!(
        (final_opacity - 0.25).abs() < 0.05,
        "expected opacity to converge near 0.25, got {final_opacity}"
    );
    let scene = final_scene.expect("final scene");
    assert!(
        scene
            .primitives
            .iter()
            .any(|p| !p.is_layer_boundary() && (p.opacity() - 0.25).abs() < 0.05),
        "expected PaintScene primitive carrying transitioned opacity"
    );
}

#[test]
fn keyed_list_100_cycles_leak_zero_nodes_and_css_scoping_isolates_part() {
    let svc = Arc::new(CaptureProbeService {
        flags: Arc::new(Mutex::new(Vec::new())),
    });
    let app = ScopedApp {
        svc: Use::from_arc(svc),
    };
    let bridge = Arc::new(ManualAsyncBridge::new());
    let mut harness = TestHarness::<ScopedHost, ScopedApp>::mount_with_bridge(&app, bridge);
    harness.layout(800, 600);

    let baseline_nodes = harness.tree().node_count();
    let populate_btn = harness.find_nodes_by_class("populate-btn")[0];
    let clear_btn = harness.find_nodes_by_class("clear-btn")[0];
    for _ in 0..100 {
        harness.click_node(populate_btn);
        assert_eq!(harness.find_nodes_by_class("chip-root").len(), 6);
        harness.click_node(clear_btn);
        assert_eq!(harness.find_nodes_by_class("chip-root").len(), 1);
    }
    assert_eq!(
        harness.tree().node_count(),
        baseline_nodes,
        "100 keyed list mount/clear cycles must leak 0 nodes"
    );

    let chip_badge = harness.find_nodes_by_class("chip-badge")[0];
    let sibling_badge = harness.find_nodes_by_class("sibling-badge")[0];
    let chip_op = harness
        .tree()
        .node_effective_paint(chip_badge)
        .expect("chip badge paint")
        .opacity;
    let sibling_op = harness
        .tree()
        .node_effective_paint(sibling_badge)
        .expect("sibling badge paint")
        .opacity;
    assert!(
        (chip_op - 0.5).abs() < 0.02,
        "expected scoped ::part opacity 0.5, got {chip_op}"
    );
    assert!(
        (sibling_op - 1.0).abs() < 0.02,
        "expected unhosted sibling opacity 1.0, got {sibling_op}"
    );

    let update_btn = harness.find_nodes_by_class("update-btn")[0];
    harness.click_node(update_btn);
    let chip_root = harness.find_nodes_by_class("chip-root")[0];
    let classes = harness.node_classes(chip_root);
    assert!(classes.iter().any(|c| c == "chip-root"));
    assert!(classes.iter().any(|c| c == "ext-static"));
    assert!(classes.iter().any(|c| c == "ext-b"));
    assert!(!classes.iter().any(|c| c == "ext-a"));
    let label = harness.find_nodes_by_class("chip-label")[0];
    assert_eq!(harness.node_text(label).as_deref(), Some("변경"));
}

#[test]
fn cancellable_async_job_marks_cancel_flag_on_supersede_and_unmount() {
    let flags = Arc::new(Mutex::new(Vec::new()));
    let svc = Arc::new(CaptureProbeService {
        flags: Arc::clone(&flags),
    });
    let app = ScopedApp {
        svc: Use::from_arc(svc),
    };
    let bridge = Arc::new(ManualAsyncBridge::new());
    let mut harness = TestHarness::<ScopedHost, ScopedApp>::mount_with_bridge(&app, bridge);
    let probe_btn = harness.find_nodes_by_class("probe-btn")[0];

    harness.click_node(probe_btn);
    harness.click_node(probe_btn);
    let captured = flags.lock().expect("flags").clone();
    assert_eq!(captured.len(), 2);
    assert!(
        captured[0].is_cancelled(),
        "superseded job must cancel flag 0"
    );
    assert!(
        !captured[1].is_cancelled(),
        "active job flag 1 must stay live"
    );

    harness.unmount();
    assert!(
        captured[1].is_cancelled(),
        "unmount must cancel active job flag 1"
    );
}
