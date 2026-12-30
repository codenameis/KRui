//! Wave 2B regression tests for `krui-core`: finite `ellipse()` clip-path,
//! non-finite inset/tick sanitization, and box-relative `%` radii / `px` gradient stops.

#![forbid(unsafe_code)]

use krui_core::ViewTree;
use krui_scene::DrawPrimitive;
use krui_ui_types::{PathSegment, ViewportInsets};

#[test]
fn ellipse_default_clip_path_produces_finite_vertices() {
    let mut tree = ViewTree::new();
    let root = tree.create_html_element(None, "div");
    tree.set_inline_style(
        root,
        "width: 120px; height: 80px; background: #336699; clip-path: ellipse();",
    );
    let (scene, _) = tree.build_paint_scene(200, 200);
    let has_finite_arc = scene.primitives.iter().any(|p| match p {
        DrawPrimitive::PushLayer {
            extras: Some(extras),
            ..
        } => extras.clip_path.as_ref().is_some_and(|path| {
            !path.segments.is_empty()
                && path.segments.iter().all(|seg| match *seg {
                    PathSegment::MoveTo(x, y) | PathSegment::LineTo(x, y) => {
                        x.is_finite() && y.is_finite()
                    }
                    PathSegment::Arc { cx, cy, rx, ry, .. } => {
                        cx.is_finite() && cy.is_finite() && rx.is_finite() && ry.is_finite()
                    }
                    PathSegment::QuadTo { cx, cy, x, y } => {
                        [cx, cy, x, y].iter().all(|v| v.is_finite())
                    }
                    PathSegment::CubicTo {
                        c1x,
                        c1y,
                        c2x,
                        c2y,
                        x,
                        y,
                    } => [c1x, c1y, c2x, c2y, x, y].iter().all(|v| v.is_finite()),
                    PathSegment::Close => true,
                })
        }),
        _ => false,
    });
    assert!(has_finite_arc);
}

#[test]
fn viewport_insets_and_tick_transitions_sanitize_nan_and_infinity() {
    let mut tree = ViewTree::new();
    let bad = ViewportInsets {
        top: f32::NAN,
        right: f32::INFINITY,
        bottom: f32::NEG_INFINITY,
        left: -10.0,
        ime_bottom: f32::INFINITY,
    };
    assert_eq!(bad.bottom_obstruction(), 0.0);
    tree.set_viewport_insets(bad, f32::INFINITY);
    let stored = tree.viewport_insets();
    assert_eq!(stored, ViewportInsets::default());

    let root = tree.create_html_element(None, "div");
    tree.add_author_stylesheet(
        ".fade { width: 50px; height: 50px; opacity: 1.0; transition: opacity 0.2s linear; } \
         .fade.off { opacity: 0.0; }",
    );
    let node = tree.create_html_element(Some(root), "div");
    tree.set_element_classes(node, &["fade"]);
    drop(tree.build_paint_scene(200, 200));
    tree.set_element_classes(node, &["fade", "off"]);
    drop(tree.build_paint_scene(200, 200));
    let _ = tree.tick_transitions(f32::INFINITY);
    let _ = tree.tick_transitions(f32::NAN);
    let op = tree.node_effective_paint(node).expect("paint").opacity;
    assert!(op.is_finite() && (0.0..=1.0).contains(&op));
    assert!(
        op > 0.9,
        "non-finite dt must not finish transition, got {op}"
    );
}

#[test]
fn percentage_border_radius_and_px_gradient_resolve_against_box_size() {
    let mut tree = ViewTree::new();
    let box_node = tree.create_html_element(None, "div");
    tree.set_inline_style(
        box_node,
        "width: 40px; height: 40px; border-radius: 10%; \
         background-image: linear-gradient(90deg, #ff0000 0px, #0000ff 20px);",
    );
    let (scene, _) = tree.build_paint_scene(200, 200);
    let styled = scene.primitives.iter().find_map(|p| match p {
        DrawPrimitive::StyledBox {
            corner_radii,
            effects: Some(fx),
            ..
        } => fx.background_gradient.map(|lg| (*corner_radii, lg)),
        _ => None,
    });
    let (radii, lg) = styled.expect("styled box primitive");
    let max_r = radii.into_iter().fold(0.0_f32, f32::max);
    assert!(
        radii.iter().all(|&r| (r - 4.0).abs() < 1e-4),
        "expected radii near 4.0, got {radii:?}"
    );
    assert!(
        (max_r - 4.0).abs() < 1e-4,
        "expected max_r near 4.0, got {max_r}"
    );
    assert!((lg.stop_positions[2] - 0.5).abs() < 1e-4);
}
