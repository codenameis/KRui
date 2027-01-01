#![cfg(test)]
//! Stage 9 (`E1`–`E10`, `W2`, `W3`, `I5`) Native (`ViewTreeBridge`) <-> Web (`WebDomTreeBridge`)
//! event, IME, keyed-list, dirty-pruning, and `RedrawToken` canvas parity suite.

mod support_parity {
    pub mod canvas_host;
    pub mod parity_events_view;
    pub mod parity_list_row;
    pub mod parity_list_view;
}

use krui::{FrameCommit, HostedApp};
use krui_core::{ViewTree, core_hot_path_counters, reset_core_hot_path_counters};
use krui_native::{NativeApp, ViewTreeBridge};
use krui_style::Color;
use krui_ui_types::{
    BridgeNodeId, CanvasContext2D, CanvasDraw, CanvasRedrawMode, RedrawToken, Size, Timestamp,
};
use krui_web::{DomNodeId, MockDomBackend, WebDomTree, WebDomTreeBridge};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use support_parity::canvas_host::{CanvasHost, set_next_canvas_spec};
use support_parity::parity_events_view::ParityEventsView;
use support_parity::parity_list_view::ParityListView;
use ui::{
    ComponentInstance, ManualAsyncBridge, RuntimeHandle, UiTurnDriver, reset_turn_diff_visits,
    turn_diff_visits,
};

static PARITY_COUNTER_LOCK: Mutex<()> = Mutex::new(());

struct DualSession<V: ComponentInstance<()>> {
    native_tree: ViewTree,
    native_driver: UiTurnDriver<V, ()>,
    web_tree: WebDomTree,
    web_driver: UiTurnDriver<V, ()>,
}

impl<V: ComponentInstance<()>> DualSession<V> {
    fn mount() -> Self {
        let mut native_tree = ViewTree::new();
        let native_rt = RuntimeHandle::new(Arc::new(ManualAsyncBridge::new()));
        let mut native_driver = UiTurnDriver::<V, ()>::new(native_rt);
        let mut n_bridge = ViewTreeBridge::new(&mut native_tree, native_driver.event_queue());
        native_driver.mount_with_bridge(&mut n_bridge, &());

        let mut web_tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
        let web_rt = RuntimeHandle::new(Arc::new(ManualAsyncBridge::new()));
        let mut web_driver = UiTurnDriver::<V, ()>::new(web_rt);
        let mut w_bridge = WebDomTreeBridge::new(&mut web_tree, web_driver.event_queue());
        web_driver.mount_with_bridge(&mut w_bridge, &());

        drop(native_tree.build_paint_scene(428, 260));
        Self {
            native_tree,
            native_driver,
            web_tree,
            web_driver,
        }
    }

    fn flush_both(&mut self) {
        let mut n_bridge =
            ViewTreeBridge::new(&mut self.native_tree, self.native_driver.event_queue());
        let _ = self
            .native_driver
            .flush_turn_with_bridge(&mut n_bridge, &());
        let mut w_bridge = WebDomTreeBridge::new(&mut self.web_tree, self.web_driver.event_queue());
        let _ = self.web_driver.flush_turn_with_bridge(&mut w_bridge, &());
    }

    fn native_by_class(&self, cls: &str) -> Vec<BridgeNodeId> {
        self.native_tree.find_nodes_by_class(cls)
    }

    fn web_by_class(&self, cls: &str) -> Vec<DomNodeId> {
        self.web_tree.with_backend_ref(|b| {
            let mock = b
                .as_any()
                .and_then(|a| a.downcast_ref::<MockDomBackend>())
                .expect("MockDomBackend");
            let mut out = Vec::new();
            for &root in mock.roots() {
                collect_mock_by_class(mock, root, cls, &mut out);
            }
            out
        })
    }

    fn native_text(&self, cls: &str) -> String {
        let id = self.native_by_class(cls)[0];
        self.native_tree.node_text(id).unwrap_or_default()
    }

    fn web_text(&self, cls: &str) -> String {
        let id = self.web_by_class(cls)[0];
        self.web_tree.with_backend_ref(|b| {
            b.as_any()
                .and_then(|a| a.downcast_ref::<MockDomBackend>())
                .and_then(|m| m.node(id))
                .map(|n| n.text.clone())
                .unwrap_or_default()
        })
    }

