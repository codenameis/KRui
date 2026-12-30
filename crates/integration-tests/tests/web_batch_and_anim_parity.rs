#![cfg(test)]
//! Stage 10 (`T7`, `T8`) `BatchedDomBackend` single-flush / re-entrancy / `instantiate_static`
//! and animated hit-test + lockstep DOM/canvas `RedrawToken` parity suite.

use krui::{FrameCommit, HostedApp};
use krui_core::{CoreApp, ElementRoleFlags};
use krui_scene::{AnimCurve, AnimTarget, CompositorAnimSpec, LayerId};
use krui_style::Color;
use krui_ui_types::{
    CanvasContext2D, CanvasDraw, CanvasRedrawMode, DispatchedEvent, EventKind, EventModifiers,
    EventTargetId, RedrawToken, RetainedTreeBridge, Size, Timestamp, UiDomEventKind,
};
use krui_web::{
    BatchedDomBackend, MockDomBackend, StaticTemplateSpec, WebDomTree, WebDomTreeBridge,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

fn tpl(tag: &'static str, children: Vec<StaticTemplateSpec>) -> StaticTemplateSpec {
    StaticTemplateSpec {
        tag,
        children,
        ..StaticTemplateSpec::default()
    }
}

fn sample_table_svg_template() -> StaticTemplateSpec {
    let td = StaticTemplateSpec {
        tag: "td",
        text: Some("cell"),
        ..StaticTemplateSpec::default()
    };
    let svg = StaticTemplateSpec {
        tag: "svg",
        attrs: vec![("viewBox", "0 0 16 16")],
        ..StaticTemplateSpec::default()
    };
    let inp = StaticTemplateSpec {
        tag: "input",
        attrs: vec![("type", "text")],
        ..StaticTemplateSpec::default()
    };
    StaticTemplateSpec {
        tag: "div",
        classes: vec!["static-card"],
        children: vec![
            tpl("table", vec![tpl("tbody", vec![tpl("tr", vec![td])])]),
            svg,
            inp,
        ],
        ..StaticTemplateSpec::default()
    }
}

fn as_batched(b: &dyn krui_web::DomBackend) -> &BatchedDomBackend<MockDomBackend> {
    b.as_any()
        .and_then(|a| a.downcast_ref::<BatchedDomBackend<MockDomBackend>>())
        .expect("BatchedDomBackend")
}

fn assert_reentrant_flush_and_fallback(
    tree: &mut WebDomTree,
    events: &Rc<RefCell<Vec<DispatchedEvent>>>,
) {
    let (reentrant_target, detached_anchor, moved_child) = (
        tree.create_html_element(None, "div"),
        tree.create_html_element(None, "span"),
        tree.create_html_element(None, "em"),
    );
    assert!(tree.flush_dom_batch() >= 100);
    assert_eq!(tree.with_backend_ref(|b| as_batched(b).flush_count()), 1);
    tree.with_backend_mut(|b| {
        b.remove_node(detached_anchor);
        let _ = b.insert_before(Some(reentrant_target), moved_child, detached_anchor);
    });
    let (hook_ran, created_id) = (Arc::new(AtomicBool::new(false)), Rc::new(Cell::new(None)));
    let (hook_flag, hook_tree, hook_events, hook_created) = (
        Arc::clone(&hook_ran),
        tree.clone(),
        Rc::clone(events),
        Rc::clone(&created_id),
    );
    tree.with_backend_mut(|b| {
        b.as_any_mut()
            .and_then(|a| a.downcast_mut::<BatchedDomBackend<MockDomBackend>>())
            .expect("BatchedDomBackend")
            .inner_mut()
            .set_on_mutation_hook(move |m| {
                if matches!(m, krui_web::DomMutation::RemoveNode { .. })
                    && !hook_flag.swap(true, Ordering::AcqRel)
                {
                    let mut inner_t = hook_tree.clone();
                    inner_t.with_backend_ref(|_| ());
                    let created_p = inner_t.create_html_element(Some(reentrant_target), "p");
                    hook_created.set(Some(created_p));
                    inner_t.set_static_text(created_p, "created-reentrantly");
                    inner_t.set_static_text(reentrant_target, "reentrant-ok");
                    let _ = inner_t.flush_dom_batch();
                    hook_events.borrow_mut().push(DispatchedEvent {
                        target: EventTargetId(999),
                        kind: EventKind::Blur,
                    });
                }
            });
    });
    assert!(tree.flush_dom_batch() >= 2 && hook_ran.load(Ordering::Acquire));
    assert_eq!(events.borrow().len(), 1);
    let created_p = created_id.get().expect("re-entrant create_html_element");
    assert_ne!(created_p, krui_web::DomNodeId(0));
    tree.with_backend_ref(|b| {
        let batched = as_batched(b);
        let mock = batched.inner();
        let (rt, cp) = (mock.node(reentrant_target), mock.node(created_p));
        let mc = mock.node(moved_child);
        assert_eq!(
            (
                rt.map(|n| n.text.as_str()),
                cp.map(|n| n.text.as_str()),
                cp.and_then(|n| n.parent),
                mc.and_then(|n| n.parent),
            ),
            (
                Some("reentrant-ok"),
                Some("created-reentrantly"),
                Some(reentrant_target),
                Some(reentrant_target),
            )
        );
        assert!(batched.insert_before_fallbacks() >= 1);
    });
    tree.with_backend_mut(|b| b.remove_node(reentrant_target));
}

#[test]
fn t7_batched_dom_single_flush_sync_blur_reentrancy_and_instantiate_static() {
    let mut tree =
        WebDomTree::with_backend(Box::new(BatchedDomBackend::new(MockDomBackend::new())));
    tree.register_static_template("card-v1", sample_table_svg_template());
    let events = Rc::new(RefCell::new(Vec::<DispatchedEvent>::new()));

    // 100 mount/unmount cycles of `instantiate_static` with single batch flush per turn.
    let mut mounted = Vec::with_capacity(100);
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, Rc::clone(&events));
        for idx in 0..100_u64 {
            let root = bridge
                .instantiate_static(None, "card-v1")
                .expect("static template instantiated");
            bridge.set_event_listener(
                root,
                UiDomEventKind::Blur,
                EventModifiers::default(),
                EventTargetId(idx + 1),
            );
            mounted.push(root);
        }
    }
    let pending_before = tree.with_backend_ref(|b| as_batched(b).pending_len());
    assert!(pending_before >= 100);
    assert_reentrant_flush_and_fallback(&mut tree, &events);

    // Capture a stale blur callback before unmount; tombstone must disarm BEFORE flush (`I10`/`T7`).
    let stale_blur = tree.with_backend_ref(|b| {
        let batched = as_batched(b);
        let root_id = batched.inner().roots()[0];
        batched.inner().blur_handlers(root_id)
    });
    {
        let mut bridge = WebDomTreeBridge::new(&mut tree, Rc::clone(&events));
        for node in mounted {
            bridge.unmount(node);
        }
    }
    // Invoke stale blur BEFORE `flush_dom_batch()` — tombstone is already disarmed!
    events.borrow_mut().clear();
    for cb in stale_blur {
        cb();
    }
    assert!(
        events.borrow().is_empty(),
        "unmounted node tombstone must suppress events prior to batch flush"
    );

    let _ = tree.flush_dom_batch();
    let (roots_left, listeners_left) = tree.with_backend_ref(|b| {
        let batched = as_batched(b);
        (
            batched.inner().roots().len(),
            batched.inner().active_listener_count(),
        )
    });
    assert_eq!(roots_left, 0, "all 100 static instances must unmount");
    assert_eq!(listeners_left, 0, "zero leaked listeners after unmount");
}

