//! Phase 1 vertical slice tests for `krui-android-ffi` (`#![forbid(unsafe_code)]`):
//! Korean IME composition + mid-composition focus change, emoji UTF-16 bridge ops,
//! password keyboard hint, soft-keyboard inset auto-scroll, touch slop/fling, surface recovery,
//! stale handle safety, and secret-masked `AccessTree` semantics.

#![forbid(unsafe_code)]

use krui_a11y::{AccessTree, SemanticRole};
use krui_android_ffi::{
    AndroidSession, create_registered_session, destroy_registered_session, with_registered_session,
};
use krui_core::{CoreApp, ElementAttrs, ElementRoleFlags, ViewTree};
use krui_host_api::{Frame, HostEnvPatch, HostInputEvent, HostedApp, InputOutcome, PollOutcome};
use krui_scene::{FrameDamageOutput, PaintScene};
use krui_signals::{ReactiveSession, Signal};
use krui_style::{Color, CompiledStyle, Dimension, DisplayMode, FlexDirection, OverflowMode};
use krui_ui_types::{NodeId, Size, Timestamp, UiWaker};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

struct SharedCoreApp {
    inner: Rc<RefCell<CoreApp>>,
    scene: PaintScene,
    damage: FrameDamageOutput,
}

impl SharedCoreApp {
    fn new(core: Rc<RefCell<CoreApp>>, w: u32, h: u32) -> Self {
        Self {
            inner: core,
            scene: PaintScene::new(w.max(1), h.max(1), Color::TRANSPARENT),
            damage: FrameDamageOutput::default(),
        }
    }
}

impl HostedApp for SharedCoreApp {
    fn set_waker(&mut self, waker: Arc<dyn UiWaker>) {
        self.inner.borrow_mut().set_waker(waker);
    }

    fn resize(&mut self, size: Size, scale: f32) {
        self.inner.borrow_mut().resize(size, scale);
    }

    fn configure(&mut self, patch: HostEnvPatch) {
        self.inner.borrow_mut().configure(patch);
    }

    fn invalidate_damage(&mut self) {
        self.inner.borrow_mut().invalidate_damage();
    }

    fn trim_idle_memory(&mut self) {
        self.inner.borrow_mut().trim_idle_memory();
    }

    fn poll(&mut self, now: Timestamp) -> PollOutcome {
        self.inner.borrow_mut().poll(now)
    }

    fn input(&mut self, event: HostInputEvent) -> InputOutcome {
        self.inner.borrow_mut().input(event)
    }

    fn frame(&mut self, now: Timestamp) -> Frame<'_> {
        let mut core = self.inner.borrow_mut();
        let f = core.frame(now);
        self.scene = f.scene.clone();
        self.damage = f.damage.clone();
        let did_relayout = f.did_relayout;
        let next_frame = f.next_frame;
        let platform = f.platform;
        drop(core);
        Frame {
            scene: &self.scene,
            damage: &self.damage,
            did_relayout,
            next_frame,
            platform,
        }
    }

    fn semantics(&mut self) -> AccessTree {
        self.inner.borrow_mut().semantics()
    }

    fn ime_output(&self) -> krui_host_api::ImeOutput {
        self.inner.borrow().ime_output()
    }
}

struct TestSession {
    core: Rc<RefCell<CoreApp>>,
    reactive_session: ReactiveSession,
    session: AndroidSession,
}

impl TestSession {
    fn new(width_px: u32, height_px: u32, scale_factor: f32, prefer_gpu: bool) -> Self {
        let raw = CoreApp::new_isolated();
        let reactive_session = raw.reactive_session().clone();
        let core = Rc::new(RefCell::new(raw));
        let adapter = SharedCoreApp::new(Rc::clone(&core), width_px, height_px);
        let session = AndroidSession::with_app(
            Box::new(adapter),
            width_px,
            height_px,
            scale_factor,
            prefer_gpu,
        );
        Self {
            core,
            reactive_session,
            session,
        }
    }