    fn with_mock_mut<R>(&mut self, f: impl FnOnce(&mut MockDomBackend) -> R) -> R {
        self.web_tree.with_backend_mut(|b| {
            let mock = b
                .as_any_mut()
                .and_then(|a| a.downcast_mut::<MockDomBackend>())
                .expect("MockDomBackend");
            f(mock)
        })
    }

    fn with_mock<R>(&self, f: impl FnOnce(&MockDomBackend) -> R) -> R {
        self.web_tree.with_backend_ref(|b| {
            let mock = b
                .as_any()
                .and_then(|a| a.downcast_ref::<MockDomBackend>())
                .expect("MockDomBackend");
            f(mock)
        })
    }
}

impl<V: ComponentInstance<()>> Drop for DualSession<V> {
    fn drop(&mut self) {
        let mut n_bridge =
            ViewTreeBridge::new(&mut self.native_tree, self.native_driver.event_queue());
        self.native_driver.unmount_with_bridge(&mut n_bridge);
        let mut w_bridge = WebDomTreeBridge::new(&mut self.web_tree, self.web_driver.event_queue());
        self.web_driver.unmount_with_bridge(&mut w_bridge);
    }
}

fn collect_mock_by_class(
    mock: &MockDomBackend,
    id: DomNodeId,
    cls: &str,
    out: &mut Vec<DomNodeId>,
) {
    let Some(node) = mock.node(id) else {
        return;
    };
    if node.classes.iter().any(|c| c == cls) {
        out.push(id);
    }
    for &ch in &node.children {
        collect_mock_by_class(mock, ch, cls, out);
    }
}

fn push_native_input(tree: &mut ViewTree, id: BridgeNodeId, val: &str) {
    let _ = tree.set_focus_to_node(id);
    tree.set_node_attr(id, "value", "");
    let _ = tree.dispatch_text_input(val);
}

#[test]
fn t1_keydown_normalization_bubbling_unfocused_and_escape_keeps_input_focus() {
    let _guard = PARITY_COUNTER_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut s = DualSession::<ParityEventsView>::mount();
    let n_key = s.native_by_class("key-box")[0];
    let w_key = s.web_by_class("key-box")[0];

    // Unfocused root keydown (`E2`)
    let _ = s.native_tree.dispatch_key_down("ArrowDown");
    s.with_mock(|m| {
        let _ = m.dispatch_unfocused_keydown("ArrowDown");
    });
    s.flush_both();
    assert_eq!(s.native_text("log-out"), "root-key:ArrowDown");
    assert_eq!(s.web_text("log-out"), "root-key:ArrowDown");

    // Focused key normalization (`E1`) + ancestor bubbling (`E2`) without pre-normalizing Native.
    assert!(s.native_tree.set_focus_to_node(n_key));
    s.flush_both();
    for raw in [" ", "Space", "Super", "Enter", "Escape", "Process"] {
        let _ = s.native_tree.dispatch_key_down(raw);
        s.with_mock(|m| {
            let _ = m.dispatch_keydown(w_key, raw);
        });
        s.flush_both();
    }
    let n_log = s.native_text("log-out");
    let w_log = s.web_text("log-out");
    assert!(!n_log.contains("Process"), "native={n_log}");
    assert!(!w_log.contains("Process"), "web={w_log}");
    assert_eq!(
        n_log.matches("child-key: ,root-key: ").count(),
        2,
        "native={n_log}"
    );
    assert_eq!(
        w_log.matches("child-key: ,root-key: ").count(),
        2,
        "web={w_log}"
    );
    assert!(
        n_log.contains("child-key:Meta,root-key:Meta"),
        "native={n_log}"
    );
    assert!(
        n_log.contains("child-key:Enter,root-key:Enter"),
        "native={n_log}"
    );
    assert!(
        n_log.contains("child-key:Escape,root-key:Escape"),
        "native={n_log}"
    );
    assert!(w_log.contains("child-key: ,root-key: "), "web={w_log}");
    assert!(
        w_log.contains("child-key:Meta,root-key:Meta"),
        "web={w_log}"
    );
    assert!(
        w_log.contains("child-key:Enter,root-key:Enter"),
        "web={w_log}"
    );
    assert!(
        w_log.contains("child-key:Escape,root-key:Escape"),
        "web={w_log}"
    );

    // `<input>` `Escape` cancels preedit without blurring (`E6`)
    let n_in = s.native_by_class("text-in")[0];
    assert!(s.native_tree.set_focus_to_node(n_in));
    assert!(s.native_tree.ime_preedit("한", Some((3, 3))));
    let _ = s.native_tree.dispatch_key_escape();
    assert_eq!(s.native_tree.focused_node_id(), Some(n_in));
    assert_eq!(
        s.native_tree.focused_ime_state().map(|st| st.preedit),
        Some(String::new())
    );
}

