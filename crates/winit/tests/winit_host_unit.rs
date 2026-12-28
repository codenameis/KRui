//! Unit and headless integration tests for Step 4 (`krui-core` + `krui-winit`).

#![cfg(test)]
#![forbid(unsafe_code)]

use krui_core::{ViewFragment, ViewTree, caret_rect, key_name_for_keydown, route_key};
use krui_scene::RenderBackendPreference;
use krui_signals::{FrameClock, Signal, spawn_tokio_task};
use krui_style::{
    CompiledStyle, Dimension, DisplayMode, FlexDirection, LayoutRect, OverflowMode, PaintStyle,
    TextAlign, TextStyle,
};
use krui_ui_types::{
    A11yId, FocusState, ImeEvent, ImeFocusMode, KeyAction, KeyInfo, Mods, NodeId, TouchPhaseKind,
    ViewportInsets,
};
use krui_winit::{
    AnimationActivity, CARET_BLINK_IDLE_TIMEOUT, FRAME_PACE_120HZ, InputFocusState, MultiWindowApp,
    RecordedImeOp, RecordedImeSink, WindowFocusState, WindowIdleInput, WindowSpec,
    WinitImeStateCache, compute_window_idle_control_flow, key_info_from_logical_key,
    sync_ime_host_with_sink,
};
use std::cell::Cell;
use std::rc::Rc;
#[cfg(feature = "gpu")]
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::event_loop::ControlFlow;
use winit::keyboard::{Key, NativeKey};

fn box_style(w: f32, h: f32) -> CompiledStyle {
    let mut style = CompiledStyle::default();
    style.layout.display = DisplayMode::Flex;
    style.layout.flex_direction = FlexDirection::Column;
    style.layout.width = Dimension::Px(w);
    style.layout.height = Dimension::Px(h);
    style
}

fn aligned_input_style(w: f32, h: f32, pad: f32, align: TextAlign) -> CompiledStyle {
    let mut style = box_style(w, h);
    style.layout.padding.left = pad;
    style.layout.padding.right = pad;
    style.paint = PaintStyle::default();
    style.text = TextStyle {
        text_align: align,
        font_size: 16.0,
        ..TextStyle::default()
    };
    style
}

fn box_node(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    tag: &'static str,
    id: Option<&str>,
    style: CompiledStyle,
    (is_btn, is_inp): (bool, bool),
) -> NodeId {
    tree.create_compiled_node(
        parent,
        tag,
        krui_core::ElementAttrs {
            id: id.map(str::to_string),
            aria_label: None,
        },
        style,
        krui_core::ElementRoleFlags::NONE
            .with(krui_core::ElementRoleFlags::BUTTON, is_btn)
            .with(krui_core::ElementRoleFlags::INPUT, is_inp),
    )
}

fn assert_right_aligned_ime_and_overflow(tree: &mut ViewTree, rgt: NodeId) {
    assert!(tree.set_focus_to_node(rgt));
    let rgt_empty_area = tree
        .focused_ime_cursor_area()
        .expect("right empty ime area");
    assert!(
        rgt_empty_area.x > 175.0,
        "empty right x={}",
        rgt_empty_area.x
    );

    assert!(tree.dispatch_text_input("LongOverflowTextForScrollingCheck12345"));
    drop(tree.build_paint_scene(300, 200));
    let rgt_long = tree
        .focused_ime_cursor_area()
        .expect("right overflow ime area");
    assert!(
        rgt_long.x <= 198.0,
        "overflow caret clipped inside box x={}",
        rgt_long.x
    );
    let _ = caret_rect(
        LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 40.0,
        },
        &aligned_input_style(200.0, 40.0, 10.0, TextAlign::Right),
        0.0,
        2.0,
    );
}