    fn with_tree<R>(&self, f: impl FnOnce(&ViewTree) -> R) -> R {
        let core = self.core.borrow();
        f(core.tree())
    }

    fn with_tree_reactive<R>(&self, f: impl FnOnce(&mut ViewTree) -> R) -> R {
        let mut core = self.core.borrow_mut();
        core.with_tree_reactive(f)
    }
}

fn box_style(w: f32, h: f32) -> CompiledStyle {
    let mut style = CompiledStyle::default();
    style.layout.display = DisplayMode::Flex;
    style.layout.flex_direction = FlexDirection::Column;
    style.layout.width = Dimension::Px(w);
    style.layout.height = Dimension::Px(h);
    style.layout.flex_shrink = 0.0;
    style
}

fn input_style(w: f32, h: f32) -> CompiledStyle {
    let mut style = box_style(w, h);
    style.layout.padding.left = 8.0;
    style.layout.padding.right = 8.0;
    style
}

fn mount_ime_inputs(ts: &TestSession) -> (NodeId, NodeId, NodeId, Signal<String>, Signal<String>) {
    ts.with_tree_reactive(|tree| {
        let s1 = Signal::new(String::new());
        let s2 = Signal::new(String::new());
        let pw_sig = Signal::new(String::new());
        let root = tree.create_compiled_node(
            None,
            "div",
            ElementAttrs::default(),
            box_style(400.0, 600.0),
            ElementRoleFlags::NONE,
        );
        let id1 = add_bound_input(tree, root, "i1", s1, false);
        let id2 = add_bound_input(tree, root, "i2", s2, false);
        let pw = add_bound_input(tree, root, "pw", pw_sig, true);
        (id1, id2, pw, s1, s2)
    })
}

fn add_bound_input(
    tree: &mut ViewTree,
    parent: NodeId,
    id: &str,
    sig: Signal<String>,
    is_password: bool,
) -> NodeId {
    let nid = tree.create_compiled_node(
        Some(parent),
        "input",
        ElementAttrs {
            id: Some(id.to_string()),
            aria_label: None,
        },
        input_style(360.0, 44.0),
        ElementRoleFlags::INPUT.with(ElementRoleFlags::SECRET, is_password),
    );
    tree.bind_dynamic_text(nid, move || sig.get());
    tree.set_on_input(nid, move |v| sig.set(v));
    nid
}

#[test]
fn android_korean_ime_focus_move_pins_ime_target_and_password_reports_kind() {
    let mut ts = TestSession::new(800, 1200, 2.0, false);
    assert_eq!(ts.session.logical_size(), (400, 600));
    let (id1, id2, pw_id, s1, s2) = mount_ime_inputs(&ts);
    ts.session.step_frame(0.016);

    assert!(ts.with_tree_reactive(|t| t.set_focus_to_node(id1)));
    assert!(ts.session.should_show_keyboard());
    assert_eq!(ts.session.input_kind_code(), 0);

    assert!(ts.session.set_composing_text("ㅎ", 1));
    assert!(ts.session.set_composing_text("하", 1));
    assert!(ts.session.set_composing_text("한", 1));

    assert!(ts.with_tree_reactive(|t| t.set_focus_to_node(id2)));
    assert!(ts.session.finish_composing_text());
    assert!(ts.session.commit_text("둘", 1));
    ts.reactive_session.enter(|| {
        assert_eq!(s1.get(), "한");
        assert_eq!(s2.get(), "둘");
    });
    let _ = ts.with_tree_reactive(|t| t.set_focus_to_node(pw_id));
    assert!(ts.session.should_show_keyboard());
    assert_eq!(ts.session.input_kind_code(), 1);
}

