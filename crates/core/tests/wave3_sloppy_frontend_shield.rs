#![forbid(unsafe_code)]
#![cfg(test)]
use krui_core::{DrawPrimitive, ImageSource, PaintScene, ViewFragment, ViewTree};
use krui_signals::Signal;
use krui_style::{Color, Dimension};
use std::cell::Cell;
use std::io::Cursor;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const TEST_WHITE: Color = Color {
    r: 255,
    g: 255,
    b: 255,
    a: 255,
};

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        drop(std::fs::remove_file(&self.0));
    }
}

fn make_test_png_bytes(r: u8, g: u8, b: u8) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([r, g, b, 255]));
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("encode test png");
    out
}

static NEXT_TMP_ID: AtomicU64 = AtomicU64::new(1);

fn unique_temp_png_path(label: &str) -> TempFileGuard {
    let seq = NEXT_TMP_ID.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "krui_wave3_{label}_{}_{seq}.png",
        std::process::id()
    ));
    TempFileGuard(path)
}

fn assert_all_share_image(imgs: &[(krui_core::ImageId, Arc<[u8]>)]) -> krui_core::ImageId {
    let (first_id, first_ptr) = &imgs[0];
    for (id, ptr) in &imgs[1..] {
        assert_eq!(id, first_id);
        assert!(Arc::ptr_eq(ptr, first_ptr));
    }
    *first_id
}

fn mount_20_imgs_with_loader(
    tree: &mut ViewTree,
    parent: krui_core::NodeId,
    mut load: impl FnMut(&mut ViewTree, krui_core::NodeId),
) {
    for _ in 0..20 {
        let img = tree.create_element_node(
            Some(parent),
            "img",
            None,
            None,
            krui_core::ElementRoleFlags::NONE,
        );
        tree.set_inline_style(img, "width: 16px; height: 16px;");
        load(tree, img);
    }
}

fn collect_image_sources(scene: &PaintScene) -> Vec<(krui_core::ImageId, Arc<[u8]>)> {
    scene
        .primitives
        .iter()
        .filter_map(|p| match p {
            DrawPrimitive::Image {
                source: ImageSource::Decoded(img),
                ..
            } => Some((img.id, Arc::clone(&img.rgba8))),
            _ => None,
        })
        .collect()
}

#[test]
fn duplicate_img_file_and_bytes_share_single_decoded_image_and_free_on_unmount() {
    let file_png = make_test_png_bytes(20, 120, 220);
    let mem_png = make_test_png_bytes(220, 80, 40);
    let tmp = unique_temp_png_path("dedup");
    std::fs::write(&tmp.0, &file_png).expect("write temp png");

    let mut tree = ViewTree::new();
    tree.set_asset_loader(Arc::new(krui_assets::FsAssetLoader::new()));
    let root = tree.create_element_node(None, "div", None, None, krui_core::ElementRoleFlags::NONE);
    tree.set_inline_style(root, "display: flex; flex-wrap: wrap; width: 640px;");
    mount_20_imgs_with_loader(&mut tree, root, |t, img| {
        t.set_node_image_file(img, &tmp.0).expect("load file image");
    });
    let (file_scene, _) = tree.build_paint_scene(800, 600);
    let file_imgs = collect_image_sources(&file_scene);
    assert_eq!(file_imgs.len(), 20);
    let old_file_id = assert_all_share_image(&file_imgs);

    mount_20_imgs_with_loader(&mut tree, root, |t, img| {
        t.set_node_image_bytes(img, &mem_png)
            .expect("load bytes image");
    });
    let (both_scene, _) = tree.build_paint_scene(800, 600);
    let all_imgs = collect_image_sources(&both_scene);
    assert_eq!(all_imgs.len(), 40);
    let old_bytes_id = assert_all_share_image(&all_imgs[20..]);
    assert_ne!(old_bytes_id, old_file_id);

    drop((file_scene, both_scene, file_imgs, all_imgs));

    tree.replace_root(ViewFragment::new(|_, _| Vec::new()));
    tree.trim_idle_memory();

    let root2 =
        tree.create_element_node(None, "div", None, None, krui_core::ElementRoleFlags::NONE);
    let img_file2 = tree.create_element_node(
        Some(root2),
        "img",
        None,
        None,
        krui_core::ElementRoleFlags::NONE,
    );
    tree.set_node_image_file(img_file2, &tmp.0)
        .expect("reload file image");
    let img_bytes2 = tree.create_element_node(
        Some(root2),
        "img",
        None,
        None,
        krui_core::ElementRoleFlags::NONE,
    );
    tree.set_node_image_bytes(img_bytes2, &mem_png)
        .expect("reload bytes image");
    let (reloaded_scene, _) = tree.build_paint_scene(800, 600);
    let reloaded = collect_image_sources(&reloaded_scene);
    assert_eq!(reloaded.len(), 2);
    assert_ne!(reloaded[0].0, old_file_id);
    assert_ne!(reloaded[1].0, old_bytes_id);
}