#[test]
fn input_text_align_center_and_right_align_caret_and_ime_cursor_area() {
    let mut tree = ViewTree::new();
    let root = box_node(
        &mut tree,
        None,
        "div",
        None,
        box_style(300.0, 200.0),
        (false, false),
    );
    let cen = box_node(
        &mut tree,
        Some(root),
        "input",
        Some("c"),
        aligned_input_style(200.0, 40.0, 10.0, TextAlign::Center),
        (false, true),
    );
    let rgt = box_node(
        &mut tree,
        Some(root),
        "input",
        Some("r"),
        aligned_input_style(200.0, 40.0, 10.0, TextAlign::Right),
        (false, true),
    );
    drop(tree.build_paint_scene(300, 200));

    assert!(tree.set_focus_to_node(cen));
    let cen_empty_area = tree
        .focused_ime_cursor_area()
        .expect("center empty ime area");
    assert!(
        (85.0..=115.0).contains(&cen_empty_area.x),
        "empty center x={}",
        cen_empty_area.x
    );

    assert!(tree.dispatch_text_input("Hi"));
    drop(tree.build_paint_scene(300, 200));
    let cen_hi_area = tree.focused_ime_cursor_area().expect("center Hi ime area");
    assert!(
        cen_hi_area.x > cen_empty_area.x,
        "Hi cursor x={} vs empty {}",
        cen_hi_area.x,
        cen_empty_area.x
    );

    assert_right_aligned_ime_and_overflow(&mut tree, rgt);
}

#[test]
fn password_input_suppresses_ime_and_desktop_cursor_area() {
    let mut tree = ViewTree::new();
    let pw = tree.create_compiled_node(
        None,
        "input",
        krui_core::ElementAttrs {
            id: Some("pw".into()),
            aria_label: None,
        },
        aligned_input_style(220.0, 40.0, 8.0, TextAlign::Left),
        krui_core::ElementRoleFlags::INPUT.union(krui_core::ElementRoleFlags::SECRET),
    );
    drop(tree.build_paint_scene(300, 100));
    assert!(tree.set_focus_to_node(pw));

    let k = KeyInfo::Character {
        logical: "s".into(),
        text: Some("s".into()),
    };
    let action = tree.dispatch_routed_key(&k, Mods::default(), false);
    assert_eq!(action, KeyAction::InsertText("s".to_string()));
    assert_eq!(key_name_for_keydown(&k), "s");

    let _ = tree.dispatch_ime_event(ImeEvent::Preedit {
        text: "한".into(),
        cursor_offset: None,
    });
    assert_eq!(
        tree.dispatch_routed_key(&KeyInfo::Backspace, Mods::default(), false),
        KeyAction::Backspace
    );
    let routed = route_key(
        &KeyInfo::Backspace,
        Mods::default(),
        &FocusState {
            is_input_focused: true,
            ime: ImeFocusMode::Disabled,
        },
    );
    assert_eq!(routed, KeyAction::Backspace);

    let mut sink = RecordedImeSink::default();
    let mut cache = WinitImeStateCache::default();
    let mut app = krui_core::CoreApp::from_tree(tree);
    let ime_out = app.take_platform_output().ime;
    sync_ime_host_with_sink(&mut sink, &ime_out, &mut cache);
    assert!(sink.ops.contains(&RecordedImeOp::SetAllowed(false)));
    assert!(
        !sink
            .ops
            .iter()
            .any(|op| matches!(op, RecordedImeOp::SetCursorArea(_)))
    );
    assert!(A11yId::from(pw).0 > 0);
}

#[test]
fn wayland_unidentified_and_dead_key_fallback_preserves_printable_text() {
    let u = Key::Unidentified(NativeKey::Unidentified);
    let d = Key::Dead(Some('^'));
    assert_eq!(
        key_info_from_logical_key(&u, Some("g")),
        KeyInfo::Character {
            logical: "g".into(),
            text: Some("g".into())
        }
    );
    assert_eq!(
        key_info_from_logical_key(&d, Some("^")),
        KeyInfo::Character {
            logical: "^".into(),
            text: Some("^".into())
        }
    );
    assert_eq!(
        key_info_from_logical_key(&d, None),
        KeyInfo::Other(String::new())
    );
    assert_eq!(
        key_info_from_logical_key(&u, Some("\u{0007}")),
        KeyInfo::Other(String::new())
    );
}