#[test]
fn android_emoji_utf16_selection_and_delete_surrounding_preserve_utf8() {
    let mut ts = TestSession::new(400, 300, 1.0, false);
    let inp = ts.with_tree_reactive(|tree| {
        let sig = Signal::new("안녕🚀끝".to_string());
        let n = tree.create_compiled_node(
            None,
            "input",
            ElementAttrs::default(),
            input_style(300.0, 44.0),
            ElementRoleFlags::INPUT,
        );
        tree.set_static_text(n, "안녕🚀끝");
        tree.set_on_input(n, move |v| sig.set(v));
        n
    });
    ts.session.step_frame(0.016);
    assert!(ts.with_tree_reactive(|t| t.set_focus_to_node(inp)));

    assert!(ts.session.set_selection_utf16(4, 4));
    assert!(ts.session.delete_surrounding_text_utf16(2, 0));
    let state = ts.session.editing_state().expect("editing state");
    assert_eq!(state.text, "안녕끝");
    let caret = ts.session.caret_rect().expect("caret rect");
    assert!(caret.x.is_finite() && caret.y.is_finite() && caret.height > 0.0);
}

fn mount_scrollable_bottom_input(ts: &TestSession) -> (NodeId, NodeId) {
    ts.with_tree_reactive(|tree| {
        let mut sc_style = box_style(400.0, 600.0);
        sc_style.layout.overflow = OverflowMode::Scroll;
        let sc = tree.create_compiled_node(
            None,
            "div",
            ElementAttrs::default(),
            sc_style,
            ElementRoleFlags::NONE,
        );
        let _spacer = tree.create_compiled_node(
            Some(sc),
            "div",
            ElementAttrs::default(),
            box_style(380.0, 500.0),
            ElementRoleFlags::NONE,
        );
        let inp = tree.create_compiled_node(
            Some(sc),
            "input",
            ElementAttrs::default(),
            input_style(380.0, 44.0),
            ElementRoleFlags::INPUT,
        );
        let _tail = tree.create_compiled_node(
            Some(sc),
            "div",
            ElementAttrs::default(),
            box_style(380.0, 200.0),
            ElementRoleFlags::NONE,
        );
        (sc, inp)
    })
}

#[test]
fn android_insets_changed_scrolls_obscured_input_above_ime_and_clamps_on_hide() {
    let mut ts = TestSession::new(800, 1200, 2.0, false);
    let (sc, bottom_input) = mount_scrollable_bottom_input(&ts);
    ts.session.step_frame(0.016);
    assert!(ts.with_tree_reactive(|t| t.set_focus_to_node(bottom_input)));
    assert!(ts.session.on_insets_changed(0.0, 0.0, 0.0, 0.0, 520.0));
    let scrolled = ts.with_tree(|t| t.scroll_offset_y(sc)).unwrap_or(0.0);
    assert!(
        scrolled >= 100.0,
        "expected keyboard inset to scroll obscured input into view, got {scrolled}"
    );
    let _ = ts.session.on_insets_changed(0.0, 0.0, 0.0, 0.0, 0.0);
    let clamped = ts.with_tree(|t| t.scroll_offset_y(sc)).unwrap_or(0.0);
    assert!(clamped <= 144.0);
}

fn mount_scrollable_touch_list(ts: &TestSession, clicks: &Rc<Cell<u32>>) -> NodeId {
    ts.with_tree_reactive(|tree| {
        let mut sc_style = box_style(300.0, 200.0);
        sc_style.layout.overflow = OverflowMode::Scroll;
        let sc = tree.create_compiled_node(
            None,
            "div",
            ElementAttrs::default(),
            sc_style,
            ElementRoleFlags::NONE,
        );
        let btn = tree.create_compiled_node(
            Some(sc),
            "button",
            ElementAttrs::default(),
            box_style(280.0, 80.0),
            ElementRoleFlags::BUTTON,
        );
        let c = Rc::clone(clicks);
        tree.set_on_click(btn, move || c.set(c.get() + 1));
        let _tall = tree.create_compiled_node(
            Some(sc),
            "div",
            ElementAttrs::default(),
            box_style(280.0, 900.0),
            ElementRoleFlags::NONE,
        );
        sc
    })
}