#[test]
fn redundant_paint_layout_and_inline_style_writes_avoid_restyle_and_relayout() {
    let mut tree = ViewTree::new();
    let root = tree.create_element_node(None, "div", None, None, krui_core::ElementRoleFlags::NONE);
    let styled = tree.create_element_node(
        Some(root),
        "div",
        None,
        None,
        krui_core::ElementRoleFlags::NONE,
    );
    let empty_node = tree.create_element_node(
        Some(root),
        "div",
        None,
        None,
        krui_core::ElementRoleFlags::NONE,
    );

    let tick_sig = Signal::new(0_u32);
    let paint_runs = Rc::new(Cell::new(0_u32));
    let layout_runs = Rc::new(Cell::new(0_u32));
    let paint_runs_c = Rc::clone(&paint_runs);
    let layout_runs_c = Rc::clone(&layout_runs);
    tree.bind_paint_eval(
        styled,
        move || {
            let _ = tick_sig.get();
            paint_runs_c.set(paint_runs_c.get() + 1);
            0.75_f32
        },
        |p, v| p.opacity = v,
    );
    tree.bind_layout_eval(
        styled,
        move || {
            let _ = tick_sig.get();
            layout_runs_c.set(layout_runs_c.get() + 1);
            140.0_f32
        },
        |l, v| l.width = Dimension::Px(v),
    );
    tree.set_inline_style(styled, "padding: 8px; background: #336699;");
    tree.set_inline_style(empty_node, "");

    let mut scene = PaintScene::new(640, 480, TEST_WHITE);
    drop(tree.build_paint_scene_into(640, 480, &mut scene));

    let paint_runs_before = paint_runs.get();
    let layout_runs_before = layout_runs.get();
    let relayouts_before = tree.relayout_passes();
    let restyles_before = tree.perf_scene_stats().restyle_passes;

    for step in 1..=10 {
        tick_sig.set(step);
        tree.set_inline_style(styled, "padding: 8px; background: #336699;");
        tree.set_inline_style(empty_node, "");
    }

    assert_eq!(paint_runs.get(), paint_runs_before + 10);
    assert_eq!(layout_runs.get(), layout_runs_before + 10);
    assert!(!tree.is_paint_dirty());
    let (did_relayout, _) = tree.build_paint_scene_into(640, 480, &mut scene);
    assert!(!did_relayout);
    assert_eq!(tree.relayout_passes(), relayouts_before);
    assert_eq!(tree.perf_scene_stats().restyle_passes, restyles_before);
}

#[test]
fn deep_empty_div_soup_paints_bit_identically_to_flat_tree() {
    let build_scene = |wrapper_depth: usize| {
        let mut tree = ViewTree::new();
        let mut parent =
            tree.create_element_node(None, "div", None, None, krui_core::ElementRoleFlags::NONE);
        for _ in 0..wrapper_depth {
            parent = tree.create_element_node(
                Some(parent),
                "div",
                None,
                None,
                krui_core::ElementRoleFlags::NONE,
            );
        }
        tree.set_inline_style(parent, "display: flex; color: #336699;");
        let card = tree.create_element_node(
            Some(parent),
            "div",
            None,
            None,
            krui_core::ElementRoleFlags::NONE,
        );
        tree.set_inline_style(card, "width: 240px; height: 64px; background: #eeeeee;");
        tree.set_static_text(card, "Hello Div Soup");
        let (scene, _) = tree.build_paint_scene(640, 480);
        scene
    };

    let soup_scene = build_scene(16);
    let flat_scene = build_scene(0);
    assert!(!soup_scene.primitives.is_empty());
    assert_eq!(soup_scene.primitives, flat_scene.primitives);
}

