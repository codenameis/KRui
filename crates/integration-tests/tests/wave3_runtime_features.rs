//! End-to-end Wave 3 verification:
//! 1. Compiler diagnostics for `use:*` quotes and `animate:flip` scoping (`<for key=...>`).
//! 2. `Resource<T>` monotonic generation-based cancellation, out-of-order rejection, `refetch`, and `Scope` cleanup.
//! 3. Keep-Alive `Router` / `Navigator` / `<RouterOutlet>` lifecycle (`route_scope` vs `mount_scope`, Setup-Once, `on_frame` pause/resume, unmounted node safety).
//! 4. `use:*` directives (`()` re-run vs `DirectiveControl::on_update`, pointer capture) + keyed `<for animate:flip>` Tier-1 FLIP transitions with 0 extra relayouts and `.is-dragging { transition: none; }` snap.

#![forbid(unsafe_code)]

use krui::*;
use krui_compiler::compile_krui_source;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

#[derive(Default)]
struct RaceHarness {
    next_req_id: u32,
    started_ids: Vec<u32>,
    dropped_ids: Vec<u32>,
    ready_values: HashMap<u32, String>,
    wakers: HashMap<u32, Waker>,
}

struct ControllableFuture {
    req_id: u32,
    harness: Rc<RefCell<RaceHarness>>,
    resolved: bool,
}

impl Future for ControllableFuture {
    type Output = String;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let maybe_ready = self
            .harness
            .borrow()
            .ready_values
            .get(&self.req_id)
            .cloned();
        if let Some(val) = maybe_ready {
            self.resolved = true;
            Poll::Ready(val)
        } else {
            self.harness
                .borrow_mut()
                .wakers
                .insert(self.req_id, cx.waker().clone());
            Poll::Pending
        }
    }
}

impl Drop for ControllableFuture {
    fn drop(&mut self) {
        if !self.resolved {
            self.harness.borrow_mut().dropped_ids.push(self.req_id);
        }
    }
}

fn spawn_manual_fetch(harness: &Rc<RefCell<RaceHarness>>) -> ControllableFuture {
    let mut guard = harness.borrow_mut();
    guard.next_req_id += 1;
    let req_id = guard.next_req_id;
    guard.started_ids.push(req_id);
    ControllableFuture {
        req_id,
        harness: Rc::clone(harness),
        resolved: false,
    }
}

fn finish_request(harness: &Rc<RefCell<RaceHarness>>, req_id: u32, payload: &str) {
    let waker = {
        let mut guard = harness.borrow_mut();
        guard.ready_values.insert(req_id, payload.to_string());
        guard.wakers.remove(&req_id)
    };
    if let Some(w) = waker {
        w.wake();
    }
}

fn wake_stale_request(harness: &Rc<RefCell<RaceHarness>>, req_id: u32, payload: &str) {
    let waker = {
        let mut guard = harness.borrow_mut();
        guard.ready_values.insert(req_id, payload.to_string());
        guard.wakers.remove(&req_id)
    };
    if let Some(w) = waker {
        w.wake();
    }
}