#[test]
fn t8_animated_hit_test_and_single_raf_dom_plus_redraw_token() {
    // Part A: Native animated hit-testing (forward, reverse non-culled, opacity:0 + pointer-events:none)
    let mut app = CoreApp::new();
    let btn_hits = Arc::new(AtomicU32::new(0));
    let bg_hits = Arc::new(AtomicU32::new(0));
    let btn_hits_c = Arc::clone(&btn_hits);
    let bg_hits_c = Arc::clone(&bg_hits);
    let btn_id = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        tree.add_author_stylesheet(
            ".root { position: relative; width: 400px; height: 200px; }
             .bg { position: absolute; left: 0px; top: 0px; width: 400px; height: 200px; }
             .mover { position: absolute; left: 0px; top: 0px; width: 60px; height: 40px; }
             .ghost { position: absolute; left: 0px; top: 80px; width: 80px; height: 40px; opacity: 0; pointer-events: none; }",
        );
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(root, &["root"]);
        let bg = tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(bg, &["bg"]);
        tree.set_on_click(bg, move || {
            bg_hits_c.fetch_add(1, Ordering::Relaxed);
        });
        let btn =
            tree.create_element_node(Some(root), "button", None, None, ElementRoleFlags::BUTTON);
        tree.set_element_classes(btn, &["mover"]);
        tree.set_on_click(btn, move || {
            btn_hits_c.fetch_add(1, Ordering::Relaxed);
        });
        let ghost =
            tree.create_element_node(Some(root), "button", None, None, ElementRoleFlags::BUTTON);
        tree.set_element_classes(ghost, &["ghost"]);
        btn
    });
    app.resize(Size::new(400.0, 200.0), 1.0);
    let mut commit = FrameCommit::with_capacity(400, 200, Color::TRANSPARENT, 32);
    app.commit(Timestamp(0), &mut commit);

    // Forward translateX(0 -> 200px) hits at live position x=220 at t=1s
    app.tree_mut().start_compositor_anim(CompositorAnimSpec {
        layer_id: LayerId(btn_id.index),
        target: AnimTarget::TranslateX,
        start_at: Timestamp(0),
        duration_us: 1_000_000,
        from: 0.0,
        to: 200.0,
        curve: AnimCurve::Linear,
    });
    app.commit(Timestamp(0), &mut commit);
    app.note_presented(Timestamp::from_micros(1_000_000));
    let _ = app.tree_mut().dispatch_click(220.0, 20.0);
    assert_eq!(btn_hits.load(Ordering::Relaxed), 1);

    // Reverse translateX(200 -> 0px) hits back at x=20 without getting culled
    app.tree_mut().start_compositor_anim(CompositorAnimSpec {
        layer_id: LayerId(btn_id.index),
        target: AnimTarget::TranslateX,
        start_at: Timestamp::from_micros(1_000_000),
        duration_us: 1_000_000,
        from: 200.0,
        to: 0.0,
        curve: AnimCurve::Linear,
    });
    app.commit(Timestamp::from_micros(1_000_000), &mut commit);
    app.note_presented(Timestamp::from_micros(2_000_000));
    let _ = app.tree_mut().dispatch_click(20.0, 20.0);
    assert_eq!(btn_hits.load(Ordering::Relaxed), 2);

    // opacity:0 + pointer-events:none passes click straight through to background
    let _ = app.tree_mut().dispatch_click(20.0, 100.0);
    assert_eq!(bg_hits.load(Ordering::Relaxed), 1);

    // Part B: Web single-rAF lockstep (DOM batch flush -> RedrawToken canvas flush)
    let mut web_tree = WebDomTree::new_batched();
    let token = RedrawToken::new();
    let draws = Rc::new(Cell::new(0_u64));
    let draws_c = Rc::clone(&draws);
    let draw = CanvasDraw::new(move |ctx: &mut CanvasContext2D, _size: Size| {
        let next = draws_c.get() + 1;
        draws_c.set(next);
        ctx.fill_rect(0.0, 0.0, next as f32 * 4.0, 12.0, Color::WHITE);
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut bridge = WebDomTreeBridge::new(&mut web_tree, events);
    let root = bridge.create_element(None, "div");
    let canvas = bridge.create_element(Some(root), "canvas");
    bridge.bind_canvas(canvas, CanvasRedrawMode::Token(token.clone()), draw);
    assert!(web_tree.flush_dom_batch() > 0);
    web_tree.flush_dirty_canvases();

    let flushes_after_mount = web_tree.with_backend_ref(|b| {
        b.as_any()
            .and_then(|a| a.downcast_ref::<BatchedDomBackend<MockDomBackend>>())
            .expect("BatchedDomBackend")
            .flush_count()
    });
    let draws_after_mount = draws.get();
    for _ in 0..10 {
        let _ = token.bump();
        let _ = web_tree.flush_dom_batch();
        web_tree.flush_dirty_canvases();
    }
    assert_eq!(draws.get() - draws_after_mount, 10);
    let flushes_after_tokens = web_tree.with_backend_ref(|b| {
        b.as_any()
            .and_then(|a| a.downcast_ref::<BatchedDomBackend<MockDomBackend>>())
            .expect("BatchedDomBackend")
            .flush_count()
    });
    assert_eq!(
        flushes_after_tokens, flushes_after_mount,
        "token-only canvas redraws must emit zero extra DOM batch flushes"
    );
}

static COLD_REVIEW_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn find_layer_box_tx(scene: &krui_scene::PaintScene, layer_id: LayerId) -> Option<f32> {
    scene
        .primitives
        .iter()
        .zip(scene.prim_layer_ids.iter())
        .find_map(|(p, lid)| match (p, lid) {
            (krui_scene::DrawPrimitive::StyledBox { transform, .. }, Some(id))
                if *id == layer_id =>
            {
                Some(transform.tx)
            }
            _ => None,
        })
}

fn click_at(app: &mut CoreApp, x: f32, y: f32, now: Timestamp) {
    drop(app.input(krui::HostInputEvent::PointerButton {
        x,
        y,
        button: krui_ui_types::PointerButton::Primary,
        pressed: true,
        mods: krui_ui_types::Mods::default(),
        now,
    }));
    drop(app.input(krui::HostInputEvent::PointerButton {
        x,
        y,
        button: krui_ui_types::PointerButton::Primary,
        pressed: false,
        mods: krui_ui_types::Mods::default(),
        now,
    }));
}

fn linear_anim(
    layer_id: LayerId,
    target: AnimTarget,
    duration_us: u64,
    from: f32,
    to: f32,
) -> CompositorAnimSpec {
    CompositorAnimSpec {
        layer_id,
        target,
        start_at: Timestamp(0),
        duration_us,
        from,
        to,
        curve: AnimCurve::Linear,
    }
}

type LifecycleNodes = (
    krui_ui_types::NodeId,
    krui_ui_types::NodeId,
    krui_ui_types::NodeId,
);

fn setup_lifecycle_app(hits: Arc<AtomicU32>) -> (CoreApp, LifecycleNodes) {
    let mut app = CoreApp::new();
    let ids = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        tree.add_author_stylesheet(
            ".root { width: 400px; height: 240px; }
             .btn { position: absolute; left: 0px; top: 0px; width: 40px; height: 20px; background-color: rgb(60, 140, 240); }
             .card { width: 100px; height: 40px; background-color: rgb(30, 40, 50); }
             .scroll { width: 200px; height: 80px; overflow: scroll; }
             .tall { width: 400px; height: 400px; }",
        );
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(root, &["root"]);
        let btn =
            tree.create_element_node(Some(root), "button", None, None, ElementRoleFlags::BUTTON);
        tree.set_element_classes(btn, &["btn"]);
        tree.set_on_click(btn, move || {
            hits.fetch_add(1, Ordering::Relaxed);
        });
        let card = tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(card, &["card"]);
        let _child =
            tree.create_element_node(Some(card), "span", None, None, ElementRoleFlags::NONE);
        let scroller =
            tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(scroller, &["scroll"]);
        let tall =
            tree.create_element_node(Some(scroller), "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(tall, &["tall"]);
        (btn, scroller, card)
    });
    (app, ids)
}

