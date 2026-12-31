#![cfg(test)]
//! E2E verification of extended DOM events (U3): pointer drag/cancel, dblclick, contextmenu.prevent,
//! wheel.prevent, typed KeyEvent (`mods`/`repeat`), and legacy String `@keydown($value)` compatibility.

mod support_events {
    pub mod event_pad;
}

use krui::{Mods, PointerButton, PointerEvent, WheelEvent};
use krui_native::TestHarness;
use krui_web::{DomEventKind, DomNodeId, MockDomBackend, WebDomTree, WebDomTreeBridge};
use std::sync::Arc;
use support_events::event_pad::EventPad;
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
fn extended_events_and_wheel_prevent_work_native() {
    let bridge = Arc::new(ManualAsyncBridge::new());
    let mut harness = TestHarness::<EventPad, ()>::mount_with_bridge(&(), bridge);
    harness.tree_mut().add_author_stylesheet(
        ".event-pad-scroll { width: 200px; height: 100px; overflow-y: scroll; } \
         .pad { display: flex; flex-direction: column; width: 200px; height: 400px; } \
         .key-input, .legacy-input { height: 20px; width: 100px; }",
    );
    harness.layout(200, 100);

    let scroll_box = harness.find_nodes_by_class("event-pad-scroll")[0];
    let key_input = harness.find_nodes_by_class("key-input")[0];
    let legacy_input = harness.find_nodes_by_class("legacy-input")[0];
    let log = harness.find_nodes_by_class("pad-log")[0];
    let metrics = harness.find_nodes_by_class("pad-metrics")[0];
    let keys = harness.find_nodes_by_class("pad-keys")[0];

    // Drag sequence on empty `.pad` area below the inputs: down -> move -> up
    harness
        .tree_mut()
        .dispatch_pointer_down_with_mods_at_time(20.0, 80.0, Mods::NONE, 100);
    harness
        .tree_mut()
        .dispatch_pointer_move_with_mods(60.0, 85.0, Mods::NONE);
    assert!(harness.flush_turn());
    assert_eq!(harness.node_text(log).as_deref(), Some("move:60:85"));
    harness
        .tree_mut()
        .dispatch_pointer_up_with_mods(60.0, 85.0, Mods::NONE);
    assert!(harness.flush_turn());
    assert_eq!(harness.node_text(log).as_deref(), Some("up:60:85"));
    assert_eq!(harness.node_text(metrics).as_deref(), Some("60:0:0:0:0"));

    // Double click + pointer cancel
    harness
        .tree_mut()
        .dispatch_pointer_down_with_mods_at_time(20.0, 80.0, Mods::NONE, 200);
    harness
        .tree_mut()
        .dispatch_pointer_up_with_mods(20.0, 80.0, Mods::NONE);
    harness
        .tree_mut()
        .dispatch_pointer_down_with_mods_at_time(20.0, 80.0, Mods::NONE, 300);
    harness
        .tree_mut()
        .dispatch_pointer_up_with_mods(20.0, 80.0, Mods::NONE);
    assert!(harness.flush_turn());

    harness
        .tree_mut()
        .dispatch_pointer_down_with_mods_at_time(20.0, 80.0, Mods::NONE, 1000);
    assert!(harness.tree_mut().dispatch_pointer_cancel());
    assert!(harness.flush_turn());

    // Secondary contextmenu
    harness.tree_mut().dispatch_pointer_button(
        (20.0, 80.0),
        PointerButton::Secondary,
        true,
        Mods::NONE,
        1100,
    );
    harness.tree_mut().dispatch_pointer_button(
        (20.0, 80.0),
        PointerButton::Secondary,
        false,
        Mods::NONE,
        1120,
    );
    assert!(harness.flush_turn());

    // Wheel with .prevent suppresses ancestor scrolling
    let wheel_handled = harness
        .tree_mut()
        .dispatch_wheel(20.0, 80.0, 0.0, -120.0, Mods::NONE);
    assert!(wheel_handled);
    assert!(harness.flush_turn());
    assert_eq!(
        harness.tree().node_scroll_y(scroll_box),
        Some(0.0),
        "@wheel.prevent must keep ancestor scroll offset at 0"
    );
    assert_eq!(harness.node_text(metrics).as_deref(), Some("20:-120:1:1:1"));

    // Typed KeyEvent (mods + repeat) & legacy String $value compatibility
    assert!(harness.tree_mut().set_focus_to_node(key_input));
    harness
        .tree_mut()
        .dispatch_key_down_with_mods("k", Mods::NONE.with_ctrl(true), true);
    harness
        .tree_mut()
        .dispatch_key_up_with_mods("k", Mods::NONE.with_ctrl(true));
    assert!(harness.tree_mut().set_focus_to_node(legacy_input));
    harness.tree_mut().dispatch_key_down("Escape");
    assert!(harness.flush_turn());
    assert_eq!(
        harness.node_text(keys).as_deref(),
        Some("k:true:true|k:true|Escape")
    );
}

