//! Integration tests for zero-diagnostic preview stage CSS, IDE color-scheme sync,
//! split-matrix backdrop polarity, `:where()` theme-matched controls, and contrast flips.

use krui_preview::{
    ArtboardPreset, PreviewOverlayKind, PreviewThemeChoice, StudioCommand, StudioSession,
    VirtualBufferMap,
};
use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    assert!(root.join("Cargo.toml").is_file(), "workspace root missing");
    root
}

#[derive(Debug, PartialEq, Eq)]
struct ButtonStyleSig {
    bg: krui_style::Color,
    radius_tenths: i32,
    border: krui_style::Color,
}

fn primary_button_signature(scene: &krui_scene::PaintScene) -> Option<ButtonStyleSig> {
    scene.primitives.iter().find_map(|p| match p {
        krui_scene::DrawPrimitive::StyledBox {
            rect,
            background_color: bg,
            border_color: bd,
            corner_radii,
            ..
        } if rect.width >= 30.0 && rect.width <= 200.0 && rect.height >= 20.0 => {
            Some(ButtonStyleSig {
                bg: *bg,
                radius_tenths: (corner_radii[0] * 10.0).round() as i32,
                border: *bd,
            })
        }
        _ => None,
    })
}

fn has_box_radius(scene: &krui_scene::PaintScene, radius: f32) -> bool {
    scene.primitives.iter().any(|p| {
        matches!(
            p,
            krui_scene::DrawPrimitive::StyledBox { corner_radii, .. }
                if (corner_radii[0] - radius).abs() < 0.25
        )
    })
}

fn scene_text_and_border_colors(
    scene: &krui_scene::PaintScene,
) -> (Vec<krui_style::Color>, Vec<krui_style::Color>) {
    let mut texts = Vec::new();
    let mut borders = Vec::new();
    for prim in &scene.primitives {
        match prim {
            krui_scene::DrawPrimitive::TextGlyphs { color, .. } => texts.push(*color),
            krui_scene::DrawPrimitive::StyledBox {
                border_width,
                border_color,
                ..
            } if *border_width > 0.0 && border_color.a > 0 => borders.push(*border_color),
            _ => {}
        }
    }
    (texts, borders)
}

#[test]
fn preview_stage_css_has_zero_diagnostics_and_ide_scheme_sync_drives_split_checker()
-> Result<(), String> {
    let mut engine = krui_css_engine::CssEngine::new(krui_css_engine::DeviceConfig::default());
    let _ = engine.add_stylesheet(
        krui_css_engine::StyleSheetOrigin::Author,
        krui_preview::preview_stage_base_css(),
    );
    let diags = engine.take_diagnostics();
    assert!(
        diags.is_empty(),
        "preview_stage.css produced {} diagnostic(s): {diags:#?}",
        diags.len()
    );

    let root = repo_root();
    let vbufs = VirtualBufferMap::new();
    let btn = root.join("crates/widgets/src/standard/button.htmlx");
    let mut session = StudioSession::start(
        &btn,
        ArtboardPreset::Custom {
            width: 400,
            height: 200,
        },
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("start button: {d:?}"))?;
    assert_eq!(session.snapshot().effective_color_scheme, "light");
    assert!(session.apply_command(StudioCommand::SetSystemColorScheme { dark: true }, &vbufs));
    assert_eq!(session.snapshot().effective_color_scheme, "dark");
    assert!(!session.apply_command(StudioCommand::SetSystemColorScheme { dark: true }, &vbufs));

    assert!(session.apply_command(
        StudioCommand::SetWorkbenchMode {
            mode: "matrix".to_string(),
        },
        &vbufs
    ));
    assert!(session.apply_command(StudioCommand::SetMatrixThemeSplit { enabled: true }, &vbufs));
    let split_scene = session.build_paint_scene(0);
    let Some(krui_scene::DrawPrimitive::Image { payload, .. }) = split_scene.primitives.first()
    else {
        return Err("expected split checker image at primitives[0]".to_string());
    };
    let krui_ui_types::ImageSource::Decoded(img) = &payload.source else {
        return Err("expected decoded split checker image".to_string());
    };
    let light_pal = krui_preview::CheckerPalette::for_theme(
        session.resolved_theme(),
        krui_style::ColorScheme::Light,
    );
    let dark_pal = krui_preview::CheckerPalette::for_theme(
        session.resolved_theme(),
        krui_style::ColorScheme::Dark,
    );
    let left_px = &img.rgba8[0..4];
    let right_off = ((img.width / 2) as usize + 1) * 4;
    let right_px = &img.rgba8[right_off..right_off + 4];
    assert_eq!(
        left_px,
        [
            light_pal.cell_a.r,
            light_pal.cell_a.g,
            light_pal.cell_a.b,
            255
        ]
    );
    assert_ne!(
        right_px, left_px,
        "split matrix right half must differ from left half"
    );
    assert!(
        right_px == [dark_pal.cell_a.r, dark_pal.cell_a.g, dark_pal.cell_a.b, 255]
            || right_px == [dark_pal.cell_b.r, dark_pal.cell_b.g, dark_pal.cell_b.b, 255],
        "unexpected dark split pixel {right_px:?}"
    );
    let occluding_column = split_scene.primitives.iter().skip(1).any(|p| {
        matches!(
            p,
            krui_scene::DrawPrimitive::StyledBox {
                rect,
                background_color,
                ..
            } if rect.width >= 150.0 && rect.height >= 150.0 && background_color.a == 255
        )
    });
    assert!(
        !occluding_column,
        "split-matrix columns must not paint opaque backgrounds over the split checkerboard"
    );
    Ok(())
}