#[test]
fn window_idle_control_flow_stops_blink_on_blur_and_after_10s() {
    let now = Instant::now();
    assert_eq!(
        compute_window_idle_control_flow(
            WindowIdleInput {
                animation: AnimationActivity::Idle,
                input_focus: InputFocusState::Focused,
                window_focus: WindowFocusState::Focused,
                idle_since_input: Duration::from_secs(2),
            },
            now
        ),
        ControlFlow::WaitUntil(now + Duration::from_millis(500))
    );
    assert_eq!(
        compute_window_idle_control_flow(
            WindowIdleInput {
                animation: AnimationActivity::Idle,
                input_focus: InputFocusState::Focused,
                window_focus: WindowFocusState::Focused,
                idle_since_input: CARET_BLINK_IDLE_TIMEOUT,
            },
            now
        ),
        ControlFlow::Wait
    );
    assert_eq!(
        compute_window_idle_control_flow(
            WindowIdleInput {
                animation: AnimationActivity::Idle,
                input_focus: InputFocusState::Focused,
                window_focus: WindowFocusState::Unfocused,
                idle_since_input: Duration::from_secs(1),
            },
            now
        ),
        ControlFlow::Wait
    );
    assert_eq!(
        compute_window_idle_control_flow(
            WindowIdleInput {
                animation: AnimationActivity::Active,
                input_focus: InputFocusState::Unfocused,
                window_focus: WindowFocusState::Unfocused,
                idle_since_input: Duration::from_secs(20),
            },
            now
        ),
        ControlFlow::WaitUntil(now + FRAME_PACE_120HZ)
    );
}

#[test]
fn preview_watcher_sleeps_and_interval_helper_honors_monitor_refresh() {
    let now = Instant::now();
    assert_eq!(
        krui_winit::compute_idle_control_flow(
            krui_winit::IdleControlInput {
                animation: AnimationActivity::Idle,
                caret: krui_winit::CaretBlinkState::Steady,
            },
            now
        ),
        ControlFlow::Wait,
        "preview watcher must be event-driven, not 150ms polling"
    );
    let hz60 = krui_winit::monitor_refresh_interval(Some(60_000));
    let hz144 = krui_winit::monitor_refresh_interval(Some(144_000));
    assert_eq!(
        krui_winit::compute_idle_control_flow_with_interval(
            krui_winit::IdleControlInput {
                animation: AnimationActivity::Active,
                caret: krui_winit::CaretBlinkState::Steady,
            },
            hz60,
            now
        ),
        ControlFlow::WaitUntil(now + hz60)
    );
    assert_eq!(
        krui_winit::compute_window_idle_control_flow_with_interval(
            WindowIdleInput {
                animation: AnimationActivity::Active,
                input_focus: InputFocusState::Unfocused,
                window_focus: WindowFocusState::Unfocused,
                idle_since_input: Duration::from_secs(20),
            },
            hz144,
            now
        ),
        ControlFlow::WaitUntil(now + hz144)
    );
}

