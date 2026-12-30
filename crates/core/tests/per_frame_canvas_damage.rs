#![forbid(unsafe_code)]

use krui_core::ViewTree;
use krui_scene::{DrawPrimitive, PaintScene};
use krui_style::{Color, CompiledStyle, Dimension, DisplayMode, FlexDirection};
use krui_ui_types::DamageTrackingMode;
use krui_ui_types::{CanvasCommand, CanvasDraw, CanvasRedrawMode};
use std::cell::Cell;
use std::rc::Rc;

fn rect_style(w: f32, h: f32) -> CompiledStyle {
    let mut s = CompiledStyle::default();
    s.layout.display = DisplayMode::Flex;
    s.layout.flex_direction = FlexDirection::Column;
    s.layout.width = Dimension::Px(w);
    s.layout.height = Dimension::Px(h);
    s
}

fn first_canvas_fill_color(scene: &PaintScene) -> Option<Color> {
    scene.primitives.iter().find_map(|p| {
        if let DrawPrimitive::CanvasBatch { commands, .. } = p {
            commands.iter().find_map(|cmd| {
                if let CanvasCommand::FillRect { color, .. } = cmd {
                    Some(*color)
                } else {
                    None
                }
            })
        } else {
            None
        }
    })
}

fn setup_per_frame_canvas_tree() -> (ViewTree, Rc<Cell<u8>>) {
    let mut tree = ViewTree::new();
    tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
        split_area_ratio_x10: 15,
        max_rects_per_commit: 32,
    });
    let root = tree.create_compiled_node(
        None,
        "div",
        krui_core::ElementAttrs::default(),
        rect_style(300.0, 200.0),
        krui_core::ElementRoleFlags::NONE,
    );
    let canvas = tree.create_compiled_node(
        Some(root),
        "canvas",
        krui_core::ElementAttrs::default(),
        rect_style(200.0, 120.0),
        krui_core::ElementRoleFlags::NONE,
    );
    let frame = Rc::new(Cell::new(0_u8));
    let frame_cb = Rc::clone(&frame);
    tree.set_canvas_draw_with_mode(
        canvas,
        CanvasRedrawMode::PerFrame,
        CanvasDraw::new(move |ctx, size| {
            let v = frame_cb.get();
            ctx.fill_rect(
                0.0,
                0.0,
                size.width,
                size.height,
                Color {
                    r: v.saturating_mul(80).saturating_add(10),
                    g: 120,
                    b: 200,
                    a: 255,
                },
            );
        }),
    );
    (tree, frame)
}

#[test]
fn per_frame_canvas_emits_damage_and_updates_scene_every_frame() {
    let (mut tree, frame) = setup_per_frame_canvas_tree();

    let mut scene = PaintScene::new(300, 200, Color::BLACK);
    let (_relayout0, dmg0) = tree.build_paint_scene_with_damage_into(300, 200, &mut scene);
    assert!(dmg0.full_repaint || !dmg0.rects.is_empty());
    assert_eq!(first_canvas_fill_color(&scene).map(|c| c.r), Some(10));

    frame.set(1);
    let (relayout1, dmg1) = tree.build_paint_scene_with_damage_into(300, 200, &mut scene);
    assert!(!relayout1);
    assert!(
        dmg1.full_repaint || !dmg1.rects.is_empty(),
        "frame 1 of PerFrame canvas must emit damage"
    );
    assert_eq!(
        first_canvas_fill_color(&scene).map(|c| c.r),
        Some(90),
        "frame 1 scene must carry updated CanvasBatch color"
    );

    frame.set(2);
    let (relayout2, dmg2) = tree.build_paint_scene_with_damage_into(300, 200, &mut scene);
    assert!(!relayout2);
    assert!(
        dmg2.full_repaint || !dmg2.rects.is_empty(),
        "frame 2 of PerFrame canvas must continue emitting damage"
    );
    assert_eq!(
        first_canvas_fill_color(&scene).map(|c| c.r),
        Some(170),
        "frame 2 scene must carry updated CanvasBatch color"
    );
}
