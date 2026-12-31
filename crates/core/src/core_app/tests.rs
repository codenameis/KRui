use super::*;
use crate::view_tree::ElementRoleFlags;
use krui_style::{Affine2, CompiledStyle, Dimension, LayoutStyle, PaintStyle};

#[test]
fn core_app_sanitizes_slot_override_and_preserves_one_shot_title() {
    let mut tree = ViewTree::new();
    let _root = tree.create_compiled_node(
        None,
        "div",
        crate::ElementAttrs::default(),
        CompiledStyle {
            layout: LayoutStyle {
                width: Dimension::Px(100.0),
                height: Dimension::Px(40.0),
                ..LayoutStyle::default()
            },
            paint: PaintStyle {
                background_color: Color::BLACK,
                ..PaintStyle::default()
            },
            ..CompiledStyle::default()
        },
        ElementRoleFlags::NONE,
    );
    let mut app = CoreApp::from_tree(tree);
    app.set_window_title("Hello".into());
    let bad_slot = DynamicSlotOverride {
        transform: Some(Affine2::translation(f32::NAN, 0.0)),
        opacity: Some(f32::INFINITY),
        background_color: None,
    };
    app.set_dynamic_slot(DynamicSlotId(0), bad_slot);
    let out = app.take_platform_output();
    assert_eq!(out.window_title.as_deref(), Some("Hello"));
    assert_eq!(app.take_platform_output().window_title, None);
}

#[test]
fn pointer_up_releases_when_move_returns_true_and_preserves_deferred_redraw() {
    let mk_style = |w, h, bg| CompiledStyle {
        layout: LayoutStyle {
            width: Dimension::Px(w),
            height: Dimension::Px(h),
            ..LayoutStyle::default()
        },
        paint: PaintStyle {
            background_color: bg,
            ..PaintStyle::default()
        },
        ..CompiledStyle::default()
    };
    let mut tree = ViewTree::new();
    let attrs = crate::ElementAttrs::default();
    let root = tree.create_compiled_node(
        None,
        "div",
        attrs.clone(),
        mk_style(200.0, 100.0, Color::BLACK),
        ElementRoleFlags::NONE,
    );
    let btn = tree.create_compiled_node(
        Some(root),
        "button",
        attrs,
        mk_style(120.0, 40.0, Color::WHITE),
        ElementRoleFlags::BUTTON,
    );
    let clicked = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let clicked_c = std::rc::Rc::clone(&clicked);
    tree.set_on_click(btn, move || clicked_c.set(clicked_c.get() + 1));

    let mut app = CoreApp::from_tree(tree);
    app.resize(
        Size {
            width: 200.0,
            height: 100.0,
        },
        1.0,
    );
    assert_eq!(compute_dt_secs(None, Timestamp::from_millis(500)), 0.0);
    let mut commit = FrameCommit::default();
    app.commit(Timestamp::from_millis(500), &mut commit);
    drop(app.input(HostInputEvent::PointerButton {
        x: 20.0,
        y: 20.0,
        button: krui_ui_types::PointerButton::Primary,
        pressed: true,
        mods: krui_ui_types::Mods::default(),
        now: Timestamp::from_millis(500),
    }));
    drop(app.input(HostInputEvent::PointerButton {
        x: 30.0,
        y: 20.0,
        button: krui_ui_types::PointerButton::Primary,
        pressed: false,
        mods: krui_ui_types::Mods::default(),
        now: Timestamp::from_millis(500),
    }));
    assert_eq!(clicked.get(), 1);

    app.schedule_deferred_redraw(50);
    app.invalidate_damage();
    let dirty_poll = app.poll(Timestamp::from_millis(500));
    assert_eq!(dirty_poll.next_frame, NextFrame::Active);
    app.commit(Timestamp::from_millis(500), &mut commit);
    assert_eq!(
        commit.next_frame,
        NextFrame::WakeAt(Timestamp::from_millis(550))
    );
    let wake_poll = app.poll(Timestamp::from_millis(500));
    assert_eq!(wake_poll.next_frame, NextFrame::Idle);

    app.schedule_deferred_redraw(50);
    assert_eq!(
        app.poll(Timestamp::from_millis(500)).next_frame,
        NextFrame::WakeAt(Timestamp::from_millis(550))
    );
    app.commit(Timestamp::from_millis(500), &mut commit);
    assert_eq!(
        commit.next_frame,
        NextFrame::WakeAt(Timestamp::from_millis(550))
    );
    assert_eq!(
        app.poll(Timestamp::from_millis(500)).next_frame,
        NextFrame::Idle
    );
}

#[test]
fn sticky_descendant_demotes_compositor_scroll_to_ui_lane_without_cancelling() {
    let mut tree = ViewTree::new();
    let scroller = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
    tree.set_inline_style(scroller, "width: 200px; height: 100px; overflow-y: scroll;");
    let sticky =
        tree.create_element_node(Some(scroller), "div", None, None, ElementRoleFlags::NONE);
    tree.set_inline_style(sticky, "position: sticky; top: 0px; height: 20px;");
    let tall = tree.create_element_node(Some(scroller), "div", None, None, ElementRoleFlags::NONE);
    tree.set_inline_style(tall, "height: 500px;");
    tree.start_compositor_anim(krui_scene::CompositorAnimSpec {
        layer_id: krui_scene::LayerId(scroller.index),
        target: krui_scene::AnimTarget::ScrollY,
        start_at: Timestamp(0),
        duration_us: 400_000,
        from: 0.0,
        to: 200.0,
        curve: krui_scene::AnimCurve::Linear,
    });
    let mut app = CoreApp::from_tree(tree);
    app.resize(Size::new(200.0, 100.0), 1.0);
    let mut commit = FrameCommit::default();

    app.commit(Timestamp(0), &mut commit);
    assert!(commit.anims.is_empty());
    assert_eq!(commit.next_frame, NextFrame::Active);
    assert!((app.tree().scroll_offset_y(scroller).unwrap_or(-1.0) - 0.0).abs() < 1e-2);

    app.commit(Timestamp::from_micros(200_000), &mut commit);
    assert_eq!(commit.next_frame, NextFrame::Active);
    assert!((app.tree().scroll_offset_y(scroller).unwrap_or(-1.0) - 100.0).abs() < 1.0);

    app.commit(Timestamp::from_micros(400_000), &mut commit);
    assert_eq!(commit.next_frame, NextFrame::Idle);
    assert!((app.tree().scroll_offset_y(scroller).unwrap_or(-1.0) - 200.0).abs() < 1.0);
}

#[test]
fn with_clear_color_applies_fallback_when_root_css_background_is_transparent() {
    let mut app = CoreApp::new().with_clear_color(Color::rgb(12, 34, 56));
    let mut commit = FrameCommit::default();
    app.commit(Timestamp(0), &mut commit);
    assert_eq!(commit.scene.clear_color, Color::rgb(12, 34, 56));
}