#[test]
fn split_matrix_solid_bg_preserves_opposite_column_polarity() -> Result<(), String> {
    let root = repo_root();
    let vbufs = VirtualBufferMap::new();
    let btn = root.join("crates/widgets/src/standard/button.htmlx");
    let mut session = StudioSession::start(
        &btn,
        ArtboardPreset::Custom {
            width: 400,
            height: 200,
        },
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("start button: {d:?}"))?;
    assert!(session.apply_command(
        StudioCommand::SetWorkbenchMode {
            mode: "matrix".to_string(),
        },
        &vbufs
    ));
    assert!(session.apply_command(StudioCommand::SetMatrixThemeSplit { enabled: true }, &vbufs));
    assert!(session.apply_command(
        StudioCommand::SetCanvasBackground {
            bg: "dark".to_string(),
        },
        &vbufs
    ));
    let solid_split_scene = session.build_paint_scene(0);
    let mut light_col_bg = None;
    let mut dark_col_bg = None;
    for prim in &solid_split_scene.primitives {
        if let krui_scene::DrawPrimitive::StyledBox {
            rect,
            background_color,
            ..
        } = prim
            && rect.width >= 150.0
            && rect.height >= 150.0
            && background_color.a == 255
        {
            if rect.x < 10.0 {
                light_col_bg = Some(*background_color);
            } else {
                dark_col_bg = Some(*background_color);
            }
        }
    }
    assert_eq!(
        light_col_bg,
        Some(krui_style::Color::rgb(0xf8, 0xfa, 0xfc)),
        "light split column must stay light on solid Bg: Dark"
    );
    assert_eq!(
        dark_col_bg,
        Some(krui_style::Color::rgb(0x18, 0x1b, 0x22)),
        "dark split column must stay dark on solid Bg: Dark"
    );
    Ok(())
}

#[test]
fn switching_theme_restores_matching_styles_for_standard_and_raw_controls() -> Result<(), String> {
    let root = repo_root();
    let vbufs = VirtualBufferMap::new();
    let btn = root.join("crates/widgets/src/standard/button.htmlx");
    let mut std_sess = StudioSession::start(
        &btn,
        ArtboardPreset::Custom {
            width: 360,
            height: 180,
        },
        PreviewThemeChoice::Material3Expressive,
        &vbufs,
    )
    .map_err(|d| format!("start std btn: {d:?}"))?;
    std_sess.set_overlay(PreviewOverlayKind::Guides, false);
    let mut std_signatures = Vec::new();
    for slug in ["material3-expressive", "tailwind", "liquid-glass", "none"] {
        assert!(std_sess.apply_command(
            StudioCommand::SetTheme {
                slug: slug.to_string(),
            },
            &vbufs
        ));
        let sig = primary_button_signature(&std_sess.build_paint_scene(0));
        assert!(sig.is_some(), "expected styled button box for theme {slug}");
        std_signatures.push(sig);
    }
    assert_ne!(std_signatures[0], std_signatures[1], "M3 vs Tailwind");
    assert_ne!(std_signatures[1], std_signatures[2], "Tailwind vs Glass");

    let tmp = std::env::temp_dir().join(format!("krui_theme_where_{}", std::process::id()));
    drop(fs::remove_dir_all(&tmp));
    fs::create_dir_all(&tmp).map_err(|e| format!("mkdir: {e}"))?;
    let raw_htmlx = tmp.join("raw_controls.htmlx");
    let raw_css = tmp.join("raw_controls.css");
    fs::write(
        &raw_htmlx,
        r#"<div><button>Bare</button><button class="custom-btn">Custom</button><input placeholder="Name" /></div>"#,
    )
    .map_err(|e| format!("write htmlx: {e}"))?;
    fs::write(&raw_css, ".custom-btn { border-radius: 3px; }")
        .map_err(|e| format!("write css: {e}"))?;

    let mut raw_sess = StudioSession::start(
        &raw_htmlx,
        ArtboardPreset::Custom {
            width: 480,
            height: 180,
        },
        PreviewThemeChoice::Material3Expressive,
        &vbufs,
    )
    .map_err(|d| format!("start raw: {d:?}"))?;
    raw_sess.set_overlay(PreviewOverlayKind::Guides, false);
    let m3_scene = raw_sess.build_paint_scene(0);
    let m3_bare = primary_button_signature(&m3_scene);
    assert!(
        has_box_radius(&m3_scene, 3.0),
        "author .custom-btn border-radius: 3px must beat :where() M3 default"
    );

    assert!(raw_sess.apply_command(
        StudioCommand::SetTheme {
            slug: "tailwind".to_string(),
        },
        &vbufs
    ));
    let tw_scene = raw_sess.build_paint_scene(0);
    let tw_bare = primary_button_signature(&tw_scene);
    assert!(
        has_box_radius(&tw_scene, 3.0),
        "author .custom-btn border-radius: 3px must beat :where() Tailwind default"
    );
    assert_ne!(
        m3_bare, tw_bare,
        "bare <button> must visually change between M3 and Tailwind"
    );

    assert!(raw_sess.apply_command(
        StudioCommand::SetTheme {
            slug: "liquid-glass".to_string(),
        },
        &vbufs
    ));
    let lg_scene = raw_sess.build_paint_scene(0);
    let lg_bare = primary_button_signature(&lg_scene);
    assert!(
        has_box_radius(&lg_scene, 3.0),
        "author .custom-btn border-radius: 3px must beat :where() Glassmorphism default"
    );
    assert_ne!(
        tw_bare, lg_bare,
        "bare <button> must visually change between Tailwind and Glassmorphism"
    );

    drop(fs::remove_dir_all(&tmp));
    Ok(())
}

