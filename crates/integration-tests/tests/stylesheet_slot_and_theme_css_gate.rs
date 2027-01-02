#![cfg(test)]
//! Verifies zero CSS diagnostics across all 3 built-in themes, `StylesheetSlot` lifecycle
//! parity on native `ViewTree` and `WebDomTree`, and `TinySkiaRenderer` smoke rendering.

use krui_core::{ElementRoleFlags, ViewTree};
use krui_css_engine::{CssEngine, DeviceConfig, StyleSheetOrigin};
use krui_renderer::{RendererBackend, TinySkiaRenderer};
use krui_scene::{DrawPrimitive, GpuResourceLimits};
use krui_web::{MockDomBackend, WebDomTree};
use krui_widgets::themes::{
    BuiltInTheme, LIQUID_GLASS_CSS, MATERIAL3_EXPRESSIVE_CSS, SLOT_COMMON_THEME,
    SLOT_LIQUID_GLASS_DEDICATED, SLOT_M3_DEDICATED, SLOT_TAILWIND_DEDICATED, TAILWIND_CSS,
};

#[test]
fn all_three_theme_stylesheets_parse_with_zero_css_engine_diagnostics() {
    let cases = [
        ("material3-expressive", MATERIAL3_EXPRESSIVE_CSS),
        ("tailwind", TAILWIND_CSS),
        ("liquid-glass", LIQUID_GLASS_CSS),
    ];
    for (name, css) in cases {
        let mut engine = CssEngine::new(DeviceConfig::default());
        let _ = engine.add_stylesheet(StyleSheetOrigin::Author, css);
        let diags = engine.take_diagnostics();
        assert!(
            diags.is_empty(),
            "theme `{name}` produced {} CSS diagnostic(s):\n{:#?}",
            diags.len(),
            diags
        );
    }
}