#[test]
fn viewport_insets_scrolls_obscured_input_above_ime_and_clamps_on_hide() {
    let mut tree = ViewTree::new();
    let mut sc_style = box_style(320.0, 600.0);
    sc_style.layout.overflow = OverflowMode::Scroll;
    let sc = tree.create_compiled_node(
        None,
        "div",
        krui_core::ElementAttrs {
            id: Some("sc".into()),
            aria_label: None,
        },
        sc_style,
        krui_core::ElementRoleFlags::NONE,
    );
    let _spacer = tree.create_compiled_node(
        Some(sc),
        "div",
        krui_core::ElementAttrs::default(),
        box_style(300.0, 540.0),
        krui_core::ElementRoleFlags::NONE,
    );
    let inp = tree.create_compiled_node(
        Some(sc),
        "input",
        krui_core::ElementAttrs {
            id: Some("b_inp".into()),
            aria_label: None,
        },
        aligned_input_style(300.0, 44.0, 6.0, TextAlign::Left),
        krui_core::ElementRoleFlags::INPUT,
    );
    drop(tree.build_paint_scene(320, 600));
    assert!(tree.set_focus_to_node(inp));
    assert_eq!(tree.scroll_offset_y(sc), Some(0.0));

    tree.set_viewport_insets(
        ViewportInsets {
            ime_bottom: 280.0,
            ..Default::default()
        },
        600.0,
    );
    let scrolled = tree.scroll_offset_y(sc).unwrap_or(0.0);
    assert!(
        (260.0..=280.0).contains(&scrolled),
        "expected auto-scroll above 320px keyboard, got {scrolled}"
    );

    tree.set_viewport_insets(ViewportInsets::default(), 600.0);
    assert_eq!(tree.scroll_offset_y(sc), Some(0.0));
}

fn build_scrollable_touch_tree(clicks: Rc<Cell<u32>>) -> (ViewTree, NodeId) {
    let mut tree = ViewTree::new();
    let mut sc_style = box_style(300.0, 200.0);
    sc_style.layout.overflow = OverflowMode::Scroll;
    let sc = box_node(&mut tree, None, "div", None, sc_style, (false, false));
    let mut btn_style = box_style(280.0, 80.0);
    btn_style.layout.flex_shrink = 0.0;
    let btn = box_node(
        &mut tree,
        Some(sc),
        "button",
        None,
        btn_style,
        (true, false),
    );
    tree.set_on_click(btn, move || clicks.set(clicks.get() + 1));
    let mut tall_style = box_style(280.0, 1200.0);
    tall_style.layout.flex_shrink = 0.0;
    let _tall = box_node(&mut tree, Some(sc), "div", None, tall_style, (false, false));
    drop(tree.build_paint_scene(300, 200));
    (tree, sc)
}

#[test]
fn touch_slop_short_move_triggers_tap_and_long_drag_cancels_tap() {
    let clicks = Rc::new(Cell::new(0_u32));
    let (mut tree, _sc) = build_scrollable_touch_tree(Rc::clone(&clicks));
    let mut clock = FrameClock::new();

    assert!(tree.dispatch_touch(&mut clock, 1, TouchPhaseKind::Started, (50.0, 30.0), 0.016));
    assert!(!tree.dispatch_touch(&mut clock, 1, TouchPhaseKind::Moved, (54.0, 33.0), 0.016));
    assert!(tree.dispatch_touch(&mut clock, 1, TouchPhaseKind::Ended, (54.0, 33.0), 0.016));
    assert_eq!(clicks.get(), 1);

    assert!(tree.dispatch_touch(&mut clock, 2, TouchPhaseKind::Started, (50.0, 120.0), 0.016));
    assert!(tree.dispatch_touch(&mut clock, 2, TouchPhaseKind::Moved, (50.0, 40.0), 0.016));
    assert!(tree.dispatch_touch(&mut clock, 2, TouchPhaseKind::Ended, (50.0, 40.0), 0.016));
    assert_eq!(
        clicks.get(),
        1,
        "dragging past 8px slop must cancel button tap"
    );
}