#[test]
fn cold_review_compositor_lifecycle_cache_scroll_and_matrix_invariants() {
    let _guard = COLD_REVIEW_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    krui::reset_reactive_runtime();
    let hits = Arc::new(AtomicU32::new(0));
    let (mut app, (btn_id, scroller_id, cached_parent_id)) = setup_lifecycle_app(Arc::clone(&hits));

    app.resize(Size::new(400.0, 240.0), 1.0);
    let mut commit = FrameCommit::with_capacity(400, 240, Color::TRANSPARENT, 64);
    let t0 = Timestamp(0);
    let t_half = Timestamp::from_micros(500_000);
    app.commit(t0, &mut commit);

    // #8: Retained subtree cache must not drop prim_layer_ids across repeated commits.
    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId(cached_parent_id.index),
        AnimTarget::TranslateY,
        1_000_000,
        0.0,
        20.0,
    ));
    app.commit(t0, &mut commit);
    assert!(
        find_layer_box_tx(&commit.scene, LayerId(cached_parent_id.index)).is_some(),
        "first commit must tag animated subtree"
    );
    app.invalidate_damage();
    app.commit(t_half, &mut commit);
    assert!(
        find_layer_box_tx(&commit.scene, LayerId(cached_parent_id.index)).is_some(),
        "second commit must keep animated subtree tagged"
    );

    // #7: Unmounting an animated node clears compositor anims/layers so recycled slots stay clean.
    assert!(app.tree_mut().unmount(cached_parent_id));
    app.commit(t_half, &mut commit);
    assert!(
        !commit
            .anims
            .specs
            .iter()
            .any(|s| s.layer_id.node_index() == cached_parent_id.index)
            && commit.layers.get(LayerId(cached_parent_id.index)).is_none()
            && commit
                .layers
                .get(LayerId::scroll_content(cached_parent_id.index))
                .is_none(),
        "unmount must remove compositor anim and layer state"
    );

    // #9: Single-axis ScrollY inertia stop preserves scroll_x and adds onto base scroll_y.
    assert!(app.tree_mut().set_scroll_offsets(scroller_id, 120.0, 50.0));
    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId(scroller_id.index),
        AnimTarget::ScrollY,
        10_000_000,
        0.0,
        500.0,
    ));
    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId::scroll_content(scroller_id.index),
        AnimTarget::ScrollY,
        1_000_000,
        0.0,
        200.0,
    ));
    app.commit(t_half, &mut commit);
    assert_eq!(
        commit
            .anims
            .specs
            .iter()
            .filter(
                |s| s.layer_id.node_index() == scroller_id.index && s.target == AnimTarget::ScrollY
            )
            .count(),
        1,
        "scroll spec must deduplicate LayerId(idx) and LayerId::scroll_content(idx)"
    );
    app.note_presented(t_half);
    assert_eq!(
        app.tree_mut().stop_compositor_scroll_inertia(scroller_id),
        Some((120.0, 150.0))
    );

    // #13: Combined TranslateX + ScaleX + RotateRad hits exact anim_tx * base center (90, 40).
    for (target, to) in [
        (AnimTarget::TranslateX, 200.0),
        (AnimTarget::ScaleX, 3.0),
        (AnimTarget::RotateRad, std::f32::consts::PI),
    ] {
        let from = if target == AnimTarget::ScaleX {
            1.0
        } else {
            0.0
        };
        app.tree_mut().start_compositor_anim(linear_anim(
            LayerId(btn_id.index),
            target,
            1_000_000,
            from,
            to,
        ));
    }
    app.commit(t_half, &mut commit);
    app.note_presented(t_half);
    click_at(&mut app, 90.0, 40.0, t_half);
    assert_eq!(hits.load(Ordering::Relaxed), 1);
}