#[test]
fn t2_form_controls_checkbox_range_submit_and_reset_parity() {
    let _guard = PARITY_COUNTER_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut s = DualSession::<ParityEventsView>::mount();
    let n_check = s.native_by_class("check-in")[0];
    let w_check = s.web_by_class("check-in")[0];
    let n_range = s.native_by_class("range-in")[0];
    let w_range = s.web_by_class("range-in")[0];
    let n_form = s.native_by_class("parity-form")[0];
    let w_form = s.web_by_class("parity-form")[0];

    // Checkbox `"true"` / `"false"` (`E3`) via real pointer click (runs control activation)
    let cb_rect = s
        .native_tree
        .node_layout(n_check)
        .expect("checkbox layout rect");
    let _ = s.native_tree.dispatch_click(
        cb_rect.x + cb_rect.width * 0.5,
        cb_rect.y + cb_rect.height * 0.5,
    );
    s.with_mock_mut(|m| m.dispatch_checked_input(w_check, true));
    s.flush_both();
    assert!(s.native_text("log-out").contains("check-input:true"));
    assert!(s.native_text("log-out").contains("check-change:true"));
    assert!(s.web_text("log-out").contains("check-input:true"));
    assert!(s.web_text("log-out").contains("check-change:true"));

    // `<input type="range">` drag fires input per step and change once on release (`E4`)
    s.native_tree.set_node_attr(n_range, "style", "");
    drop(s.native_tree.build_paint_scene(428, 260));
    let rect = s
        .native_tree
        .node_layout(n_range)
        .expect("range layout rect");
    let cy = rect.y + rect.height * 0.5;
    let _ = s
        .native_tree
        .dispatch_pointer_down(rect.x + rect.width * 0.2, cy);
    let _ = s
        .native_tree
        .dispatch_pointer_drag(rect.x + rect.width * 0.5, cy);
    let _ = s
        .native_tree
        .dispatch_pointer_drag(rect.x + rect.width * 0.8, cy);
    let _ = s.native_tree.dispatch_pointer_up();
    s.with_mock_mut(|m| {
        m.dispatch_input(w_range, "2");
        m.dispatch_input(w_range, "5");
        m.dispatch_input(w_range, "8");
        m.dispatch_change(w_range, "8");
    });
    s.flush_both();
    let n_changes = s.native_text("log-out").matches("range-change:").count();
    let w_changes = s.web_text("log-out").matches("range-change:").count();
    assert_eq!(n_changes, 1, "native log={}", s.native_text("log-out"));
    assert_eq!(w_changes, 1, "web log={}", s.web_text("log-out"));
    assert!(
        s.native_text("log-out").matches("range-input:").count() >= 2,
        "expected multiple range-input events on drag"
    );

    // `<form @submit>` and `<form @reset>` (`E5`)
    let _ = s.native_tree.submit_form(n_form);
    let _ = s.native_tree.reset_form(n_form);
    s.with_mock_mut(|m| {
        m.dispatch_submit(w_form);
        m.dispatch_reset(w_form);
    });
    s.flush_both();
    assert!(s.native_text("log-out").contains("submit,reset"));
    assert!(s.web_text("log-out").contains("submit,reset"));
}