#[test]
fn touch_drag_scrolls_starts_inertial_fling_and_cleans_up_on_completion() {
    let clicks = Rc::new(Cell::new(0_u32));
    let (mut tree, sc) = build_scrollable_touch_tree(Rc::clone(&clicks));
    let mut clock = FrameClock::new();

    // Establish initial focused button state from a prior tap before dragging off-button.
    let _ = tree.dispatch_touch(&mut clock, 1, TouchPhaseKind::Started, (50.0, 30.0), 0.016);
    let _ = tree.dispatch_touch(&mut clock, 1, TouchPhaseKind::Moved, (54.0, 33.0), 0.016);
    let _ = tree.dispatch_touch(&mut clock, 1, TouchPhaseKind::Ended, (54.0, 33.0), 0.016);

    assert!(tree.dispatch_touch(&mut clock, 2, TouchPhaseKind::Started, (50.0, 120.0), 0.016));
    assert!(tree.dispatch_touch(&mut clock, 2, TouchPhaseKind::Moved, (50.0, 40.0), 0.016));
    assert!(tree.dispatch_touch(&mut clock, 2, TouchPhaseKind::Ended, (50.0, 40.0), 0.016));

    let right_after_drag = tree.scroll_offset_y(sc).unwrap_or(0.0);
    assert!(
        right_after_drag > 50.0,
        "expected touch scroll, got {right_after_drag}"
    );
    assert!(
        clock.has_active_animations(),
        "expected inertial fling started"
    );

    for _ in 0..180 {
        let _ = clock.tick(1.0 / 60.0);
        if !clock.has_active_animations() {
            break;
        }
    }
    clock.prune_disposed_scopes();
    let after_fling = tree.scroll_offset_y(sc).unwrap_or(0.0);
    assert!(
        after_fling > right_after_drag,
        "fling did not advance scroll: {after_fling} <= {right_after_drag}"
    );
    assert_eq!(clock.active_callback_count(), 0);
    assert!(!tree.dispatch_ime_event(ImeEvent::Disabled));
}

#[test]
fn multi_window_app_isolates_sessions_shares_gpu_context_and_avoids_offscreen_alloc() {
    use krui_core::CoreApp;
    use krui_signals::RuntimeId;

    let mut app = MultiWindowApp::new(RenderBackendPreference::Auto);
    let rid0 = Rc::new(Cell::new(None::<RuntimeId>));
    let rid1 = Rc::new(Cell::new(None::<RuntimeId>));
    let rid0_c = Rc::clone(&rid0);
    let rid1_c = Rc::clone(&rid1);
    app.add_window(WindowSpec::new("Win A", 320, 240, move || {
        let mut core = CoreApp::new_isolated();
        rid0_c.set(Some(core.reactive_session().id()));
        core.with_tree_reactive(|tree| {
            let s = Signal::new(10_i32);
            let root = tree.create_compiled_node(
                None,
                "div",
                krui_core::ElementAttrs::default(),
                box_style(320.0, 240.0),
                krui_core::ElementRoleFlags::NONE,
            );
            tree.bind_dynamic_text(root, move || s.get().to_string());
            spawn_tokio_task(async { 1_u8 }, |_| {});
        });
        Box::new(core)
    }));
    app.add_window(WindowSpec::new("Win B", 320, 240, move || {
        let core = CoreApp::new_isolated();
        rid1_c.set(Some(core.reactive_session().id()));
        core.enter_reactive(|| {
            drop(ViewFragment::new(|tree, parent| {
                vec![tree.create_compiled_node(
                    parent,
                    "div",
                    krui_core::ElementAttrs::default(),
                    box_style(100.0, 40.0),
                    krui_core::ElementRoleFlags::NONE,
                )]
            }));
            let s = Signal::new(20_i32);
            assert_eq!(s.get(), 20);
        });
        Box::new(core)
    }));
    let sessions = app.build_headless_sessions();
    assert_eq!(sessions.len(), 2);
    assert_ne!(
        rid0.get().expect("win A runtime id"),
        rid1.get().expect("win B runtime id")
    );
    assert!(!sessions[0].renderer.has_offscreen_target());
    assert!(!sessions[1].renderer.has_offscreen_target());
    #[cfg(feature = "gpu")]
    match app.shared_gpu_context() {
        Some(shared) => {
            let g0 = sessions[0].renderer.gpu_context().expect("session 0 gpu");
            let g1 = sessions[1].renderer.gpu_context().expect("session 1 gpu");
            assert!(Arc::ptr_eq(&shared, &g0));
            assert!(Arc::ptr_eq(&shared, &g1));
        }
        None => {
            assert!(
                sessions[0].renderer.gpu_context().is_none()
                    && sessions[1].renderer.gpu_context().is_none(),
                "sessions must not silently allocate unshared GPU contexts when shared_gpu is None"
            );
        }
    }
}