fn find_box_tag_by_bg(scene: &krui_scene::PaintScene, target: Color) -> Option<Option<LayerId>> {
    scene
        .primitives
        .iter()
        .enumerate()
        .find_map(|(i, p)| match p {
            krui_scene::DrawPrimitive::StyledBox {
                background_color, ..
            } if *background_color == target => {
                Some(scene.prim_layer_ids.get(i).copied().flatten())
            }
            _ => None,
        })
}

type D1D2D4Nodes = (
    krui_ui_types::NodeId,
    krui_ui_types::NodeId,
    krui_ui_types::NodeId,
    krui_ui_types::NodeId,
    krui_ui_types::NodeId,
);

fn setup_d1_d2_d4_app(
    parent_hits: Arc<AtomicU32>,
    scroll_hits: Arc<AtomicU32>,
) -> (CoreApp, D1D2D4Nodes) {
    let mut app = CoreApp::new();
    let ids = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        tree.add_author_stylesheet(
            ".root { width: 400px; height: 240px; }
             .scaled-parent { position: absolute; left: 0px; top: 0px; width: 100px; height: 60px; transform: scale(2); transform-origin: 0 0; }
             .s-btn { position: absolute; left: 0px; top: 0px; width: 40px; height: 20px; background-color: rgb(60, 140, 240); }
             .scroll { position: absolute; left: 0px; top: 100px; width: 200px; height: 80px; overflow: scroll; background-color: rgb(15, 25, 35); }
             .tall { width: 300px; height: 400px; }
             .sc-btn { position: absolute; left: 10px; top: 100px; width: 60px; height: 20px; background-color: rgb(200, 90, 40); }",
        );
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(root, &["root"]);
        let sp = tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(sp, &["scaled-parent"]);
        let sb = tree.create_element_node(Some(sp), "button", None, None, ElementRoleFlags::BUTTON);
        tree.set_element_classes(sb, &["s-btn"]);
        tree.set_on_click(sb, move || {
            parent_hits.fetch_add(1, Ordering::Relaxed);
        });
        let sc = tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(sc, &["scroll"]);
        let tall = tree.create_element_node(Some(sc), "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(tall, &["tall"]);
        let scb =
            tree.create_element_node(Some(tall), "button", None, None, ElementRoleFlags::BUTTON);
        tree.set_element_classes(scb, &["sc-btn"]);
        tree.set_on_click(scb, move || {
            scroll_hits.fetch_add(1, Ordering::Relaxed);
        });
        let wrap = tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
        let mid = tree.create_element_node(Some(wrap), "div", None, None, ElementRoleFlags::NONE);
        let leaf = tree.create_element_node(Some(mid), "span", None, None, ElementRoleFlags::NONE);
        tree.set_inline_style(
            leaf,
            "display: block; width: 20px; height: 20px; background-color: rgb(10, 200, 30);",
        );
        (root, sb, sc, scb, wrap)
    });
    (app, ids)
}