#[test]
fn t3_click_stop_disabled_and_tabindex_focus_parity() {
    let _guard = PARITY_COUNTER_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut s = DualSession::<ParityEventsView>::mount();
    let n_bubble = s.native_by_class("bubble-btn")[0];
    let w_bubble = s.web_by_class("bubble-btn")[0];
    let n_stop = s.native_by_class("stop-btn")[0];
    let w_stop = s.web_by_class("stop-btn")[0];
    let n_key = s.native_by_class("key-box")[0];
    let n_neg = s.native_by_class("neg-tab")[0];

    let _ = s.native_tree.dispatch_click_node(n_bubble);
    s.with_mock(|m| m.dispatch_click_bubbling(w_bubble));
    let _ = s.native_tree.dispatch_click_node(n_stop);
    s.with_mock(|m| m.dispatch_click_bubbling(w_stop));
    s.flush_both();
    assert_eq!(
        s.native_text("log-out"),
        "child-click,parent-click,stop-click"
    );
    assert_eq!(s.web_text("log-out"), "child-click,parent-click,stop-click");

    // `tabindex="0"` participates in Tab order; `tabindex="-1"` is skipped by Tab (`E6`)
    let first_tab = s.native_tree.dispatch_key_tab(false);
    assert_eq!(first_tab, Some(n_key));
    let mut seen_neg_in_tab = false;
    for _ in 0..12 {
        if s.native_tree.dispatch_key_tab(false) == Some(n_neg) {
            seen_neg_in_tab = true;
            break;
        }
    }
    assert!(!seen_neg_in_tab, "tabindex=-1 must not enter Tab order");
    assert!(s.native_tree.set_focus_to_node(n_neg));
    s.flush_both();
    assert!(s.native_text("log-out").contains("neg-focus"));
}

#[test]
fn t4_t5_ime_lifecycle_and_controlled_value_rejection_parity() {
    let _guard = PARITY_COUNTER_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut s = DualSession::<ParityEventsView>::mount();
    let n_text = s.native_by_class("text-in")[0];
    let w_text = s.web_by_class("text-in")[0];
    let n_rej = s.native_by_class("reject-in")[0];
    let w_rej = s.web_by_class("reject-in")[0];

    // Web IME composition suppresses intermediate input + trailing duplicate + Escape cancel (`E8`)
    s.with_mock_mut(|m| {
        m.dispatch_ime_composition_input(w_text, "ㅎ", "한");
        m.dispatch_input(w_text, "한");
        m.dispatch_ime_composition_input(w_text, "한글", "한");
    });
    s.flush_both();
    assert_eq!(s.web_text("log-out"), "text-input:한");

    // Controlled `:value` rejection restores value on both Native and Web (`E9`)
    push_native_input(&mut s.native_tree, n_rej, "bad");
    s.with_mock_mut(|m| m.dispatch_input(w_rej, "bad"));
    s.flush_both();
    assert_eq!(s.native_tree.node_text(n_rej).as_deref(), Some("FIXED"));
    assert_eq!(
        s.with_mock(|m| m.node(w_rej).map(|n| n.value.clone())),
        Some("FIXED".to_string())
    );

    // Same-value controlled `:value` keeps `ime_target` and `pending_blur_commit` intact on Native (`E8`)
    assert!(s.native_tree.set_focus_to_node(n_text));
    assert!(s.native_tree.ime_preedit("가", Some((3, 3))));
    assert!(s.native_tree.set_focus_to_node(n_rej));
    assert_eq!(s.native_tree.node_text(n_text).as_deref(), Some("가"));
    s.native_tree.set_node_attr(n_text, "value", "가");
    assert!(s.native_tree.ime_commit("가나"));
    assert_eq!(s.native_tree.node_text(n_text).as_deref(), Some("가나"));
    assert_eq!(s.native_tree.node_text(n_rej).as_deref(), Some("FIXED"));
}

#[test]
fn t6_double_click_self_disable_and_unmounted_row_tombstone() {
    let _guard = PARITY_COUNTER_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut s = DualSession::<ParityEventsView>::mount();
    let n_once = s.native_by_class("once-btn")[0];
    let w_once = s.web_by_class("once-btn")[0];

    // Self-disabling button clicked twice with turn flush fires once on both (`E10`)
    let _ = s.native_tree.dispatch_click_node(n_once);
    s.flush_both();
    let _ = s.native_tree.dispatch_click_node(n_once);
    s.with_mock(|m| m.dispatch_click(w_once));
    s.flush_both();
    s.with_mock(|m| m.dispatch_click(w_once));
    s.flush_both();
    assert_eq!(s.native_text("log-out"), "once-click");
    assert_eq!(s.web_text("log-out"), "once-click");

    // Stale listener handle after row unmount emits zero zombie events (`I10`)
    let mut list = DualSession::<ParityListView>::mount();
    let n_seed = list.native_by_class("seed-btn")[0];
    let w_seed = list.web_by_class("seed-btn")[0];
    let _ = list.native_tree.dispatch_click_node(n_seed);
    list.with_mock(|m| m.dispatch_click(w_seed));
    list.flush_both();

    let w_del_0 = list.web_by_class("del-btn")[0];
    let stale_cb = list.with_mock(|m| m.click_handlers(w_del_0));
    list.with_mock(|m| m.dispatch_click(w_del_0));
    list.flush_both();
    assert_eq!(list.web_text("removed-out"), "1");
    for cb in stale_cb {
        cb();
    }
    list.flush_both();
    assert_eq!(list.web_text("removed-out"), "1");
}

