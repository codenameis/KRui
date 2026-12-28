#![cfg(test)]
//! E2E test mounting a real `.htmlx` `#[derive(View)]` component onto `krui_web::WebDomTree`
//! via `krui_web::WebDomTreeBridge` + `ui::UiTurnDriver::mount_with_bridge`, dispatching synthetic
//! events, and verifying teardown.

mod support_web {
    pub mod nested_branch;
    pub mod nested_if_float;
    pub mod web_counter;
}

use krui_web::{MockDomBackend, WebDomTree, WebDomTreeBridge};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use support_web::nested_branch::NestedBranch;
use support_web::nested_if_float::NestedIfFloat;
use support_web::web_counter::WebCounter;
use ui::{AbortToken, AsyncWakeBridge, ComponentInstance, RuntimeHandle, UiTurnDriver};

struct NoopAsyncBridge;

impl AsyncWakeBridge for NoopAsyncBridge {
    fn spawn_task(
        &self,
        _task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>,
        cancelled: Arc<AtomicBool>,
    ) -> AbortToken {
        AbortToken::new(cancelled, None)
    }

    fn wake_ui(&self) {}
}

fn mount_web<V: ComponentInstance<Ctx>, Ctx>(
    driver: &mut UiTurnDriver<V, Ctx>,
    tree: &mut WebDomTree,
    ctx: &Ctx,
) {
    let mut bridge =
        WebDomTreeBridge::with_waker(tree, driver.event_queue(), driver.runtime().ui_waker());
    driver.mount_with_bridge(&mut bridge, ctx);
}

fn flush_turn_web<V: ComponentInstance<Ctx>, Ctx>(
    driver: &mut UiTurnDriver<V, Ctx>,
    tree: &mut WebDomTree,
    ctx: &Ctx,
) -> bool {
    let mut bridge =
        WebDomTreeBridge::with_waker(tree, driver.event_queue(), driver.runtime().ui_waker());
    driver.flush_turn_with_bridge(&mut bridge, ctx)
}

fn unmount_web<V: ComponentInstance<Ctx>, Ctx>(
    driver: &mut UiTurnDriver<V, Ctx>,
    tree: &mut WebDomTree,
) {
    let mut bridge = WebDomTreeBridge::new(tree, driver.event_queue());
    driver.unmount_with_bridge(&mut bridge);
}

fn with_mock<R>(tree: &WebDomTree, f: impl FnOnce(&MockDomBackend) -> R) -> R {
    tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("expected MockDomBackend");
        f(mock)
    })
}

fn with_mock_mut<R>(tree: &mut WebDomTree, f: impl FnOnce(&mut MockDomBackend) -> R) -> R {
    tree.with_backend_mut(|b| {
        let mock = b
            .as_any_mut()
            .and_then(|a| a.downcast_mut::<MockDomBackend>())
            .expect("expected MockDomBackend");
        f(mock)
    })
}

fn collect_text(mock: &MockDomBackend, id: krui_web::DomNodeId) -> String {
    let Some(node) = mock.node(id) else {
        return String::new();
    };
    if !node.text.is_empty() && node.children.is_empty() {
        return node.text.clone();
    }
    let mut out = node.text.clone();
    for &child in &node.children {
        out.push_str(&collect_text(mock, child));
    }
    out
}

#[test]
fn htmlx_view_mounts_handles_events_updates_each_list_and_unmounts_on_web_dom() {
    let mut web_tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let runtime = RuntimeHandle::new(Arc::new(NoopAsyncBridge));
    let mut driver = UiTurnDriver::<WebCounter, ()>::new(runtime);
    mount_web(&mut driver, &mut web_tree, &());

    let (add_btn, name_input, count_out, row_list) = with_mock(&web_tree, |mock| {
        assert!(!mock.stylesheets().is_empty());
        (
            mock.find_by_html_id("add-btn").expect("add-btn"),
            mock.find_by_html_id("name-input").expect("name-input"),
            mock.find_by_html_id("count-out").expect("count-out"),
            mock.find_by_html_id("row-list").expect("row-list"),
        )
    });

    with_mock_mut(&mut web_tree, |mock| {
        mock.dispatch_click(add_btn);
        mock.dispatch_input(name_input, "KRui");
    });
    assert!(flush_turn_web(&mut driver, &mut web_tree, &()));

    with_mock(&web_tree, |mock| {
        assert_eq!(collect_text(mock, count_out), "1:KRui");
        assert_eq!(
            mock.node(name_input).expect("name-input").value,
            "KRui",
            "input :value must reflect live signal text"
        );
        let list_text = collect_text(mock, row_list);
        assert!(
            list_text.contains("항목 #1"),
            "unexpected list text: {list_text}"
        );
    });

    with_mock_mut(&mut web_tree, |mock| {
        mock.dispatch_click(add_btn);
        mock.dispatch_input(name_input, "");
    });
    assert!(flush_turn_web(&mut driver, &mut web_tree, &()));
    with_mock(&web_tree, |mock| {
        assert_eq!(collect_text(mock, count_out), "2:");
        assert_eq!(
            mock.node(name_input).expect("name-input").value,
            "",
            "clearing input must clear bound :value on DOM node"
        );
        let list_text = collect_text(mock, row_list);
        assert!(
            list_text.contains("항목 #2"),
            "unexpected list text: {list_text}"
        );
    });

    unmount_web(&mut driver, &mut web_tree);
    with_mock(&web_tree, |mock| {
        assert_eq!(mock.active_listener_count(), 0);
        assert!(mock.find_by_html_id("web-root").is_none());
    });
}