#[test]
fn cold_review_d1_d2_d4_transformed_parent_scroll_and_tagging() {
    let _guard = COLD_REVIEW_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    krui::reset_reactive_runtime();
    let parent_hits = Arc::new(AtomicU32::new(0));
    let scroll_hits = Arc::new(AtomicU32::new(0));
    let (mut app, (_root, s_btn, scroller, sc_btn, wrapper)) =
        setup_d1_d2_d4_app(Arc::clone(&parent_hits), Arc::clone(&scroll_hits));

    app.resize(Size::new(400.0, 240.0), 1.0);
    let mut commit = FrameCommit::with_capacity(400, 240, Color::TRANSPARENT, 64);
    let (t0, t_half) = (Timestamp(0), Timestamp::from_micros(500_000));
    app.commit(t0, &mut commit);

    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId(s_btn.index),
        AnimTarget::TranslateX,
        1_000_000,
        0.0,
        200.0,
    ));
    assert!(app.tree_mut().set_scroll_offsets(scroller, 0.0, 50.0));
    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId(scroller.index),
        AnimTarget::ScrollY,
        1_000_000,
        0.0,
        80.0,
    ));
    app.tree_mut().start_compositor_anim(linear_anim(
        LayerId(wrapper.index),
        AnimTarget::TranslateY,
        1_000_000,
        0.0,
        12.0,
    ));
    app.commit(t_half, &mut commit);
    app.note_presented(t_half);

    assert_eq!(
        find_box_tag_by_bg(&commit.scene, Color::rgb(15, 25, 35)),
        Some(None),
        "scroller box must stay untagged (#3)"
    );
    assert_eq!(
        find_box_tag_by_bg(&commit.scene, Color::rgb(200, 90, 40)),
        Some(Some(LayerId::scroll_content(scroller.index))),
        "scrolled child StyledBox must carry scroll_content LayerId (#3/#12)"
    );
    assert_eq!(
        find_box_tag_by_bg(&commit.scene, Color::rgb(10, 200, 30)),
        Some(Some(LayerId(wrapper.index))),
        "transparent wrapper child StyledBox must carry wrapper LayerId tag (D4)"
    );
    let mut composed = krui_scene::PaintScene::new(400, 240, Color::TRANSPARENT);
    let _ = krui_scene::apply_compositor_anims_to_scene(
        &commit.scene,
        &mut composed,
        &commit.layers,
        &commit.anims,
        t_half,
    );
    assert_eq!(
        find_layer_box_tx(&composed, LayerId(s_btn.index)),
        Some(200.0),
        "composed Scale(2) * T(100, 0) must translate (0,0) to x=200"
    );
    click_at(&mut app, 240.0, 20.0, t_half);
    assert_eq!(
        parent_hits.load(Ordering::Relaxed),
        1,
        "D2 hit at (240, 20)"
    );
    click_at(&mut app, 140.0, 20.0, t_half);
    assert_eq!(
        parent_hits.load(Ordering::Relaxed),
        1,
        "D2 miss at (140, 20)"
    );
    // Base sc_btn was y=150..170; anim_sc=40 moves it to screen y=110..130.
    click_at(&mut app, 40.0, 120.0, t_half);
    assert_eq!(
        scroll_hits.load(Ordering::Relaxed),
        1,
        "D1 compositor-scrolled button {sc_btn:?} must match press/release hit test at y=120"
    );
    click_at(&mut app, 40.0, 160.0, t_half);
    assert_eq!(
        scroll_hits.load(Ordering::Relaxed),
        1,
        "D1 old un-scrolled position y=160 must miss"
    );
}

