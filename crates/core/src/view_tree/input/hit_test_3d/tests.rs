use super::*;
use krui_style::{ClipCoord, ClipShape};

#[test]
fn point_inside_box_with_3d_tests_clip_path_in_local_coordinates() {
    let rect = LayoutRect {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 100.0,
    };
    let paint = PaintStyle {
        clip_path: Some(ClipShape::Inset {
            top: ClipCoord::px(15.0),
            right: ClipCoord::px(15.0),
            bottom: ClipCoord::px(15.0),
            left: ClipCoord::px(15.0),
            radii: [0.0; 4],
        }),
        ..PaintStyle::default()
    };
    // Inverse homography scaling screen x by 2.0: (10,50)->local(20,50), (45,50)->local(90,50).
    let inv_h = Some([2.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    assert!(point_inside_box_with_3d(
        (10.0, 50.0),
        ClipState::NONE,
        Affine2::IDENTITY,
        inv_h,
        rect,
        &paint
    ));
    assert!(!point_inside_box_with_3d(
        (45.0, 50.0),
        ClipState::NONE,
        Affine2::IDENTITY,
        inv_h,
        rect,
        &paint
    ));
}

#[test]
fn node_contains_point_3d_respects_culled_non_preserve_3d_ancestor_and_clip_path() {
    let mut tree = crate::view_tree::ViewTree::new();
    tree.set_unstyled(true);
    let mut anc_s = krui_style::CompiledStyle::default();
    anc_s.layout.width = krui_style::Dimension::Px(100.0);
    anc_s.layout.height = krui_style::Dimension::Px(100.0);
    anc_s.paint.standalone_transform.backface_visible = false;
    anc_s.paint.standalone_transform.scale_x = -1.0;
    let anc = tree.create_compiled_node(
        None,
        "div",
        crate::view_tree::ElementAttrs::default(),
        anc_s,
        crate::view_tree::ElementRoleFlags::NONE,
    );
    let mut child_s = krui_style::CompiledStyle::default();
    child_s.layout.width = krui_style::Dimension::Px(80.0);
    child_s.layout.height = krui_style::Dimension::Px(80.0);
    let child = tree.create_compiled_node(
        Some(anc),
        "div",
        crate::view_tree::ElementAttrs::default(),
        child_s,
        crate::view_tree::ElementRoleFlags::NONE,
    );
    drop(tree.build_paint_scene(200, 200));
    assert!(!node_contains_point_3d(
        &tree.inner.borrow(),
        child,
        20.0,
        20.0
    ));
}

#[test]
fn node_contains_point_3d_backface_flipped_and_culled_preserve3d_use_single_left_conjugation() {
    let mut tree = crate::view_tree::ViewTree::new();
    tree.set_unstyled(true);
    let root = tree.create_element_node(
        None,
        "div",
        None,
        None,
        crate::view_tree::ElementRoleFlags::NONE,
    );
    tree.set_inline_style(root, "width: 400px; height: 300px;");
    let p = tree.create_element_node(
        Some(root),
        "div",
        None,
        None,
        crate::view_tree::ElementRoleFlags::NONE,
    );
    tree.set_inline_style(
        p,
        "position: absolute; left: 0px; top: 0px; width: 100px; height: 60px; transform: perspective(400px) rotateY(30deg); transform-style: preserve-3d; transform-origin: 0 0; backface-visibility: hidden;",
    );
    let c = tree.create_element_node(
        Some(p),
        "div",
        None,
        None,
        crate::view_tree::ElementRoleFlags::NONE,
    );
    tree.set_inline_style(
        c,
        "width: 100px; height: 60px; transform: rotateY(180deg); transform-origin: 0 0; backface-visibility: hidden;",
    );
    let p2 = tree.create_element_node(
        Some(root),
        "div",
        None,
        None,
        crate::view_tree::ElementRoleFlags::NONE,
    );
    tree.set_inline_style(
        p2,
        "position: absolute; left: 200px; top: 100px; width: 40px; height: 20px; transform: perspective(400px) rotateY(120deg); transform-style: preserve-3d; transform-origin: 0 0; backface-visibility: hidden;",
    );
    let c2 = tree.create_element_node(
        Some(p2),
        "div",
        None,
        None,
        crate::view_tree::ElementRoleFlags::NONE,
    );
    tree.set_inline_style(
        c2,
        "width: 40px; height: 20px; transform: rotateY(180deg); transform-origin: 0 0;",
    );
    drop(tree.build_paint_scene(400, 300));
    tree.start_compositor_anim(krui_scene::CompositorAnimSpec {
        layer_id: krui_scene::LayerId(p.index),
        target: krui_scene::AnimTarget::ScaleX,
        start_at: krui_ui_types::Timestamp(0),
        duration_us: 1_000_000,
        from: 1.0,
        to: -1.0,
        curve: krui_scene::AnimCurve::Linear,
    });
    tree.set_presented_timestamp(krui_ui_types::Timestamp::from_micros(1_000_000));
    assert!(node_contains_point_3d(
        &tree.inner.borrow(),
        c,
        46.188,
        32.0
    ));
    assert!(!node_contains_point_3d(
        &tree.inner.borrow(),
        c,
        -46.188,
        32.0
    ));
    tree.start_compositor_anim(krui_scene::CompositorAnimSpec {
        layer_id: krui_scene::LayerId(p2.index),
        target: krui_scene::AnimTarget::TranslateX,
        start_at: krui_ui_types::Timestamp(0),
        duration_us: 1_000_000,
        from: 0.0,
        to: 400.0,
        curve: krui_scene::AnimCurve::Linear,
    });
    tree.set_presented_timestamp(krui_ui_types::Timestamp::from_micros(500_000));
    assert!(node_contains_point_3d(
        &tree.inner.borrow(),
        c2,
        110.453,
        110.453
    ));
    assert!(!node_contains_point_3d(
        &tree.inner.borrow(),
        c2,
        135.24,
        107.2
    ));
}

#[test]
fn node_contains_point_3d_clips_rotated_ancestor_aabb_and_escapes_fixed_descendant() {
    let mut tree = crate::view_tree::ViewTree::new();
    tree.set_unstyled(true);
    let root = tree.create_element_node(
        None,
        "div",
        None,
        None,
        crate::view_tree::ElementRoleFlags::NONE,
    );
    tree.set_inline_style(root, "width: 400px; height: 300px;");

    let clip_parent = tree.create_element_node(
        Some(root),
        "div",
        None,
        None,
        crate::view_tree::ElementRoleFlags::NONE,
    );
    tree.set_inline_style(
        clip_parent,
        "position: absolute; left: 50px; top: 50px; width: 100px; height: 100px; overflow: hidden; transform: rotate(45deg); transform-origin: 50px 50px;",
    );
    let oversized_child = tree.create_element_node(
        Some(clip_parent),
        "div",
        None,
        None,
        crate::view_tree::ElementRoleFlags::NONE,
    );
    tree.set_inline_style(
        oversized_child,
        "position: absolute; left: -50px; top: -50px; width: 200px; height: 200px;",
    );

    let scroller = tree.create_element_node(
        Some(root),
        "div",
        None,
        None,
        crate::view_tree::ElementRoleFlags::NONE,
    );
    tree.set_inline_style(
        scroller,
        "position: absolute; left: 0px; top: 0px; width: 200px; height: 100px; overflow: scroll;",
    );
    let fixed_child = tree.create_element_node(
        Some(scroller),
        "div",
        None,
        None,
        crate::view_tree::ElementRoleFlags::NONE,
    );
    tree.set_inline_style(
        fixed_child,
        "position: fixed; left: 10px; top: 110px; width: 50px; height: 20px;",
    );

    drop(tree.build_paint_scene(400, 300));
    let inner = tree.inner.borrow();
    // (145, 145) lies inside the rotated 100x100 AABB around (100,100) yet outside the rotated box.
    assert!(node_contains_point_3d(
        &inner,
        oversized_child,
        100.0,
        100.0
    ));
    assert!(!node_contains_point_3d(
        &inner,
        oversized_child,
        145.0,
        145.0
    ));
    // Fixed descendant escapes the 200x100 scroll container's clip box.
    assert!(node_contains_point_3d(&inner, fixed_child, 30.0, 120.0));
    assert!(!node_contains_point_3d(&inner, fixed_child, 30.0, 150.0));
}