#[test]
fn managed_stylesheet_slot_swaps_and_unloads_styles_on_view_tree() {
    let mut tree = ViewTree::new();
    let stage = tree.create_element_node(None, "section", None, None, ElementRoleFlags::NONE);
    tree.set_element_classes(stage, &["ui-stage-backdrop"]);
    let card = tree.create_element_node(Some(stage), "section", None, None, ElementRoleFlags::NONE);
    tree.set_element_classes(card, &["ui-card", "ui-card-elevated"]);
    let btn = tree.create_element_node(Some(card), "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_element_classes(btn, &["ui-btn", "ui-btn-primary"]);
    tree.set_static_text(btn, "Action");

    assert!(
        tree.set_managed_stylesheet(SLOT_COMMON_THEME, BuiltInTheme::Material3Expressive.css())
    );
    assert_eq!(
        tree.active_managed_stylesheet_keys(),
        vec![SLOT_COMMON_THEME]
    );
    assert!(
        !tree.set_managed_stylesheet(SLOT_COMMON_THEME, BuiltInTheme::Material3Expressive.css())
    );
    drop(tree.build_paint_scene(1024, 768));
    let m3_btn = tree.node_computed_style(btn).expect("m3 button style");
    let m3_card = tree.node_computed_style(card).expect("m3 card style");

    assert!(tree.set_managed_stylesheet(SLOT_COMMON_THEME, BuiltInTheme::TailwindCss.css()));
    assert_eq!(
        tree.active_managed_stylesheet_keys(),
        vec![SLOT_COMMON_THEME]
    );
    drop(tree.build_paint_scene(1024, 768));
    let tw_btn = tree.node_computed_style(btn).expect("tw button style");

    assert!(tree.set_managed_stylesheet(SLOT_COMMON_THEME, BuiltInTheme::LiquidGlass.css()));
    assert_eq!(
        tree.active_managed_stylesheet_keys(),
        vec![SLOT_COMMON_THEME]
    );
    let (lg_scene, _) = tree.build_paint_scene(1024, 768);
    let lg_card = tree.node_computed_style(card).expect("lg card style");

    assert_ne!(
        m3_btn.paint.border_radius, tw_btn.paint.border_radius,
        "M3 pill radius and Tailwind crisp radius must differ over identical markup"
    );
    assert_ne!(
        m3_btn.paint.background_color, tw_btn.paint.background_color,
        "M3 and Tailwind primary button colors must differ"
    );
    assert!(
        m3_card.paint.backdrop_blur_px <= 0.1,
        "M3 card must not carry Liquid Glass backdrop blur"
    );
    assert!(
        lg_card.paint.backdrop_blur_px > 0.0,
        "Liquid Glass card must apply real backdrop blur"
    );
    assert!(
        !lg_card.paint.shadow_stack.is_empty(),
        "Liquid Glass card must apply layered specular shadow stack"
    );

    let mut notdef = 0_usize;
    for prim in &lg_scene.primitives {
        if let DrawPrimitive::TextGlyphs { glyphs, .. } = prim {
            notdef += glyphs.iter().filter(|g| g.is_notdef).count();
        }
    }
    assert_eq!(notdef, 0, "themed text must produce zero .notdef glyphs");

    let mut renderer = TinySkiaRenderer::new(1024, 768, GpuResourceLimits::default());
    let _ = renderer.render_scene(&lg_scene);
    assert!(renderer.framebuffer_rgba().is_some());

    assert!(tree.remove_managed_stylesheet(SLOT_COMMON_THEME));
    assert!(tree.active_managed_stylesheet_keys().is_empty());
}

#[test]
fn managed_stylesheet_slot_replaces_and_clears_on_web_dom_tree() {
    let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    tree.set_managed_stylesheet(SLOT_M3_DEDICATED, MATERIAL3_EXPRESSIVE_CSS);
    tree.set_managed_stylesheet(SLOT_TAILWIND_DEDICATED, TAILWIND_CSS);
    tree.remove_managed_stylesheet(SLOT_M3_DEDICATED);
    tree.set_managed_stylesheet(SLOT_LIQUID_GLASS_DEDICATED, LIQUID_GLASS_CSS);
    tree.remove_managed_stylesheet(SLOT_TAILWIND_DEDICATED);

    tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        assert_eq!(mock.managed_stylesheets().len(), 1);
        assert!(
            mock.managed_stylesheets()
                .contains_key(SLOT_LIQUID_GLASS_DEDICATED)
        );
    });

    tree.remove_managed_stylesheet(SLOT_LIQUID_GLASS_DEDICATED);
    tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("MockDomBackend");
        assert!(mock.managed_stylesheets().is_empty());
    });
}