#[test]
fn cold_review_nested_animated_layers_and_deferred_z_neg() {
    let _guard = COLD_REVIEW_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    krui::reset_reactive_runtime();
    let mut app = CoreApp::new();
    let nested_hits = Arc::new(AtomicU32::new(0));
    let nh_c = Arc::clone(&nested_hits);
    let (np, nc) = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        tree.set_inline_style(root, "width: 400px; height: 240px;");
        let np = tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
        tree.set_inline_style(
            np,
            "position: absolute; left: 0px; top: 40px; width: 120px; height: 40px;",
        );
        let nc =
            tree.create_element_node(Some(np), "button", None, None, ElementRoleFlags::BUTTON);
        tree.set_inline_style(
            nc,
            "position: absolute; left: 0px; top: 0px; width: 40px; height: 20px; background-color: rgb(90, 30, 210);",
        );
        tree.set_on_click(nc, move || {
            nh_c.fetch_add(1, Ordering::Relaxed);
        });
        let neg = tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
        tree.set_inline_style(
            neg,
            "position: relative; z-index: -1; width: 10px; height: 10px;",
        );
        (np, nc)
    });
    app.resize(Size::new(400.0, 240.0), 1.0);
    let mut commit = FrameCommit::with_capacity(400, 240, Color::TRANSPARENT, 64);
    let (t0, t_half) = (Timestamp(0), Timestamp::from_micros(500_000));
    for (nid, to) in [(np, 200.0), (nc, 40.0)] {
        app.tree_mut().start_compositor_anim(CompositorAnimSpec {
            layer_id: LayerId(nid.index),
            target: AnimTarget::TranslateX,
            start_at: t0,
            duration_us: 1_000_000,
            from: 0.0,
            to,
            curve: AnimCurve::Linear,
        });
    }
    app.commit(t_half, &mut commit);
    app.note_presented(t_half);
    let mut composed = krui_scene::PaintScene::new(400, 240, Color::TRANSPARENT);
    let _ = krui_scene::apply_compositor_anims_to_scene(
        &commit.scene,
        &mut composed,
        &commit.layers,
        &commit.anims,
        t_half,
    );
    assert_eq!(find_layer_box_tx(&composed, LayerId(nc.index)), Some(120.0));
    click_at(&mut app, 140.0, 50.0, t_half);
    assert_eq!(
        nested_hits.load(Ordering::Relaxed),
        1,
        "nested hit at (140, 50)"
    );
}