#[test]
fn android_touch_slop_distinguishes_tap_from_drag_and_starts_fling() {
    let mut ts = TestSession::new(600, 400, 2.0, false);
    let clicks = Rc::new(Cell::new(0_u32));
    let sc = mount_scrollable_touch_list(&ts, &clicks);
    ts.session.step_frame(0.016);

    assert!(ts.session.on_touch(1, 0, 100.0, 60.0, 0.016));
    assert!(!ts.session.on_touch(1, 2, 104.0, 64.0, 0.016));
    assert!(ts.session.on_touch(1, 1, 104.0, 64.0, 0.016));
    assert_eq!(clicks.get(), 1);

    assert!(ts.session.on_touch(2, 0, 100.0, 260.0, 0.016));
    assert!(ts.session.on_touch(2, 2, 100.0, 100.0, 0.016));
    assert!(ts.session.on_touch(2, 1, 100.0, 100.0, 0.016));
    assert_eq!(clicks.get(), 1);
    let right_after = ts.with_tree(|t| t.scroll_offset_y(sc)).unwrap_or(0.0);
    assert!(right_after > 30.0);
    assert!(ts.session.poll_needs_frame());
    for _ in 0..30 {
        ts.session.step_frame(0.016);
    }
    let after_fling = ts.with_tree(|t| t.scroll_offset_y(sc)).unwrap_or(0.0);
    assert!(after_fling > right_after);
}

#[test]
fn android_surface_recovery_and_stale_handle_safety() {
    let id = create_registered_session(800, 600, 2.0, false);
    assert!(id > 0);
    let ok = with_registered_session(id, |session| {
        assert!(session.is_surface_alive());
        assert!(session.on_surface_destroyed());
        assert!(!session.is_surface_alive());
        assert!(session.step_frame(0.016));
        assert!(session.on_surface_created(1080, 1920, 3.0));
        assert!(session.is_surface_alive());
        assert_eq!(session.logical_size(), (360, 640));
    });
    assert!(ok.is_some());
    let cross_thread_ok = std::thread::spawn(move || {
        let alive = with_registered_session(id, |s| s.is_surface_alive()).unwrap_or(false);
        let destroyed = destroy_registered_session(id);
        let second_destroy = destroy_registered_session(id);
        (alive, destroyed, second_destroy)
    })
    .join()
    .expect("cross-thread session access");
    assert_eq!(cross_thread_ok, (true, true, false));
    assert!(!destroy_registered_session(0));
    assert!(!destroy_registered_session(0));
    assert!(!destroy_registered_session(-5));
    assert!(with_registered_session(id, |_| ()).is_none());
    assert!(with_registered_session(0, |_| ()).is_none());
}

#[test]
fn android_hidpi_scale_propagates_to_framebuffer_focus_key_and_panic_guard() {
    use krui_android_ffi::jni_entrypoints::catch_ffi_panic;

    let guarded = catch_ffi_panic(-7_i64, || -> i64 {
        panic!("simulated JNI boundary panic");
    });
    assert_eq!(guarded, -7);

    let mut ts = TestSession::new(1080, 1920, 3.0, false);
    assert_eq!(ts.session.logical_size(), (360, 640));
    assert!((ts.session.scale_factor() - 3.0).abs() < 1e-4);

    let (id1, id2, _pw, _s1, _s2) = mount_ime_inputs(&ts);
    ts.session.step_frame(0.016);

    let packed = ts.session.packed_framebuffer_size();
    let fb_w = (packed >> 32) as u32;
    let fb_h = (packed & 0xFFFF_FFFF) as u32;
    assert_eq!((fb_w, fb_h), (1080, 1920));
    let copied = ts.session.with_framebuffer_argb(|w, h, pixels| {
        assert_eq!((w, h), (1080, 1920));
        pixels.len()
    });
    assert_eq!(copied, Some(1080 * 1920));

    assert!(ts.with_tree_reactive(|t| t.set_focus_to_node(id1)));
    let k1 = ts.session.focused_node_key();
    assert!(k1 != 0);
    assert!(ts.with_tree_reactive(|t| t.set_focus_to_node(id2)));
    let k2 = ts.session.focused_node_key();
    assert!(k2 != 0 && k2 != k1);
}