#[test]
fn unstyled_none_and_glassmorphism_flip_control_text_and_borders_with_bg() -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("krui_none_contrast_{}", std::process::id()));
    drop(fs::remove_dir_all(&tmp));
    fs::create_dir_all(&tmp).map_err(|e| format!("mkdir failed: {e}"))?;
    let raw_htmlx = tmp.join("raw_form.htmlx");
    fs::write(
        &raw_htmlx,
        r#"<div><button>Save</button><input placeholder="Name" /></div>"#,
    )
    .map_err(|e| format!("write raw_form: {e}"))?;

    let vbufs = VirtualBufferMap::new();
    let mut none_sess = StudioSession::start(
        &raw_htmlx,
        ArtboardPreset::Custom {
            width: 360,
            height: 180,
        },
        PreviewThemeChoice::None,
        &vbufs,
    )
    .map_err(|d| format!("start raw_form: {d:?}"))?;
    none_sess.set_overlay(PreviewOverlayKind::Guides, false);

    assert!(none_sess.apply_command(
        StudioCommand::SetCanvasBackground {
            bg: "light".to_string(),
        },
        &vbufs
    ));
    let (light_texts, light_borders) =
        scene_text_and_border_colors(&none_sess.build_paint_scene(0));
    assert!(
        light_texts.iter().any(|c| c.r < 80 && c.b < 80),
        "Theme: None on Bg: Light must draw dark text, got {light_texts:?}"
    );
    assert!(
        !light_borders.is_empty(),
        "Theme: None on Bg: Light must draw visible control borders"
    );

    assert!(none_sess.apply_command(
        StudioCommand::SetCanvasBackground {
            bg: "dark".to_string(),
        },
        &vbufs
    ));
    let (dark_texts, dark_borders) = scene_text_and_border_colors(&none_sess.build_paint_scene(0));
    assert!(
        dark_texts.iter().any(|c| c.r > 200 && c.b > 200),
        "Theme: None on Bg: Dark must draw light text, got {dark_texts:?}"
    );
    assert!(
        !dark_borders.is_empty() && dark_borders != light_borders,
        "Theme: None borders must adapt between light ({light_borders:?}) and dark ({dark_borders:?})"
    );

    let root = repo_root();
    let color_well = root.join("crates/widgets/src/liquid_glass/color_well.htmlx");
    let mut lg_sess = StudioSession::start(
        &color_well,
        ArtboardPreset::Custom {
            width: 360,
            height: 180,
        },
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("start color_well: {d:?}"))?;
    lg_sess.set_overlay(PreviewOverlayKind::Guides, false);

    assert!(lg_sess.apply_command(
        StudioCommand::SetCanvasBackground {
            bg: "light".to_string(),
        },
        &vbufs
    ));
    let (lg_light_texts, _) = scene_text_and_border_colors(&lg_sess.build_paint_scene(0));
    assert!(
        lg_light_texts
            .iter()
            .any(|c| c.r < 90 && c.g < 90 && c.b < 100),
        "Glassmorphism on Bg: Light must draw dark text, got {lg_light_texts:?}"
    );

    assert!(lg_sess.apply_command(
        StudioCommand::SetCanvasBackground {
            bg: "dark".to_string(),
        },
        &vbufs
    ));
    let (lg_dark_texts, _) = scene_text_and_border_colors(&lg_sess.build_paint_scene(0));
    assert!(
        lg_dark_texts.iter().any(|c| c.r > 200 && c.b > 200),
        "Glassmorphism on Bg: Dark must draw light text, got {lg_dark_texts:?}"
    );

    drop(fs::remove_dir_all(&tmp));
    Ok(())
}
