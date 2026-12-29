//! Engine regression suite: `line-height` metrics, IME caret vertical centering, and rendered ink alignment.

#![forbid(unsafe_code)]

use krui_core::{ElementRoleFlags, ViewTree, caret_rect};
use krui_renderer::{RendererBackend, TinySkiaRenderer};
use krui_scene::GpuResourceLimits;
use krui_style::{Color, CompiledStyle, LayoutRect};
use krui_ui_types::NodeId;

fn elem(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    tag: &'static str,
    classes: &[&str],
) -> NodeId {
    let id = tree.create_element_node(parent, tag, None, None, ElementRoleFlags::NONE);
    tree.set_element_classes(id, classes);
    id
}

fn measure_ink_vertical_bounds(
    rgba: &[u8],
    fb_w: u32,
    (bx, by, bw, bh): (u32, u32, u32, u32),
    bg_rgb: [u8; 3],
) -> Option<(u32, u32)> {
    let (mut min_y, mut max_y) = (u32::MAX, 0_u32);
    for py in (by + 4)..(by + bh).saturating_sub(4) {
        for px in (bx + 6)..(bx + bw).saturating_sub(6) {
            let idx = ((py * fb_w + px) * 4) as usize;
            let diff = u16::from(rgba[idx].abs_diff(bg_rgb[0]))
                + u16::from(rgba[idx + 1].abs_diff(bg_rgb[1]))
                + u16::from(rgba[idx + 2].abs_diff(bg_rgb[2]));
            if diff > 60 {
                min_y = min_y.min(py);
                max_y = max_y.max(py);
            }
        }
    }
    (min_y <= max_y).then_some((min_y, max_y))
}

#[test]
fn line_height_scales_single_line_text_block_height() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .stage { display: flex; flex-direction: column; width: 240px; }
        .lh-tight { font-size: 14px; line-height: 20px; width: 200px; }
        .lh-tall { font-size: 14px; line-height: 44px; width: 200px; }
        "#,
    );
    let stage = elem(&mut tree, None, "div", &["stage"]);
    let tight = elem(&mut tree, Some(stage), "div", &["lh-tight"]);
    tree.set_static_text(tight, "KRui metrics");
    let tall = elem(&mut tree, Some(stage), "div", &["lh-tall"]);
    tree.set_static_text(tall, "KRui metrics");

    drop(tree.build_paint_scene(240, 160));
    let h_tight = tree.node_layout(tight).expect("tight layout").height;
    let h_tall = tree.node_layout(tall).expect("tall layout").height;
    assert!(
        h_tall >= h_tight + 16.0,
        "expected line-height: 44px ({h_tall:.2}) to be taller than 20px ({h_tight:.2})"
    );
}

#[test]
fn ime_caret_and_input_text_ink_stay_vertically_centered() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        .stage { width: 260px; height: 100px; padding: 16px; background-color: #000000; }
        input {
            width: 220px;
            height: 48px;
            padding: 0 12px;
            font-size: 16px;
            line-height: 24px;
            color: #ffffff;
            background-color: #111827;
            border: 0px solid transparent;
        }
        "#,
    );
    let stage = elem(&mut tree, None, "div", &["stage"]);
    let inp = tree.create_element_node(Some(stage), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_node_attr(inp, "type", "text");
    assert!(tree.set_focus_to_node(inp));
    assert!(tree.ime_commit("AgHp"));

    let (scene, _) = tree.build_paint_scene(260, 100);
    let rect = tree.node_layout(inp).expect("input layout");
    let input_mid_y = rect.y + rect.height * 0.5;

    let pure_caret = caret_rect(rect, &CompiledStyle::default(), 16.0, 2.0);
    let pure_mid_y = pure_caret.y + pure_caret.height * 0.5;
    assert!(
        (pure_mid_y - input_mid_y).abs() <= 2.0,
        "caret_rect midpoint {pure_mid_y:.2} drifted from input midpoint {input_mid_y:.2}"
    );

    let ime_area = tree.focused_ime_cursor_area().expect("ime cursor area");
    let ime_mid_y = ime_area.y + ime_area.height * 0.5;
    assert!(
        ime_area.y >= rect.y && ime_area.y + ime_area.height <= rect.y + rect.height + 0.5,
        "IME cursor area {ime_area:?} must stay inside input bounds {rect:?}"
    );
    assert!(
        (ime_mid_y - input_mid_y).abs() <= 3.0,
        "IME cursor midpoint {ime_mid_y:.2} drifted from input midpoint {input_mid_y:.2}"
    );

    let mut renderer = TinySkiaRenderer::new(260, 100, GpuResourceLimits::default());
    renderer.render_scene(&scene);
    let fb = renderer.framebuffer_rgba().expect("framebuffer");
    let bg = Color::parse_css("#111827").expect("bg hex");
    let box_px = (
        rect.x.round().max(0.0) as u32,
        rect.y.round().max(0.0) as u32,
        rect.width.round().max(1.0) as u32,
        rect.height.round().max(1.0) as u32,
    );
    let (min_y, max_y) = measure_ink_vertical_bounds(fb, 260, box_px, [bg.r, bg.g, bg.b])
        .expect("rendered text ink");
    let ink_mid_y = (min_y as f32 + max_y as f32) * 0.5;
    assert!(
        (ink_mid_y - input_mid_y).abs() <= 6.0,
        "rendered ink midpoint {ink_mid_y:.2} (y={min_y}..={max_y}) drifted from input midpoint {input_mid_y:.2} (rect={:?})",
        LayoutRect { ..rect }
    );
}

#[test]
fn unstyled_ua_defaults_to_sans_serif_fluent_stack_not_serif() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    let root = elem(&mut tree, None, "main", &[]);
    let btn = tree.create_element_node(Some(root), "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_static_text(btn, "+ 새 컨트롤 받아오기");
    let out = tree.create_element_node(Some(root), "output", None, None, ElementRoleFlags::NONE);
    tree.set_static_text(out, "[컨트롤 #1] 클릭");
    drop(tree.build_paint_scene(480, 240));

    for node in [root, btn, out] {
        let style = tree.node_computed_style(node).expect("computed style");
        assert_eq!(
            style.text.font_family,
            krui_style::FontFamilyStack::FluentUI,
            "unstyled node must default to sans-serif FluentUI stack, got {:?}",
            style.text.font_family
        );
    }
}