#[test]
fn extended_events_and_wheel_prevent_work_web() {
    let runtime = RuntimeHandle::new(Arc::new(ManualAsyncBridge::new()));
    let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let mut driver = UiTurnDriver::<EventPad, ()>::new(runtime);
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        driver.mount_with_bridge(&mut bridge, &());
    }

    let (pad, key_input, legacy_input, log, metrics, keys) = tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        let root = mock.roots()[0];
        (
            find_mock_by_class(mock, root, "pad").expect("pad"),
            find_mock_by_class(mock, root, "key-input").expect("key-input"),
            find_mock_by_class(mock, root, "legacy-input").expect("legacy-input"),
            find_mock_by_class(mock, root, "pad-log").expect("pad-log"),
            find_mock_by_class(mock, root, "pad-metrics").expect("pad-metrics"),
            find_mock_by_class(mock, root, "pad-keys").expect("pad-keys"),
        )
    });

    tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        let pt = PointerEvent {
            x: 42.0,
            y: 12.0,
            click_count: 1,
            ..PointerEvent::default()
        };
        mock.dispatch_pointer(pad, DomEventKind::PointerDown, pt);
        mock.dispatch_pointer(pad, DomEventKind::PointerMove, pt);
        mock.dispatch_pointer(pad, DomEventKind::PointerCancel, pt);
        mock.dispatch_pointer(
            pad,
            DomEventKind::DblClick,
            PointerEvent {
                click_count: 2,
                ..pt
            },
        );
        mock.dispatch_pointer(pad, DomEventKind::ContextMenuPrevent, pt);
        let prevented = mock.dispatch_wheel(
            pad,
            WheelEvent {
                delta_y: -80.0,
                ..WheelEvent::default()
            },
        );
        assert!(prevented, "@wheel.prevent must return true on web bridge");
        mock.dispatch_keydown_with_mods(key_input, "z", Mods::NONE.with_ctrl(true), true);
        mock.dispatch_keyup(key_input, "z", Mods::NONE.with_ctrl(true));
        mock.dispatch_keydown(legacy_input, "Esc");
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
        assert_eq!(mock.node(log).map(|n| n.text.as_str()), Some("cancel"));
        assert_eq!(
            mock.node(metrics).map(|n| n.text.as_str()),
            Some("42:-80:1:1:1")
        );
        assert_eq!(
            mock.node(keys).map(|n| n.text.as_str()),
            Some("z:true:true|z:true|Escape")
        );
    });

    let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
    driver.unmount_with_bridge(&mut bridge);
}

#[test]
fn extended_events_bubbling_cancel_button_and_keyup_ime_native() {
    use krui_core::{ElementRoleFlags, ViewTree};
    use krui_ui_types::KeyInfo;
    use std::cell::RefCell;
    use std::rc::Rc;

    let mut tree = ViewTree::new();
    tree.add_author_stylesheet(
        ".p { width: 120px; height: 80px; } .c { width: 60px; height: 40px; }",
    );
    let parent = tree.create_element_node(
        None,
        "div",
        Some("p".to_string()),
        None,
        ElementRoleFlags::NONE,
    );
    let child = tree.create_element_node(
        Some(parent),
        "button",
        Some("c".to_string()),
        None,
        ElementRoleFlags::NONE,
    );
    let inp = tree.create_element_node(Some(parent), "input", None, None, ElementRoleFlags::INPUT);
    drop(tree.build_paint_scene(200, 120));

    let events: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let ev_d = Rc::clone(&events);
    tree.set_on_dblclick_event(parent, move |ev| {
        ev_d.borrow_mut().push(format!("dbl:{}", ev.click_count));
    });
    let ev_c = Rc::clone(&events);
    tree.set_on_pointer_cancel_event(parent, move |ev| {
        ev_c.borrow_mut().push(format!("cancel:{:?}", ev.button));
    });
    let ev_u = Rc::clone(&events);
    tree.set_on_keyup_event(parent, move |ev| {
        ev_u.borrow_mut().push(format!("up:{}", ev.key));
    });

    assert!(tree.dispatch_pointer_down_with_mods_at_time(20.0, 20.0, Mods::NONE, 100));
    assert!(tree.dispatch_pointer_up_with_mods(20.0, 20.0, Mods::NONE));
    assert!(tree.dispatch_pointer_down_with_mods_at_time(20.0, 20.0, Mods::NONE, 200));
    assert!(tree.dispatch_pointer_up_with_mods(20.0, 20.0, Mods::NONE));

    let _ = tree.dispatch_pointer_button(
        (20.0, 20.0),
        PointerButton::Secondary,
        true,
        Mods::NONE,
        300,
    );
    assert!(tree.dispatch_pointer_cancel());

    assert!(tree.set_focus_to_node(inp));
    assert!(tree.ime_preedit("ㅎ", None));
    let ch_h = KeyInfo::Character {
        logical: "h".into(),
        text: Some("h".into()),
    };
    assert!(!tree.dispatch_routed_key_up(&ch_h, Mods::NONE));
    assert!(tree.ime_commit("하"));
    assert!(tree.dispatch_routed_key_up(&ch_h, Mods::NONE));

    let _ = child;
    assert_eq!(*events.borrow(), vec!["dbl:2", "cancel:Secondary", "up:h"]);
}

#[test]
fn extended_events_keyup_ime_and_unfocused_web() {
    use std::cell::RefCell;
    use std::rc::Rc;

    let mut web_tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let w_root = web_tree.create_html_element(None, "div");
    let w_inp = web_tree.create_html_element(Some(w_root), "input");
    let web_ups: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let wu = Rc::clone(&web_ups);
    web_tree.set_on_keyup_event(w_root, move |ev| wu.borrow_mut().push(ev.key));
    web_tree.with_backend_mut(|b| {
        let mock = b
            .as_any_mut()
            .and_then(|a| a.downcast_mut::<MockDomBackend>())
            .expect("MockDomBackend");
        mock.set_ime_composing(w_inp, true);
        assert!(!mock.dispatch_keyup(w_inp, "a", Mods::NONE));
        mock.set_ime_composing(w_inp, false);
        assert!(mock.dispatch_unfocused_keyup("Enter", Mods::NONE));
    });
    assert_eq!(*web_ups.borrow(), vec!["Enter"]);
}