#[test]
fn monitor_refresh_interval_supports_144_240_360_540hz_without_120hz_cap() {
    use krui_winit::monitor_refresh_interval;
    assert_eq!(
        monitor_refresh_interval(Some(144_000)),
        Duration::from_micros(6_944)
    );
    assert_eq!(
        monitor_refresh_interval(Some(240_000)),
        Duration::from_micros(4_167)
    );
    assert_eq!(
        monitor_refresh_interval(Some(360_000)),
        Duration::from_micros(2_778)
    );
    assert_eq!(
        monitor_refresh_interval(Some(540_000)),
        Duration::from_micros(1_852)
    );
    assert_eq!(
        monitor_refresh_interval(None),
        Duration::from_micros(16_667)
    );
}

#[test]
fn ime_cursor_area_cache_skips_subpixel_jitter_and_a11y_gates_preedit() {
    use krui_core::ViewTree;
    use krui_style::LayoutRect;
    use krui_ui_types::{ImeEvent, TextInputHost};
    use krui_winit::WinitTextInputHost;

    let mut tree = ViewTree::new();
    let mut style = box_style(160.0, 32.0);
    style.paint.background_color = krui_style::Color::WHITE;
    let inp = tree.create_compiled_node(
        None,
        "input",
        krui_core::ElementAttrs::default(),
        style,
        krui_core::ElementRoleFlags::INPUT,
    );
    assert!(tree.set_focus_to_node(inp));
    assert!(tree.needs_a11y_update());
    drop(tree.build_a11y_tree_update());
    assert!(!tree.needs_a11y_update());

    assert!(tree.dispatch_ime_event(ImeEvent::Preedit {
        text: "ㅎ".into(),
        cursor_offset: Some((0, 3)),
    }));
    assert!(tree.has_active_ime_preedit());
    assert!(!tree.needs_a11y_update());

    let _ = tree.set_caret_visible(false);
    assert!(!tree.needs_a11y_update());

    assert!(tree.dispatch_ime_event(ImeEvent::Commit("하".into())));
    assert!(!tree.has_active_ime_preedit());
    assert!(tree.needs_a11y_update());

    let mut sink = RecordedImeSink::default();
    let mut cache = WinitImeStateCache::default();
    let mut host = WinitTextInputHost::with_sink(&mut sink, Some(&mut cache));
    host.set_ime_cursor_area(LayoutRect {
        x: 10.0,
        y: 20.0,
        width: 2.0,
        height: 18.0,
    });
    host.set_ime_cursor_area(LayoutRect {
        x: 10.4,
        y: 20.3,
        width: 2.0,
        height: 18.0,
    });
    host.set_ime_cursor_area(LayoutRect {
        x: 12.0,
        y: 20.0,
        width: 2.0,
        height: 18.0,
    });
    assert_eq!(sink.ops.len(), 2);
}

#[test]
fn round14_headless_hooks_enter_isolated_reactive_session() {
    use krui_core::CoreApp;
    use krui_signals::{ReactiveSession, Signal};
    use krui_winit::{EngineSession, WindowEventHooks, run_headless_session};

    struct FlushHook(Signal<i32>);
    impl WindowEventHooks<CoreApp> for FlushHook {
        fn on_turn_flush(&mut self, session: &mut EngineSession<CoreApp>) -> bool {
            let sig = self.0;
            session.app().enter_reactive(|| sig.set(77));
            true
        }
    }

    let core = CoreApp::new_isolated();
    let rs = core.reactive_session().clone();
    let sig = rs.enter(|| Signal::new(1_i32));
    let mut session = EngineSession::new(core, 160, 120, RenderBackendPreference::ForceTinySkia);
    let outer = ReactiveSession::new();
    let mut hook = FlushHook(sig);
    outer.enter(|| run_headless_session(&mut session, &mut hook, 1));
    assert_eq!(rs.enter(|| sig.get()), 77);
}