#[test]
fn rejects_invalid_wave3_directive_and_flip_syntax() {
    for (bad, needle) in [
        (r#"<div use:foo="{bar}" />"#, "use:foo"),
        (r#"<div use:foo="bar" />"#, "use:foo"),
        (r#"<div animate:unknown />"#, "animate:flip"),
        (
            r#"<ul><for each={item in items} key={item.id}><li animate:flip={x}>{item.title}</li></for></ul>"#,
            "animate:flip",
        ),
        (r#"<div><span animate:flip /></div>"#, "animate:flip"),
        (
            r#"<ul><for each={item in items}><li animate:flip>{item}</li></for></ul>"#,
            "key",
        ),
    ] {
        let err = compile_krui_source(bad).expect_err("expected CompileError");
        assert!(
            err.message.contains(needle),
            "expected diagnostic containing `{needle}` for `{bad}`, got: {}",
            err.message
        );
    }

    compile_krui_source(
        r#"<ul><for each={item in items} key={item.id}><li animate:flip use:bare_act use:opts_act={cfg}>{item.title}</li></for></ul>"#,
    )
    .expect("valid `use:*` and keyed `animate:flip` must compile");
}

#[test]
fn resource_cancels_stale_out_of_order_futures_refetches_and_disposes() {
    reset_reactive_runtime();
    let harness = Rc::new(RefCell::new(RaceHarness::default()));
    let user_id = signal(1_u32);

    let h_fetch = Rc::clone(&harness);
    let res = resource(
        move || user_id.get(),
        move |_id| {
            let h = Rc::clone(&h_fetch);
            async move { spawn_manual_fetch(&h).await }
        },
    );

    assert!(res.is_loading());
    assert_eq!(res.get(), None);
    assert_eq!(harness.borrow().started_ids, vec![1]);

    // Changing input while request #1 is in-flight cancels #1 immediately and starts #2.
    user_id.set(2);
    assert_eq!(harness.borrow().started_ids, vec![1, 2]);
    assert_eq!(harness.borrow().dropped_ids, vec![1]);
    assert!(res.is_loading());

    // Newer request #2 settles first.
    finish_request(&harness, 2, "user-2");
    let _ = poll_async_tasks();
    assert_eq!(res.get(), Some("user-2".to_string()));
    assert!(!res.is_loading());
    res.with(|v| assert_eq!(v.as_deref(), Some("user-2")));

    // Waking a stale handle captured before #1 dropped must never overwrite #2's result.
    wake_stale_request(&harness, 1, "stale-user-1");
    let _ = poll_async_tasks();
    assert_eq!(res.get(), Some("user-2".to_string()));

    assert_resource_refetch_and_child_scope_dispose(res, user_id, &harness);
}

fn assert_resource_refetch_and_child_scope_dispose(
    res: Resource<String>,
    user_id: Signal<u32>,
    harness: &Rc<RefCell<RaceHarness>>,
) {
    // Refetch keeps last value accessible while re-entering loading state.
    res.refetch();
    assert_eq!(harness.borrow().started_ids, vec![1, 2, 3]);
    assert!(res.is_loading());
    finish_request(harness, 3, "user-2-refetched");
    let _ = poll_async_tasks();
    assert_eq!(res.get(), Some("user-2-refetched".to_string()));
    assert!(!res.is_loading());

    // Disposing an owning child scope drops its in-flight future cleanly.
    let child_scope = Scope::new();
    let h_child = Rc::clone(harness);
    let child_res = child_scope.resource(
        move || user_id.get(),
        move |_id| {
            let h = Rc::clone(&h_child);
            async move { spawn_manual_fetch(&h).await }
        },
    );
    assert!(child_res.is_loading());
    assert_eq!(harness.borrow().started_ids, vec![1, 2, 3, 4]);
    child_scope.dispose();
    assert_eq!(harness.borrow().dropped_ids, vec![1, 4]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppRoute {
    Main,
    Settings,
}

#[derive(Clone)]
struct RouterProbe {
    setup_runs: Rc<Cell<usize>>,
    settings_disposed: Rc<Cell<bool>>,
    frame_ticks: Signal<i32>,
    local_snapshot: Rc<Cell<i32>>,
}

fn build_keep_alive_router(probe: RouterProbe) -> Router<AppRoute> {
    create_router(AppRoute::Main, move |route| match route {
        AppRoute::Main => {
            probe.setup_runs.set(probe.setup_runs.get() + 1);
            let local_count = signal(0_i32);
            let shared = use_shared::<Signal<i32>>().expect("shared counter available");
            let nav = use_navigator::<AppRoute>().expect("navigator available");
            let ticks = probe.frame_ticks;
            let snap = Rc::clone(&probe.local_snapshot);
            on_frame(move |_dt| ticks.update(|n| *n += 1));
            snap.set(local_count.get_untracked());
            let frag = krui!(
                r#"
                <div id="main-page" style="display: flex; flex-direction: column; width: 320px; height: 180px;">
                    <span id="main-readout">{local_count}:{shared}:{ticks}</span>
                    <button id="inc-local" style="width: 100px; height: 32px;" onclick={move || {
                        local_count.update(|n| *n += 1);
                        snap.set(local_count.get_untracked());
                    }}>"Inc"</button>
                    <button id="go-settings" style="width: 100px; height: 32px;" onclick={move || nav.push(AppRoute::Settings)}>"Settings"</button>
                </div>
            "#
            );
            assert!(frag.is_repeatable());
            frag
        }
        AppRoute::Settings => {
            let nav = use_navigator::<AppRoute>().expect("navigator available");
            let shared = use_shared::<Signal<i32>>().expect("shared counter available");
            let disposed_flag = Rc::clone(&probe.settings_disposed);
            Scope::current().on_cleanup(move || disposed_flag.set(true));
            krui!(
                r#"
                <div id="settings-page" style="display: flex; flex-direction: column; width: 320px; height: 180px;">
                    <button id="bump-shared" style="width: 100px; height: 32px;" onclick={move || shared.update(|n| *n += 5)}>"Bump"</button>
                    <button id="go-back" style="width: 100px; height: 32px;" onclick={move || { let _ = nav.back(); }}>"Back"</button>
                </div>
            "#
            )
        }
    })
}

fn click_id(session: &mut EngineSession, id: &str) {
    let nid = session.tree.find_by_id(id).expect("element id present");
    let rect = session.tree.node_layout(nid).expect("element laid out");
    assert!(
        session
            .tree
            .dispatch_click(rect.x + rect.width * 0.5, rect.y + rect.height * 0.5),
        "click on `{id}` failed"
    );
}

#[test]
fn keep_alive_router_preserves_state_pauses_on_frame_and_protects_unmounted_nodes() {
    reset_reactive_runtime();
    let shared_counter = signal(10_i32);
    provide_shared(shared_counter);
    let probe = RouterProbe {
        setup_runs: Rc::new(Cell::new(0)),
        settings_disposed: Rc::new(Cell::new(false)),
        frame_ticks: signal(0),
        local_snapshot: Rc::new(Cell::new(0)),
    };
    let router = build_keep_alive_router(probe.clone());
    let nav = router.navigator();

    let mut session = EngineSession::new(360, 220, RenderBackendPreference::CpuFallback);
    session.tree.mount_with(|| {
        krui! {
            <div id="shell" style="width: 360px; height: 220px;">
                <RouterOutlet router={router} />
            </div>
        }
    });

    let _ = session.step_frame(1.0 / 60.0);
    assert_eq!(probe.setup_runs.get(), 1);
    assert_eq!(probe.frame_ticks.get(), 1);

    click_id(&mut session, "inc-local");
    click_id(&mut session, "inc-local");
    let _ = session.step_frame(1.0 / 60.0);
    assert_eq!(probe.local_snapshot.get(), 2);
    assert_eq!(probe.frame_ticks.get(), 2);
    let old_main_readout = session.tree.find_by_id("main-readout").expect("readout");
    assert_eq!(
        session.tree.node_text(old_main_readout).as_deref(),
        Some("2:10:2")
    );

    // Push Settings -> Main DOM nodes are immediately unmounted, Main route_scope is paused.
    click_id(&mut session, "go-settings");
    let _ = session.step_frame(1.0 / 60.0);
    assert!(session.tree.find_by_id("main-page").is_none());
    assert!(session.tree.find_by_id("settings-page").is_some());
    assert_eq!(session.tree.node_text(old_main_readout), None);

    // Updating shared signal while Main is inactive must not touch unmounted DOM nodes.
    click_id(&mut session, "bump-shared");
    shared_counter.set(99);
    let ticks_before_pause = probe.frame_ticks.get();
    for _ in 0..3 {
        let _ = session.step_frame(1.0 / 60.0);
    }
    assert_eq!(
        probe.frame_ticks.get(),
        ticks_before_pause,
        "`on_frame` on inactive route must be paused"
    );

    assert_router_back_restore_and_replace(&mut session, &nav, &probe, ticks_before_pause);
}

fn assert_router_back_restore_and_replace(
    session: &mut EngineSession,
    nav: &Navigator<AppRoute>,
    probe: &RouterProbe,
    ticks_before_pause: i32,
) {
    // Pop Settings -> Main restores without re-running setup (setup_runs == 1), local & shared sync.
    click_id(session, "go-back");
    assert_eq!(probe.setup_runs.get(), 1);
    assert!(probe.settings_disposed.get());
    let _ = session.step_frame(1.0 / 60.0);
    assert_eq!(
        probe.frame_ticks.get(),
        ticks_before_pause + 1,
        "`on_frame` must resume on back()"
    );
    let restored_readout = session.tree.find_by_id("main-readout").expect("restored");
    let restored_txt = session.tree.node_text(restored_readout).expect("text");
    assert!(
        restored_txt.starts_with("2:99:"),
        "expected preserved local `2` and updated shared `99`, got `{restored_txt}`"
    );

    // `replace` replaces and disposes the outgoing top entry.
    probe.settings_disposed.set(false);
    nav.push(AppRoute::Settings);
    let _ = session.step_frame(1.0 / 60.0);
    nav.replace(AppRoute::Main);
    assert!(probe.settings_disposed.get());
}

#[derive(Clone, Default)]
struct DirectiveCounters {
    bare_mounts: Rc<Cell<usize>>,
    bare_cleanups: Rc<Cell<usize>>,
    unit_mounts: Rc<Cell<usize>>,
    unit_cleanups: Rc<Cell<usize>>,
    ctrl_mounts: Rc<Cell<usize>>,
    ctrl_latest: Rc<Cell<i32>>,
    ctrl_destroys: Rc<Cell<usize>>,
}

#[test]
fn directives_support_bare_unit_rerun_and_stateful_control_updates() {
    reset_reactive_runtime();
    let counts = DirectiveCounters::default();
    let opt_sig = signal(10_i32);

    let bare_c = counts.clone();
    let track_bare = move |ctx: DirectiveContext| {
        bare_c.bare_mounts.set(bare_c.bare_mounts.get() + 1);
        let cl = Rc::clone(&bare_c.bare_cleanups);
        ctx.on_cleanup(move || cl.set(cl.get() + 1));
    };

    let unit_c = counts.clone();
    let track_unit = move |ctx: DirectiveContext, _val: i32| {
        unit_c.unit_mounts.set(unit_c.unit_mounts.get() + 1);
        let cl = Rc::clone(&unit_c.unit_cleanups);
        ctx.on_cleanup(move || cl.set(cl.get() + 1));
    };

    let ctrl_c = counts.clone();
    let track_ctrl = move |_ctx: DirectiveContext, val: i32| -> DirectiveControl<i32> {
        ctrl_c.ctrl_mounts.set(ctrl_c.ctrl_mounts.get() + 1);
        ctrl_c.ctrl_latest.set(val);
        let upd = Rc::clone(&ctrl_c.ctrl_latest);
        let dst = Rc::clone(&ctrl_c.ctrl_destroys);
        DirectiveControl::on_update(move |next| upd.set(next))
            .with_on_destroy(move || dst.set(dst.get() + 1))
    };

    let mut tree = ViewTree::new();
    let mounted = tree.mount_with(|| {
        krui!(
            r#"
            <div id="dir-host" use:track_bare use:track_unit={opt_sig} use:track_ctrl={opt_sig}>
                "Directive"
            </div>
        "#
        )
    });
    assert_eq!(counts.bare_mounts.get(), 1);
    assert_eq!(counts.unit_mounts.get(), 1);
    assert_eq!(counts.ctrl_mounts.get(), 1);
    assert_eq!(counts.ctrl_latest.get(), 10);

    opt_sig.set(25);
    assert_eq!(counts.unit_cleanups.get(), 1);
    assert_eq!(counts.unit_mounts.get(), 2);
    assert_eq!(counts.ctrl_mounts.get(), 1);
    assert_eq!(counts.ctrl_latest.get(), 25);

    for nid in mounted {
        tree.unmount(nid);
    }
    assert_eq!(counts.bare_cleanups.get(), 1);
    assert_eq!(counts.unit_cleanups.get(), 2);
    assert_eq!(counts.ctrl_destroys.get(), 1);
}

#[derive(Clone)]
struct FlipRow {
    id: u32,
    label: String,
    recorder: Rc<RefCell<HashMap<u32, NodeId>>>,
    captured_moves: Rc<Cell<usize>>,
    on_swap: Rc<dyn Fn()>,
}

fn drag_reorder(ctx: DirectiveContext, row: FlipRow) {
    row.recorder.borrow_mut().insert(row.id, ctx.node_id());
    let down_ctx = ctx.clone();
    ctx.on_pointer_down(move |_| {
        let _ = down_ctx.set_pointer_capture();
        down_ctx.set_class("is-dragging", true);
    });
    let move_ctx = ctx.clone();
    let moves = Rc::clone(&row.captured_moves);
    ctx.on_pointer_move(move |_| {
        moves.set(moves.get() + 1);
        move_ctx.set_translate3d(0.0, 12.0, 0.0);
    });
    let up_ctx = ctx.clone();
    let on_swap = Rc::clone(&row.on_swap);
    ctx.on_pointer_up(move |_| {
        let _ = up_ctx.release_pointer_capture();
        up_ctx.clear_transform_override();
        (on_swap)();
    });
}

fn flip_rows_fixture(
    recorder: &Rc<RefCell<HashMap<u32, NodeId>>>,
    captured_moves: &Rc<Cell<usize>>,
) -> (EngineSession, Signal<Vec<FlipRow>>) {
    let rows_sig: Signal<Vec<FlipRow>> = signal(Vec::new());
    let swap_cb: Rc<dyn Fn()> = Rc::new(move || {
        rows_sig.update(|list| {
            if list.len() == 2 {
                list.swap(0, 1);
            }
        });
    });
    rows_sig.set(vec![
        FlipRow {
            id: 1,
            label: "First".to_string(),
            recorder: Rc::clone(recorder),
            captured_moves: Rc::clone(captured_moves),
            on_swap: Rc::clone(&swap_cb),
        },
        FlipRow {
            id: 2,
            label: "Second".to_string(),
            recorder: Rc::clone(recorder),
            captured_moves: Rc::clone(captured_moves),
            on_swap: swap_cb,
        },
    ]);

    let mut session = EngineSession::new(260, 220, RenderBackendPreference::CpuFallback);
    session.tree.mount_with(|| {
        krui!(
            r#"
            <style>
                .list { display: flex; flex-direction: column; width: 240px; height: 200px; }
                .item { width: 200px; height: 48px; background-color: #334455; transition: transform 200ms linear; }
                .item.is-dragging { transition: none; }
            </style>
            <div class="list">
                <for each={row in rows_sig} key={row.id}>
                    <div class="item" animate:flip use:drag_reorder={row}>{row.label}</div>
                </for>
            </div>
        "#
        )
    });
    (session, rows_sig)
}

#[test]
fn animate_flip_and_pointer_capture_reorder_without_relayout_during_playback() {
    reset_reactive_runtime();
    let recorder: Rc<RefCell<HashMap<u32, NodeId>>> = Rc::new(RefCell::new(HashMap::new()));
    let captured_moves = Rc::new(Cell::new(0_usize));
    let (mut session, _rows_sig) = flip_rows_fixture(&recorder, &captured_moves);

    let _ = session.step_frame(1.0 / 120.0);
    let node_a = *recorder.borrow().get(&1).expect("node 1 recorded");
    let node_b = *recorder.borrow().get(&2).expect("node 2 recorded");
    let rect_a = session.tree.node_layout(node_a).expect("rect_a");
    let rect_b = session.tree.node_layout(node_b).expect("rect_b");
    assert!((rect_a.y - 0.0).abs() < 0.5);
    assert!((rect_b.y - 48.0).abs() < 0.5);

    // Drag with pointer capture: moving outside node_a still invokes its pointermove listener.
    assert!(session
        .tree
        .dispatch_pointer_down(rect_a.x + 20.0, rect_a.y + 20.0));
    assert!(session.tree.dispatch_pointer_move(250.0, 210.0));
    assert!(captured_moves.get() >= 1);
    let _ = session.step_frame(1.0 / 120.0);

    // Release triggers reorder `[1, 2] -> [2, 1]` while node_a has `.is-dragging { transition: none; }`.
    assert!(session.tree.dispatch_pointer_up_at(250.0, 210.0));
    let _ = session.tree.build_paint_scene(260, 220);

    let relayouts_after_swap = session.tree.relayout_passes();
    let paint_a = session.tree.node_effective_paint(node_a).expect("paint_a");
    let paint_b = session.tree.node_effective_paint(node_b).expect("paint_b");
    assert!(
        paint_a.transform.translate_y.abs() < 0.01,
        "dragged item with `transition: none` must have 0 residual offset, got {}",
        paint_a.transform.translate_y
    );
    assert!(
        paint_b.transform.translate_y > 40.0,
        "neighbor item must receive positive FLIP invert dy (~48px), got {}",
        paint_b.transform.translate_y
    );
    assert!(session.tree.has_active_transitions());

    for _ in 0..20 {
        let frame = session.step_frame(0.015);
        assert!(!frame.layout_ran, "FLIP playback must not relayout");
    }
    assert_eq!(session.tree.relayout_passes(), relayouts_after_swap);
    assert!(!session.tree.has_active_transitions());
    let settled_b = session
        .tree
        .node_effective_paint(node_b)
        .expect("settled_b");
    assert!(settled_b.transform.translate_y.abs() < 0.01);
}