#[test]
fn w2_w3_thousand_row_lis_minimal_move_and_dirty_pruning() {
    let _guard = PARITY_COUNTER_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut s = DualSession::<ParityListView>::mount();
    let n_seed = s.native_by_class("seed-btn")[0];
    let w_seed = s.web_by_class("seed-btn")[0];
    let _ = s.native_tree.dispatch_click_node(n_seed);
    s.with_mock(|m| m.dispatch_click(w_seed));
    s.flush_both();
    assert_eq!(s.native_by_class("row").len(), 1000);
    assert_eq!(s.web_by_class("row").len(), 1000);

    // W2: appending 1 row performs at most 1 `insert_before` move and preserves focused row.
    let w_row_input = s.web_by_class("row-input")[10];
    let w_blur_cbs = s.with_mock(|m| m.blur_handlers(w_row_input));
    assert!(
        !w_blur_cbs.is_empty(),
        "focused row input must expose a live blur handler"
    );
    let w_append = s.web_by_class("append-btn")[0];
    let n_append = s.native_by_class("append-btn")[0];
    s.with_mock_mut(|m| m.insert_before_calls = 0);
    let _ = s.native_tree.dispatch_click_node(n_append);
    s.with_mock(|m| m.dispatch_click(w_append));
    s.flush_both();
    let moves = s.with_mock(|m| m.insert_before_calls);
    assert_eq!(moves, 1, "append 1 row to 1000 must move <= 1 node");
    assert!(s.with_mock(|m| m.node(w_row_input).is_some()));
    assert_eq!(s.web_text("blur-out"), "");
    for cb in w_blur_cbs {
        cb();
    }
    s.flush_both();
    assert_eq!(s.web_text("blur-out"), "11");

    // W3: mutating 100 of 1001 rows keeps `turn_diff_visits` O(changed) (`100..=110`).
    let w_mut = s.web_by_class("mutate-btn")[0];
    s.with_mock(|m| m.dispatch_click(w_mut));
    reset_turn_diff_visits();
    let mut w_bridge = WebDomTreeBridge::new(&mut s.web_tree, s.web_driver.event_queue());
    assert!(
        s.web_driver.flush_turn_with_bridge(&mut w_bridge, &()),
        "mutating 100 rows must flush a dirty turn"
    );
    let visits = turn_diff_visits();
    assert!(
        (100..=110).contains(&visits),
        "expected O(changed) turn_diff_visits in 100..=110 for 100/1001 changed rows, got {visits}"
    );
    let row_inputs = s.web_by_class("row-input");
    assert_eq!(
        s.with_mock(|m| m.node(row_inputs[0]).map(|n| n.value.clone())),
        Some("mut-1".to_string())
    );
    assert_eq!(
        s.with_mock(|m| m.node(row_inputs[1]).map(|n| n.value.clone())),
        Some("row-2".to_string())
    );
}