#[test]
fn android_registered_session_panic_and_reentrancy_keep_owner_alive() {
    let id = create_registered_session(400, 300, 1.0, false);
    assert!(id > 0);
    let panicked = with_registered_session(id, |_session| -> i32 {
        panic!("simulated session closure panic");
    });
    assert!(panicked.is_none());

    let after_panic = with_registered_session(id, |s| s.is_surface_alive());
    assert_eq!(after_panic, Some(true));

    let reentrant =
        with_registered_session(id, move |_outer| with_registered_session(id, |_| 7_i32));
    assert_eq!(reentrant, Some(None));

    assert!(destroy_registered_session(id));
}

#[test]
fn android_step_frame_advances_css_transitions_and_resize_updates_media_query() {
    use krui_core::collect_widget_hotspots;
    use krui_ui_types::WidgetActionBinding;

    let mut ts = TestSession::new(400, 300, 1.0, false);
    let box_id = ts.with_tree_reactive(|tree| {
        tree.add_author_stylesheet(
            ".box { width: 80px; height: 40px; opacity: 1.0; background: #112233; transition: opacity 0.2s linear; } \
             .box.dim { opacity: 0.0; } \
             @media (min-width: 500px) { .box { width: 200px; } }",
        );
        let root = tree.create_html_element(None, "div");
        let child = tree.create_html_element(Some(root), "div");
        tree.set_element_classes(child, &["box"]);
        child
    });

    assert!(ts.session.step_frame(0.016));
    let initial_spots = ts.with_tree(|tree| {
        collect_widget_hotspots(
            tree,
            &[WidgetActionBinding {
                node_id: box_id,
                action_id: 1,
            }],
        )
    });
    assert_eq!(initial_spots.len(), 1);
    assert_eq!(initial_spots[0].width, 80.0);

    ts.with_tree_reactive(|t| t.set_element_classes(box_id, &["box", "dim"]));
    assert!(ts.session.step_frame(0.016));
    assert!(ts.session.poll_needs_frame());
    assert!(ts.session.step_frame(0.05));
    assert!(ts.session.step_frame(0.05));
    let mid_opacity = ts
        .with_tree(|t| t.node_effective_paint(box_id))
        .expect("mid-transition paint")
        .opacity;
    assert!(
        mid_opacity > 0.05 && mid_opacity < 0.95,
        "expected CSS opacity transition to advance in step_frame, got {mid_opacity}"
    );

    assert!(ts.session.on_surface_resized(600, 400, 1.0));
    assert!(ts.session.step_frame(0.016));
    let resized_spots = ts.with_tree(|tree| {
        collect_widget_hotspots(
            tree,
            &[WidgetActionBinding {
                node_id: box_id,
                action_id: 1,
            }],
        )
    });
    assert_eq!(resized_spots.len(), 1);
    assert_eq!(resized_spots[0].width, 200.0);
}

#[test]
fn android_commit_text_with_zero_cursor_during_composing_places_caret_before_committed() {
    let mut ts = TestSession::new(400, 600, 1.0, false);
    let (id1, _id2, _pw, _s1, _s2) = mount_ime_inputs(&ts);
    ts.session.step_frame(0.016);
    assert!(ts.with_tree_reactive(|t| t.set_focus_to_node(id1)));
    assert!(ts.session.commit_text("ab", 1));
    assert!(ts.session.set_composing_text("한", 1));
    let mid = ts.session.editing_state().expect("composing state");
    assert_eq!(mid.text, "ab한");
    assert_eq!(mid.composing, Some(2..5));

    assert!(ts.session.commit_text("하", 0));
    let after = ts.session.editing_state().expect("committed state");
    assert_eq!(after.text, "ab하");
    assert_eq!(after.composing, None);
    assert_eq!(after.selection, 2..2);
}