#[test]
fn trim_idle_memory_reclaims_transient_caches_and_recovers_cleanly() {
    let mut tree = ViewTree::new();
    let root = tree.create_element_node(None, "div", None, None, krui_core::ElementRoleFlags::NONE);
    tree.set_inline_style(root, "display: flex; flex-direction: column; width: 400px;");
    let mut nodes = Vec::with_capacity(50);
    for i in 0..50 {
        let row = tree.create_element_node(
            Some(root),
            "div",
            None,
            None,
            krui_core::ElementRoleFlags::NONE,
        );
        tree.set_inline_style(row, "height: 20px; background: #fafafa;");
        tree.set_static_text(row, &format!("Row item {i}"));
        nodes.push(row);
    }

    let mut scene = PaintScene::new(800, 1200, TEST_WHITE);
    drop(tree.build_paint_scene_into(800, 1200, &mut scene));
    let text_prims_before = scene
        .primitives
        .iter()
        .filter(|p| matches!(p, DrawPrimitive::TextGlyphs { .. }))
        .count();
    assert_eq!(text_prims_before, 50);
    assert!(tree.cached_text_layout_count() > 0);
    assert!(tree.node_cached_text_layout_count() > 0);

    tree.trim_idle_memory();
    assert_eq!(tree.cached_text_layout_count(), 0);
    assert_eq!(tree.node_cached_text_layout_count(), 0);

    tree.set_static_text(nodes[0], "Row item 0 updated");
    drop(tree.build_paint_scene_into(800, 1200, &mut scene));
    let text_prims_after = scene
        .primitives
        .iter()
        .filter(|p| matches!(p, DrawPrimitive::TextGlyphs { .. }))
        .count();
    assert_eq!(text_prims_after, 50);
}

#[test]
fn password_input_masks_editing_state_and_double_click_selects_all() {
    let mut tree = ViewTree::new();
    let root = tree.create_html_element(None, "div");
    let pw = tree.create_element_node(
        Some(root),
        "input",
        None,
        None,
        krui_core::ElementRoleFlags::INPUT,
    );
    tree.set_node_attr(pw, "type", "password");
    tree.set_inline_style(pw, "width: 240px; height: 32px;");
    tree.set_static_text(pw, "alpha beta gamma");
    drop(tree.build_paint_scene(320, 120));
    tree.dispatch_pointer_down_with_mods_at_time(20.0, 16.0, krui_core::Mods::default(), 100);
    tree.dispatch_pointer_up_at(20.0, 16.0);

    let state = tree
        .focused_editing_state()
        .expect("focused password editing state");
    let expected_chars = "alpha beta gamma".chars().count();
    assert!(!state.text.contains("alpha"));
    assert!(!state.text.contains("beta"));
    assert!(!state.text.contains("gamma"));
    assert_eq!(state.text.chars().count(), expected_chars);
    assert!(state.text.chars().all(|c| c == '•'));
    assert!(state.text.is_char_boundary(state.selection.start));
    assert!(state.text.is_char_boundary(state.selection.end));
    assert!(state.composing.is_none());

    tree.dispatch_pointer_down_with_mods_at_time(20.0, 16.0, krui_core::Mods::default(), 200);
    let sel_state = tree
        .focused_editing_state()
        .expect("editing state after double click");
    let bullet_bytes = '•'.len_utf8();
    assert_eq!(
        sel_state.selection,
        0..(expected_chars * bullet_bytes),
        "double-click on password field must select entire field instead of leaking word bounds"
    );

    tree.dispatch_pointer_drag(80.0, 16.0);
    let drag_state = tree
        .focused_editing_state()
        .expect("editing state during password word drag");
    assert_eq!(
        drag_state.selection,
        0..(expected_chars * bullet_bytes),
        "dragging after double-click on password field must keep full selection"
    );
    tree.dispatch_pointer_up_at(80.0, 16.0);
    assert_eq!(tree.focused_node_id(), Some(pw));
    let released_state = tree
        .focused_editing_state()
        .expect("editing state after pointer release");
    assert_eq!(
        released_state.selection,
        0..(expected_chars * bullet_bytes),
        "pointer release on password field must preserve full selection"
    );
}