#[test]
fn click_stop_modifier_halts_bubbling_on_web_dom_bridge() {
    let mut web_tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let runtime = RuntimeHandle::new(Arc::new(NoopAsyncBridge));
    let mut driver = UiTurnDriver::<WebCounter, ()>::new(runtime);
    mount_web(&mut driver, &mut web_tree, &());

    let (inner_bubble, inner_stop, bubble_out) = with_mock(&web_tree, |mock| {
        (
            mock.find_by_html_id("inner-bubble").expect("inner-bubble"),
            mock.find_by_html_id("inner-stop").expect("inner-stop"),
            mock.find_by_html_id("bubble-out").expect("bubble-out"),
        )
    });

    with_mock(&web_tree, |mock| {
        mock.dispatch_click_bubbling(inner_bubble);
    });
    assert!(flush_turn_web(&mut driver, &mut web_tree, &()));
    with_mock(&web_tree, |mock| {
        assert_eq!(
            collect_text(mock, bubble_out),
            "1/1",
            "normal @click must bubble to parent @click"
        );
    });

    with_mock(&web_tree, |mock| {
        mock.dispatch_click_bubbling(inner_stop);
    });
    assert!(flush_turn_web(&mut driver, &mut web_tree, &()));
    with_mock(&web_tree, |mock| {
        assert_eq!(
            collect_text(mock, bubble_out),
            "1/2",
            "@click.stop must prevent bubbling to parent @click"
        );
    });

    unmount_web(&mut driver, &mut web_tree);
}

#[test]
fn nested_children_inside_if_and_each_stay_inside_their_parent_element() {
    let mut web_tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let runtime = RuntimeHandle::new(Arc::new(NoopAsyncBridge));
    let mut driver = UiTurnDriver::<NestedBranch, ()>::new(runtime);
    mount_web(&mut driver, &mut web_tree, &());

    let (toggle_btn, seed_btn, rev_btn, if_host, each_host) = with_mock(&web_tree, |mock| {
        (
            mock.find_by_html_id("toggle-btn").expect("toggle-btn"),
            mock.find_by_html_id("seed-btn").expect("seed-btn"),
            mock.find_by_html_id("rev-btn").expect("rev-btn"),
            mock.find_by_html_id("if-host").expect("if-host"),
            mock.find_by_html_id("each-host").expect("each-host"),
        )
    });

    with_mock_mut(&mut web_tree, |mock| {
        mock.dispatch_click(toggle_btn);
        mock.dispatch_click(seed_btn);
    });
    assert!(flush_turn_web(&mut driver, &mut web_tree, &()));

    with_mock(&web_tree, |mock| {
        let if_kids = mock.children_of(if_host);
        assert_eq!(if_kids.len(), 2, "if-host must only contain card + anchor");
        let if_card = if_kids[0];
        assert_eq!(mock.children_of(if_card).len(), 1);
        assert_eq!(collect_text(mock, if_card), "안쪽 텍스트");

        let each_kids = mock.children_of(each_host);
        assert_eq!(
            each_kids.len(),
            3,
            "each-host must only contain 2 li cards + anchor"
        );
        assert_eq!(mock.children_of(each_kids[0]).len(), 1);
        assert_eq!(mock.children_of(each_kids[1]).len(), 1);
        assert_eq!(collect_text(mock, each_kids[0]), "첫째");
        assert_eq!(collect_text(mock, each_kids[1]), "둘째");
    });

    with_mock_mut(&mut web_tree, |mock| {
        mock.dispatch_click(rev_btn);
    });
    assert!(flush_turn_web(&mut driver, &mut web_tree, &()));

    with_mock(&web_tree, |mock| {
        let each_kids = mock.children_of(each_host);
        assert_eq!(each_kids.len(), 3);
        assert_eq!(collect_text(mock, each_kids[0]), "둘째");
        assert_eq!(collect_text(mock, each_kids[1]), "첫째");
    });

    unmount_web(&mut driver, &mut web_tree);
}

#[test]
fn nested_if_else_if_and_f32_literal_compile_and_toggle_without_shadowing() {
    let mut web_tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let runtime = RuntimeHandle::new(Arc::new(NoopAsyncBridge));
    let mut driver = UiTurnDriver::<NestedIfFloat, ()>::new(runtime);
    mount_web(&mut driver, &mut web_tree, &());

    let (outer_btn, inner_btn, high_btn) = with_mock(&web_tree, |mock| {
        (
            mock.find_by_html_id("outer-btn").expect("outer-btn"),
            mock.find_by_html_id("inner-btn").expect("inner-btn"),
            mock.find_by_html_id("high-btn").expect("high-btn"),
        )
    });
    with_mock_mut(&mut web_tree, |mock| mock.dispatch_click(outer_btn));
    assert!(flush_turn_web(&mut driver, &mut web_tree, &()));
    with_mock(&web_tree, |mock| {
        let lbl = mock.find_by_html_id("state-label").expect("state-label");
        assert_eq!(collect_text(mock, lbl), "inner-off");
    });

    with_mock_mut(&mut web_tree, |mock| mock.dispatch_click(high_btn));
    assert!(flush_turn_web(&mut driver, &mut web_tree, &()));
    with_mock(&web_tree, |mock| {
        let lbl = mock.find_by_html_id("state-label").expect("state-label");
        assert_eq!(collect_text(mock, lbl), "ratio-high");
    });

    with_mock_mut(&mut web_tree, |mock| mock.dispatch_click(inner_btn));
    assert!(flush_turn_web(&mut driver, &mut web_tree, &()));
    with_mock(&web_tree, |mock| {
        let lbl = mock.find_by_html_id("state-label").expect("state-label");
        assert_eq!(collect_text(mock, lbl), "inner-on");
    });

    unmount_web(&mut driver, &mut web_tree);
}