#[test]
fn android_jni_non_finite_floats_are_sanitized() {
    let mut ts = TestSession::new(400, 300, 1.0, false);
    let clicks = Rc::new(Cell::new(0_u32));
    let sc = mount_scrollable_touch_list(&ts, &clicks);
    let box_id = ts.with_tree_reactive(|tree| {
        tree.add_author_stylesheet(
            ".box { width: 80px; height: 40px; opacity: 1.0; background: #112233; transition: opacity 0.2s linear; } \
             .box.dim { opacity: 0.0; }",
        );
        let root = tree.create_html_element(None, "div");
        let child = tree.create_html_element(Some(root), "div");
        tree.set_element_classes(child, &["box"]);
        child
    });
    assert!(ts.session.step_frame(0.016));
    assert!(!ts.session.on_touch(1, 0, f32::NAN, 10.0, 0.016));
    assert!(!ts.session.on_touch(1, 0, 10.0, f32::INFINITY, 0.016));
    assert!(ts.session.on_touch(1, 0, 50.0, 40.0, f32::NAN));
    assert!(ts.session.on_touch(1, 1, 50.0, 40.0, f32::NAN));
    assert_eq!(clicks.get(), 1);
    let _ =
        ts.session
            .on_insets_changed(f32::INFINITY, f32::NAN, -10.0, f32::NEG_INFINITY, f32::NAN);
    assert_eq!(ts.with_tree(|t| t.scroll_offset_y(sc)).unwrap_or(-1.0), 0.0);
    ts.with_tree_reactive(|t| t.set_element_classes(box_id, &["box", "dim"]));
    assert!(ts.session.step_frame(f32::NAN));
    let op1 = ts
        .with_tree(|t| t.node_effective_paint(box_id))
        .expect("paint after NaN dt")
        .opacity;
    assert!(op1.is_finite() && (0.0..=1.0).contains(&op1));
    assert!(ts.session.step_frame(f32::INFINITY));
    let op2 = ts
        .with_tree(|t| t.node_effective_paint(box_id))
        .expect("paint after Inf dt")
        .opacity;
    assert!(op2.is_finite() && (0.0..=1.0).contains(&op2));
    assert_eq!(ts.session.logical_size(), (400, 300));
}

#[test]
fn set_composing_text_out_of_span_cursor_positions_land_in_surrounding_text() {
    let mut ts = TestSession::new(400, 600, 1.0, false);
    let (id1, _, _, s1, _) = mount_ime_inputs(&ts);
    ts.with_tree_reactive(|t| {
        s1.set("ab".to_string());
        let _ = t.set_focus_to_node(id1);
    });
    assert!(ts.session.set_selection_utf16(1, 1));
    assert!(ts.session.set_composing_text("한", 2));
    let after_end = ts.session.editing_state().expect("editing state after +2");
    assert_eq!(after_end.text, "a한b");
    assert_eq!(after_end.selection, "a한b".len().."a한b".len());
    assert!(after_end.composing.is_none());

    ts.reactive_session.enter(|| {
        s1.set("ab".to_string());
    });
    assert!(ts.session.set_selection_utf16(1, 1));
    assert!(ts.session.set_composing_text("한", -1));
    let after_start = ts.session.editing_state().expect("editing state after -1");
    assert_eq!(after_start.text, "a한b");
    assert_eq!(after_start.selection, 0..0);
    assert!(after_start.composing.is_none());
}