#[test]
fn i5_chart_canvas_widget_parity_and_token_zero_ui_turns() {
    let _guard = PARITY_COUNTER_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let token = RedrawToken::new();
    let draw_count = Rc::new(Cell::new(0_u64));
    let dc_n = Rc::clone(&draw_count);
    let draw_n = CanvasDraw::new(move |ctx: &mut CanvasContext2D, size: Size| {
        let n = dc_n.get() + 1;
        dc_n.set(n);
        ctx.fill_rect(4.0, 4.0, (n as f32) * 5.0, size.height - 8.0, Color::WHITE);
    });
    let dc_w = Rc::new(Cell::new(0_u64));
    let dc_wc = Rc::clone(&dc_w);
    let draw_w = CanvasDraw::new(move |ctx: &mut CanvasContext2D, size: Size| {
        let n = dc_wc.get() + 1;
        dc_wc.set(n);
        ctx.fill_rect(4.0, 4.0, (n as f32) * 5.0, size.height - 8.0, Color::WHITE);
    });

    // NativeApp running ChartCanvasWidget via CanvasHost
    let mut native_app = NativeApp::<CanvasHost, (), ()>::builder(()).build();
    native_app.resize(Size::new(428.0, 260.0), 1.0);
    let mut commit = FrameCommit::with_capacity(428, 260, Color::TRANSPARENT, 64);
    native_app.commit(Timestamp(0), &mut commit);
    set_next_canvas_spec(draw_n, CanvasRedrawMode::Token(token.clone()));
    let (n_arm, n_canvas) = native_app.core_mut().with_tree_reactive(|tree| {
        (
            tree.find_nodes_by_class("arm-btn")[0],
            tree.find_nodes_by_class("krui-chart-canvas")[0],
        )
    });
    native_app.core_mut().with_tree_reactive(|tree| {
        tree.add_author_stylesheet(
            ".canvas-host .krui-chart-canvas { width: 428px; height: 260px; flex-shrink: 0; }",
        );
        let _ = tree.dispatch_click_node(n_arm);
    });
    native_app.commit(Timestamp(16_666_667), &mut commit);

    // WebDomTree running identical CanvasHost
    let mut web_tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let web_rt = RuntimeHandle::new(Arc::new(ManualAsyncBridge::new()));
    let mut web_driver = UiTurnDriver::<CanvasHost, ()>::new(web_rt);
    let mut w_bridge = WebDomTreeBridge::new(&mut web_tree, web_driver.event_queue());
    web_driver.mount_with_bridge(&mut w_bridge, &());
    set_next_canvas_spec(draw_w, CanvasRedrawMode::Token(token.clone()));
    let (w_arm, w_canvas) = web_tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        let mut arm = Vec::new();
        let mut cv = Vec::new();
        for &r in mock.roots() {
            collect_mock_by_class(mock, r, "arm-btn", &mut arm);
            collect_mock_by_class(mock, r, "krui-chart-canvas", &mut cv);
        }
        (arm[0], cv[0])
    });
    web_tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        mock.dispatch_click(w_arm);
    });
    let mut w_bridge = WebDomTreeBridge::new(&mut web_tree, web_driver.event_queue());
    let _ = web_driver.flush_turn_with_bridge(&mut w_bridge, &());
    web_tree.flush_dirty_canvases();

    // Native <-> Web identical CanvasCommand stream
    let native_cmds = native_app
        .core_mut()
        .with_tree_reactive(|tree| tree.canvas_commands(n_canvas).expect("native canvas cmds"));
    let web_cmds = web_tree.with_backend_ref(|b| {
        b.as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .and_then(|m| m.canvas_commands(w_canvas))
            .expect("web canvas cmds")
            .to_vec()
    });
    assert!(!native_cmds.is_empty());
    assert_eq!(native_cmds, web_cmds);

    // 20 RedrawToken bumps -> 20 redraws with 0 ui_turns, 0 layout_visits, 0 turn_diff_visits
    let baseline_draws = draw_count.get();
    reset_core_hot_path_counters();
    reset_turn_diff_visits();
    let mut ts = 33_333_334_u64;
    for _ in 0..20 {
        let _ = token.bump();
        native_app.commit(Timestamp(ts), &mut commit);
        ts = ts.saturating_add(16_666_667);
    }
    let counters = core_hot_path_counters();
    assert_eq!(draw_count.get() - baseline_draws, 20);
    assert_eq!(counters.ui_turns, 0, "Token bump must not run UI turns");
    assert_eq!(
        counters.layout_visits, 0,
        "Token bump must not run layout visits"
    );
    assert_eq!(turn_diff_visits(), 0, "Token bump must not diff UI tree");

    let mut w_bridge = WebDomTreeBridge::new(&mut web_tree, web_driver.event_queue());
    web_driver.unmount_with_bridge(&mut w_bridge);
}