#[test]
fn set_unstyled_false_disables_unstyled_ua_stylesheet() {
    let mut tree = ViewTree::new();
    tree.add_author_stylesheet(
        ".accent-probe { width: 40px; height: 20px; background: var(--krui-accent, #112233); }",
    );
    let root = tree.create_html_element(None, "div");
    let probe = tree.create_html_element(Some(root), "div");
    tree.set_element_classes(probe, &["accent-probe"]);

    drop(tree.build_paint_scene(320, 240));
    let bg_unstyled = tree
        .node_effective_paint(probe)
        .expect("probe paint with unstyled=true")
        .background_color;
    assert_eq!(bg_unstyled, Color::rgb(0x25, 0x63, 0xeb));

    tree.set_unstyled(false);
    drop(tree.build_paint_scene(320, 240));
    let bg_styled = tree
        .node_effective_paint(probe)
        .expect("probe paint with unstyled=false")
        .background_color;
    assert_eq!(bg_styled, Color::rgb(0x11, 0x22, 0x33));
}

#[test]
fn pinch_gesture_releases_pointer_capture_and_suppresses_click() {
    let mut tree = ViewTree::new();
    let root = tree.create_html_element(None, "div");
    tree.set_inline_style(
        root,
        "display: flex; flex-direction: column; width: 320px; height: 240px;",
    );
    let btn1 = tree.create_html_element(Some(root), "button");
    tree.set_inline_style(btn1, "width: 120px; height: 60px; flex-shrink: 0;");
    let btn2 = tree.create_html_element(Some(root), "button");
    tree.set_inline_style(btn2, "width: 120px; height: 60px; flex-shrink: 0;");
    drop(tree.build_paint_scene(320, 240));

    let clicks1 = Rc::new(Cell::new(0_u32));
    let clicks2 = Rc::new(Cell::new(0_u32));
    let pinches = Rc::new(Cell::new(0_u32));
    let (c1, c2, pc) = (
        Rc::clone(&clicks1),
        Rc::clone(&clicks2),
        Rc::clone(&pinches),
    );
    tree.set_on_click(btn1, move || c1.set(c1.get() + 1));
    tree.set_on_click(btn2, move || c2.set(c2.get() + 1));
    tree.set_on_pinch(root, move || pc.set(pc.get() + 1));

    let mut clock = krui_signals::FrameClock::new();
    let touch = |t: &mut ViewTree, c: &mut krui_signals::FrameClock, id, phase, x, y| {
        let _ = t.dispatch_touch(c, id, phase, (x, y), 0.016);
    };
    touch(
        &mut tree,
        &mut clock,
        1,
        krui_core::TouchPhaseKind::Started,
        40.0,
        40.0,
    );
    touch(
        &mut tree,
        &mut clock,
        2,
        krui_core::TouchPhaseKind::Started,
        100.0,
        40.0,
    );
    assert!(pinches.get() >= 1);
    touch(
        &mut tree,
        &mut clock,
        1,
        krui_core::TouchPhaseKind::Ended,
        40.0,
        40.0,
    );
    touch(
        &mut tree,
        &mut clock,
        2,
        krui_core::TouchPhaseKind::Ended,
        100.0,
        40.0,
    );
    assert_eq!(clicks1.get(), 0);

    touch(
        &mut tree,
        &mut clock,
        3,
        krui_core::TouchPhaseKind::Started,
        40.0,
        100.0,
    );
    touch(
        &mut tree,
        &mut clock,
        3,
        krui_core::TouchPhaseKind::Ended,
        40.0,
        100.0,
    );
    assert_eq!(clicks2.get(), 1);
}