#[test]
fn material3_button_press_morphs_smoothly_without_stray_borders_and_themes_support_dark_mode() {
    use krui_ui_types::PointerButton;

    let mut tree = ViewTree::new();
    let shell = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
    tree.set_element_classes(shell, &["krui-shell"]);
    let stage = tree.create_element_node(Some(shell), "div", None, None, ElementRoleFlags::NONE);
    tree.set_element_classes(stage, &["ui-stage-backdrop"]);
    let btn = tree.create_element_node(Some(stage), "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_element_classes(btn, &["ui-btn", "ui-btn-primary"]);
    tree.set_static_text(btn, "Press");
    let input = tree.create_element_node(Some(stage), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_element_classes(input, &["ui-input"]);

    assert!(
        tree.set_managed_stylesheet(SLOT_COMMON_THEME, BuiltInTheme::Material3Expressive.css())
    );
    let (rest_scene, _) = tree.build_paint_scene(800, 400);
    let m3_light_bg = tree
        .node_computed_style(stage)
        .expect("m3 stage light")
        .paint
        .background_color;
    let rest_btn = tree.node_computed_style(btn).expect("m3 btn rest");
    assert_eq!(rest_btn.paint.border_radius, 20.0);
    assert_eq!(rest_btn.paint.border_width, 0.0);
    assert_eq!(rest_btn.paint.outline_width, 0.0);

    // Find the button's painted box center and simulate pointer-down + mid-transition frames.
    let btn_rect = rest_scene
        .primitives
        .iter()
        .find_map(|p| match p {
            DrawPrimitive::StyledBox {
                rect,
                background_color,
                ..
            } if *background_color == rest_btn.paint.background_color => Some(*rect),
            _ => None,
        })
        .expect("painted M3 primary button box");
    let (cx, cy) = (
        btn_rect.x + btn_rect.width * 0.5,
        btn_rect.y + btn_rect.height * 0.5,
    );
    let _ = tree.dispatch_pointer_button(
        (cx, cy),
        PointerButton::Primary,
        true,
        Default::default(),
        0,
    );
    drop(tree.build_paint_scene(800, 400));
    let _ = tree.tick_transitions(0.05);
    let (mid_scene, _) = tree.build_paint_scene(800, 400);
    let mut matched_btn = false;
    for prim in &mid_scene.primitives {
        if let DrawPrimitive::StyledBox {
            rect,
            border_width,
            background_color,
            corner_radii,
            ..
        } = prim
            && *background_color == rest_btn.paint.background_color
        {
            matched_btn = true;
            assert_eq!(
                *border_width, 0.0,
                "M3 primary button must have zero border on press"
            );
            assert!(
                corner_radii[0] >= 10.0 && corner_radii[0] < rest_btn.paint.border_radius - 0.5,
                "expected smooth pill->squircle corner morph below {}, got {corner_radii:?} at {rect:?}",
                rest_btn.paint.border_radius - 0.5
            );
        }
    }
    assert!(
        matched_btn,
        "expected mid-transition M3 primary button StyledBox"
    );
    let active_btn = tree.node_effective_paint(btn).expect("m3 active paint");
    assert_eq!(
        active_btn.outline_width, 0.0,
        "mouse press must not show focus outline"
    );

    // Focused input must use border + inset ring instead of colliding outer outline.
    assert!(tree.set_focus_to_node(input));
    drop(tree.build_paint_scene(800, 400));
    let m3_focus_input = tree.node_computed_style(input).expect("m3 focused input");
    assert_eq!(m3_focus_input.paint.outline_width, 0.0);

    // Toggle Dark mode on M3.
    tree.set_element_classes(shell, &["krui-shell", "krui-theme-dark"]);
    drop(tree.build_paint_scene(800, 400));
    let m3_dark_bg = tree
        .node_computed_style(stage)
        .expect("m3 stage dark")
        .paint
        .background_color;
    assert_ne!(
        m3_light_bg, m3_dark_bg,
        "M3 dark mode must flip surface color"
    );

    // Verify Tailwind Light/Dark & focused input ring.
    tree.set_element_classes(shell, &["krui-shell"]);
    assert!(tree.set_managed_stylesheet(SLOT_COMMON_THEME, BuiltInTheme::TailwindCss.css()));
    drop(tree.build_paint_scene(800, 400));
    let tw_light_bg = tree
        .node_computed_style(stage)
        .expect("tw stage light")
        .paint
        .background_color;
    let tw_focus_input = tree.node_computed_style(input).expect("tw focused input");
    assert_eq!(tw_focus_input.paint.outline_width, 0.0);

    tree.set_element_classes(shell, &["krui-shell", "krui-theme-dark"]);
    drop(tree.build_paint_scene(800, 400));
    let tw_dark_bg = tree
        .node_computed_style(stage)
        .expect("tw stage dark")
        .paint
        .background_color;
    assert_ne!(
        tw_light_bg, tw_dark_bg,
        "Tailwind dark mode must flip surface color"
    );
}

#[test]
fn liquid_glass_light_and_dark_flip_stage_text_and_border_colors() {
    let mut tree = ViewTree::new();
    let shell = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
    tree.set_element_classes(shell, &["krui-shell"]);
    let stage = tree.create_element_node(Some(shell), "div", None, None, ElementRoleFlags::NONE);
    tree.set_element_classes(stage, &["lg-stage-bg"]);
    let btn = tree.create_element_node(Some(stage), "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_element_classes(btn, &["ui-btn"]);
    let input = tree.create_element_node(Some(stage), "input", None, None, ElementRoleFlags::INPUT);
    tree.set_element_classes(input, &["ui-input"]);

    assert!(tree.set_managed_stylesheet(SLOT_COMMON_THEME, BuiltInTheme::LiquidGlass.css()));
    drop(tree.build_paint_scene(800, 400));
    let lg_light_input = tree.node_computed_style(input).expect("lg input light");
    let lg_light_btn = tree.node_computed_style(btn).expect("lg btn light");
    let lg_light_stage = tree.node_computed_style(stage).expect("lg stage light");
    assert!(
        lg_light_input.paint.text_color.r < 64 && lg_light_input.paint.text_color.b < 64,
        "Liquid Glass light input text must be dark, got {:?}",
        lg_light_input.paint.text_color
    );
    assert!(
        lg_light_input.paint.border_color.r < 64 && lg_light_input.paint.border_color.a >= 40,
        "Liquid Glass light input border must be crisp dark edge, got {:?}",
        lg_light_input.paint.border_color
    );

    tree.set_element_classes(shell, &["krui-shell", "krui-theme-dark"]);
    drop(tree.build_paint_scene(800, 400));
    let lg_dark_input = tree.node_computed_style(input).expect("lg input dark");
    let lg_dark_btn = tree.node_computed_style(btn).expect("lg btn dark");
    let lg_dark_stage = tree.node_computed_style(stage).expect("lg stage dark");
    assert!(
        lg_dark_input.paint.text_color.r > 200 && lg_dark_input.paint.text_color.b > 200,
        "Liquid Glass dark input text must be light, got {:?}",
        lg_dark_input.paint.text_color
    );
    assert!(
        lg_dark_input.paint.border_color.r > 200 && lg_dark_input.paint.border_color.a >= 80,
        "Liquid Glass dark input border must be luminous light edge, got {:?}",
        lg_dark_input.paint.border_color
    );
    assert_ne!(
        lg_light_input.paint.text_color, lg_dark_input.paint.text_color,
        "Liquid Glass dark mode must flip input text color"
    );
    assert_ne!(
        lg_light_input.paint.border_color, lg_dark_input.paint.border_color,
        "Liquid Glass dark mode must flip input border color"
    );
    assert_ne!(
        lg_light_btn.paint.border_color, lg_dark_btn.paint.border_color,
        "Liquid Glass dark mode must flip button border color"
    );
    assert_ne!(
        lg_light_stage.paint.text_color, lg_dark_stage.paint.text_color,
        "Liquid Glass dark mode must flip stage foreground color"
    );
}

#[test]
fn unstyled_document_renders_dark_text_on_white_background() {
    let mut tree = ViewTree::new();
    let main = tree.create_element_node(None, "main", None, None, ElementRoleFlags::NONE);
    let h1 = tree.create_element_node(Some(main), "h1", None, None, ElementRoleFlags::NONE);
    tree.set_static_text(h1, "Hello, KRui!");
    let btn = tree.create_element_node(Some(main), "button", None, None, ElementRoleFlags::BUTTON);
    tree.set_static_text(btn, "Increment");

    let (scene, _) = tree.build_paint_scene(480, 240);
    assert_eq!(scene.clear_color, krui_style::Color::WHITE);
    let mut saw_text = false;
    for prim in &scene.primitives {
        if let DrawPrimitive::TextGlyphs { color, .. } = prim {
            saw_text = true;
            assert!(
                color.r < 64 && color.g < 64 && color.b < 64,
                "unstyled text must be dark on white background, got {color:?}"
            );
        }
    }
    assert!(saw_text, "expected painted text glyphs for unstyled doc");

    let mut renderer = TinySkiaRenderer::new(480, 240, GpuResourceLimits::default());
    let _ = renderer.render_scene(&scene);
    let rgba = renderer.framebuffer_rgba().expect("rgba framebuffer");
    let has_dark_pixel = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .any(|px| px[0] < 80 && px[1] < 80 && px[2] < 80 && px[3] > 200);
    assert!(
        has_dark_pixel,
        "unstyled hello world must produce visible dark text pixels"
    );
}