#[test]
fn android_wave5b_argb_reuse_and_color_scheme() {
    use krui_style::ColorScheme;

    let mut ts = TestSession::new(400, 300, 1.0, false);
    let sw = ts.with_tree_reactive(|tree| {
        tree.add_author_stylesheet(
            ".swatch { width: 80px; height: 40px; background: rgba(255, 0, 0, 0.5); } \
             @media (prefers-color-scheme: dark) { .swatch { width: 160px; } }",
        );
        let root = tree.create_html_element(None, "div");
        let child = tree.create_html_element(Some(root), "div");
        tree.set_element_classes(child, &["swatch"]);
        child
    });
    assert!(ts.session.step_frame(0.016));
    let mut reuse_buf = Vec::new();
    let dims1 = ts
        .session
        .copy_framebuffer_argb_into(&mut reuse_buf, 400 * 300);
    assert_eq!(dims1, Some((400, 300)));
    let cap_after_first = reuse_buf.capacity();
    assert_eq!(
        ts.session
            .copy_framebuffer_argb_into(&mut reuse_buf, 400 * 300),
        Some((400, 300))
    );
    assert_eq!(reuse_buf.capacity(), cap_after_first);
    assert!(
        ts.session
            .copy_framebuffer_argb_into(&mut reuse_buf, 10)
            .is_none()
    );
    let px = reuse_buf[0] as u32;
    let (a, r, g, b) = (
        (px >> 24) & 0xFF,
        (px >> 16) & 0xFF,
        (px >> 8) & 0xFF,
        px & 0xFF,
    );
    assert_eq!(a, 255);
    assert!(
        r > 200 && g < 160 && b < 160,
        "expected blended red swatch pixel, got ARGB=({a},{r},{g},{b})"
    );

    assert!(ts.session.set_system_color_scheme(ColorScheme::Dark));
    assert!(ts.session.step_frame(0.016));
    assert_eq!(
        ts.with_tree(|t| t.node_layout(sw))
            .expect("swatch layout")
            .width,
        160.0
    );
}

#[test]
fn android_wave5b_reversed_sel_and_focus_commit() {
    let mut ts = TestSession::new(400, 300, 1.0, false);
    let (id1, id2, _, s1, s2) = mount_ime_inputs(&ts);
    ts.with_tree_reactive(|t| {
        s1.set("hello".to_string());
        s2.set("world".to_string());
        let _ = t.set_focus_to_node(id1);
    });
    assert!(ts.session.set_selection_utf16(4, 1));
    assert_eq!(
        ts.session
            .editing_state()
            .expect("normalized sel")
            .selection,
        1..4
    );
    assert!(ts.session.set_composing_text("한", 1));
    let _ = ts.with_tree_reactive(|t| t.set_focus_to_node(id2));
    assert!(ts.session.commit_text("하", 0));
    let st2 = ts.session.editing_state().expect("focus moved state");
    assert_eq!(st2.text, "world");
    assert_eq!(st2.selection, 5..5);
}

#[test]
fn android_session_semantics_masks_password_field() {
    let mut ts = TestSession::new(400, 300, 1.0, false);
    let pw = ts.with_tree_reactive(|tree| {
        let root = tree.create_compiled_node(
            None,
            "div",
            ElementAttrs::default(),
            box_style(400.0, 300.0),
            ElementRoleFlags::NONE,
        );
        let secret = tree.create_compiled_node(
            Some(root),
            "input",
            ElementAttrs {
                id: Some("pw".into()),
                aria_label: Some("PIN".into()),
            },
            input_style(240.0, 44.0),
            ElementRoleFlags::INPUT.union(ElementRoleFlags::SECRET),
        );
        tree.set_static_text(secret, "s3cr3t");
        secret
    });
    let _ = ts.with_tree_reactive(|t| t.set_focus_to_node(pw));
    let tree = ts.session.semantics();
    let pw_node = tree
        .nodes
        .iter()
        .find(|n| n.role == SemanticRole::PasswordInput)
        .expect("password semantic node");
    assert_eq!(
        pw_node.value.as_deref(),
        Some(krui_a11y::AccessibilityEngine::MASKED_SECRET_PLACEHOLDER)
    );
    assert_ne!(pw_node.value.as_deref(), Some("s3cr3t"));
}