#[test]
fn cold_review_dual_frame_commit_slots_track_scene_gen() {
    let _guard = COLD_REVIEW_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    krui::reset_reactive_runtime();
    let mut app = CoreApp::new();
    let btn_id = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        tree.add_author_stylesheet(
            ".root { width: 200px; height: 100px; }
             .btn { width: 80px; height: 40px; background-color: rgb(10, 20, 30); }",
        );
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(root, &["root"]);
        let btn =
            tree.create_element_node(Some(root), "button", None, None, ElementRoleFlags::BUTTON);
        tree.set_element_classes(btn, &["btn"]);
        btn
    });
    app.resize(Size::new(200.0, 100.0), 1.0);
    let mut slot_a = FrameCommit::with_capacity(200, 100, Color::TRANSPARENT, 32);
    let mut slot_b = FrameCommit::with_capacity(200, 100, Color::TRANSPARENT, 32);

    app.commit(Timestamp(0), &mut slot_a);
    let gen_a = slot_a.scene_gen;
    assert!(gen_a > 0);

    app.with_tree_reactive(|tree| {
        tree.set_inline_style(btn_id, "background-color: rgb(200, 40, 20);");
    });
    app.commit(Timestamp(16_667), &mut slot_b);
    assert!(!slot_b.scene_unchanged);
    assert_ne!(slot_b.scene_gen, gen_a);

    app.commit(Timestamp(33_334), &mut slot_a);
    assert!(
        !slot_a.scene_unchanged,
        "stale alternate FrameCommit slot must refresh"
    );
    assert_eq!(slot_a.scene_gen, slot_b.scene_gen);

    app.commit(Timestamp(50_000), &mut slot_a);
    assert!(slot_a.scene_unchanged);
}
