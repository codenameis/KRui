//! Lifecycle tests for diagnostic startup recovery, LRU per-target state cache,
//! `HoverAt` gating when overlays are hidden, and Glassmorphism Fit stage centering.

use krui_preview::{
    ArtboardPreset, PreviewOverlayKind, PreviewThemeChoice, ReloadOutcome, StudioCommand,
    StudioSession, VirtualBufferMap, normalize_path_key,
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

#[test]
fn start_or_diagnostic_survives_syntax_error_and_recovers_on_fix() -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("krui_diag_start_{}", std::process::id()));
    drop(fs::remove_dir_all(&tmp));
    fs::create_dir_all(&tmp).map_err(|e| format!("mkdir failed: {e}"))?;
    let broken = tmp.join("broken_start.htmlx");
    fs::write(&broken, "<div><span>unclosed</div>").map_err(|e| format!("write: {e}"))?;

    let mut vbufs = VirtualBufferMap::new();
    let mut session = StudioSession::start_or_diagnostic(
        &broken,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::None,
        &vbufs,
    );
    assert!(session.active_diagnostic().is_some());
    assert_eq!(session.node_count(), 0);
    let err_scene = session.build_paint_scene(0);
    assert!(
        !err_scene.primitives.is_empty(),
        "diagnostic banner must render even on empty tree"
    );

    vbufs.insert(
        normalize_path_key(&broken),
        "<div>Recovered</div>".to_string(),
    );
    assert_eq!(session.reload(&vbufs), ReloadOutcome::Remounted);
    assert!(session.active_diagnostic().is_none());
    assert!(session.node_count() >= 1);

    drop(fs::remove_dir_all(&tmp));
    Ok(())
}

#[test]
fn switch_target_preserves_lru_state_and_skips_same_target_remount() -> Result<(), String> {
    let root = repo_root();
    let vbufs = VirtualBufferMap::new();
    let btn = root.join("crates/widgets/src/standard/button.htmlx");
    let color_well = root.join("crates/widgets/src/liquid_glass/color_well.htmlx");

    let mut session = StudioSession::start(
        &btn,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("start button failed: {d:?}"))?;
    assert_eq!(
        session.switch_target(&btn, &vbufs),
        ReloadOutcome::Unchanged,
        "switching to already mounted healthy target must not remount"
    );
    assert!(session.apply_command(
        StudioCommand::MutateField {
            path: "label".to_string(),
            kind: "string".to_string(),
            value: "CachedLabel".to_string(),
        },
        &vbufs
    ));
    assert!(session.apply_command(
        StudioCommand::SetWorkbenchMode {
            mode: "matrix".to_string(),
        },
        &vbufs
    ));

    assert_eq!(
        session.switch_target(&color_well, &vbufs),
        ReloadOutcome::Remounted
    );
    assert_eq!(session.snapshot().workbench.mode, "fit");
    assert_eq!(
        session.snapshot().resolved_theme.as_deref(),
        Some("liquid-glass")
    );

    assert_eq!(
        session.switch_target(&btn, &vbufs),
        ReloadOutcome::Remounted
    );
    let restored = session.snapshot();
    assert_eq!(restored.workbench.mode, "matrix");
    assert!(
        restored
            .fields
            .iter()
            .any(|f| f.name == "label" && f.value == "CachedLabel"),
        "expected cached label restored, got {:?}",
        restored.fields
    );
    Ok(())
}

#[test]
fn hover_at_is_gated_when_guides_off_or_in_run_mode() -> Result<(), String> {
    let root = repo_root();
    let vbufs = VirtualBufferMap::new();
    let color_well = root.join("crates/widgets/src/liquid_glass/color_well.htmlx");
    let mut session = StudioSession::start(
        &color_well,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("start color_well failed: {d:?}"))?;
    drop(session.build_paint_scene(0));
    assert!(session.overlays().guides());
    let (w, h) = session.logical_size();
    assert!(
        session.apply_command(
            StudioCommand::HoverAt {
                x: (w / 2) as f32,
                y: (h / 2) as f32,
            },
            &vbufs
        ),
        "HoverAt must report dirty=true when guides and pick_mode are ON"
    );

    session.set_overlay(PreviewOverlayKind::Guides, false);
    assert!(!session.apply_command(
        StudioCommand::HoverAt {
            x: (w / 2) as f32,
            y: (h / 2) as f32,
        },
        &vbufs
    ));
    let off_scene = session.build_paint_scene(0);
    session.set_overlay(PreviewOverlayKind::Guides, true);
    let reenabled_scene = session.build_paint_scene(0);
    assert_eq!(
        off_scene.primitives.len(),
        reenabled_scene.primitives.len(),
        "turning guides OFF must clear stale hovered node so re-enabling does not flash it"
    );

    assert!(session.apply_command(StudioCommand::SetPickMode { enabled: false }, &vbufs));
    assert!(!session.apply_command(
        StudioCommand::HoverAt {
            x: (w / 2) as f32,
            y: (h / 2) as f32,
        },
        &vbufs
    ));
    Ok(())
}

#[test]
fn failed_switch_preserves_lru_cache_and_host_page_switch_resets_workbench() -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("krui_lru_atomic_{}", std::process::id()));
    drop(fs::remove_dir_all(&tmp));
    fs::create_dir_all(&tmp).map_err(|e| format!("mkdir failed: {e}"))?;
    let a_path = tmp.join("alpha.htmlx");
    let a_rs = tmp.join("alpha.rs");
    let b_path = tmp.join("beta.htmlx");
    fs::write(
        &a_rs,
        "#[derive(View)]\npub struct Alpha { label: String }\n",
    )
    .map_err(|e| format!("write a_rs: {e}"))?;
    fs::write(&a_path, r#"<div class="box">{label}</div>"#).map_err(|e| format!("write a: {e}"))?;
    fs::write(&b_path, r#"<div class="box">Beta</div>"#).map_err(|e| format!("write b: {e}"))?;

    let mut vbufs = VirtualBufferMap::new();
    let mut session = StudioSession::start(
        &a_path,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::None,
        &vbufs,
    )
    .map_err(|d| format!("start alpha: {d:?}"))?;
    assert!(session.apply_command(
        StudioCommand::MutateField {
            path: "label".to_string(),
            kind: "string".to_string(),
            value: "KeepMe".to_string(),
        },
        &vbufs
    ));
    assert_eq!(
        session.switch_target(&b_path, &vbufs),
        ReloadOutcome::Remounted
    );

    // Failed switch back to alpha must retain alpha's cached entry.
    let a_key = normalize_path_key(&a_path);
    vbufs.insert(a_key.clone(), "<div><span>broken</div>".to_string());
    assert!(matches!(
        session.switch_target(&a_path, &vbufs),
        ReloadOutcome::Failed(_)
    ));
    vbufs.remove(&a_key);
    assert_eq!(
        session.switch_target(&b_path, &vbufs),
        ReloadOutcome::Remounted
    );
    assert_eq!(
        session.switch_target(&a_path, &vbufs),
        ReloadOutcome::Remounted
    );
    assert!(
        session
            .snapshot()
            .fields
            .iter()
            .any(|f| f.name == "label" && f.value == "KeepMe"),
        "LRU cache entry must survive a failed switch_target"
    );

    // Direct switch from HostPage to the mounted host page must reset workbench to FullPage.
    let root = repo_root();
    let btn = root.join("crates/widgets/src/standard/button.htmlx");
    let mut host_sess = StudioSession::start(
        &btn,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("start btn: {d:?}"))?;
    if let Some(first_host) = host_sess.snapshot().workbench.hosts.first() {
        let host_path = PathBuf::from(&first_host.file);
        assert!(host_sess.apply_command(
            StudioCommand::SetHostPreview {
                file: Some(first_host.file.clone()),
            },
            &vbufs
        ));
        assert_eq!(host_sess.snapshot().workbench.mode, "host");
        assert_eq!(
            host_sess.switch_target(&host_path, &vbufs),
            ReloadOutcome::Remounted
        );
        let after = host_sess.snapshot();
        assert!(!after.workbench.is_standalone);
        assert_eq!(after.workbench.mode, "full-page");
    }

    drop(fs::remove_dir_all(&tmp));
    Ok(())
}

#[test]
fn child_triggered_liquid_glass_preserves_lg_stage_bg_class() -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("krui_lg_child_{}", std::process::id()));
    drop(fs::remove_dir_all(&tmp));
    fs::create_dir_all(&tmp).map_err(|e| format!("mkdir failed: {e}"))?;
    let child_htmlx = tmp.join("neutral_child.htmlx");
    let child_rs = tmp.join("neutral_child.rs");
    let wrapper = tmp.join("neutral_wrap.htmlx");
    fs::write(&child_htmlx, r#"<div class="plain-leaf">Leaf</div>"#)
        .map_err(|e| format!("write child htmlx: {e}"))?;
    fs::write(
        &child_rs,
        "use ui::{StylesheetSlot, View};\nuse krui_widgets::themes::LiquidGlassTheme;\n#[derive(View)]\npub struct NeutralChild { theme_sheet: StylesheetSlot<LiquidGlassTheme> }\n",
    )
    .map_err(|e| format!("write child rs: {e}"))?;
    fs::write(
        &wrapper,
        r#"<div class="plain-box"><neutral-child /></div>"#,
    )
    .map_err(|e| format!("write wrapper: {e}"))?;
    let vbufs = VirtualBufferMap::new();
    let mut session = StudioSession::start(
        &wrapper,
        ArtboardPreset::Custom {
            width: 800,
            height: 600,
        },
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("start wrapper: {d:?}"))?;
    assert_eq!(
        session.snapshot().resolved_theme.as_deref(),
        Some("liquid-glass")
    );
    assert!(session.apply_command(
        StudioCommand::SetCanvasBackground {
            bg: "theme".to_string(),
        },
        &vbufs
    ));
    let scene = session.build_paint_scene(0);
    let has_stage_gradient = scene.primitives.iter().any(|p| {
        matches!(
            p,
            krui_scene::DrawPrimitive::StyledBox {
                rect,
                effects: Some(fx),
                ..
            } if rect.width >= 799.0 && rect.height >= 599.0 && fx.background_gradient.is_some()
        )
    });
    assert!(
        has_stage_gradient,
        "child-triggered LiquidGlass must preserve full-bleed lg-stage-bg gradient on stage root"
    );
    assert!(session.snapshot().workbench.is_standalone);
    drop(fs::remove_dir_all(&tmp));
    Ok(())
}

fn checker_image_meta(
    scene: &krui_scene::PaintScene,
) -> Result<(u32, u32, krui_ui_types::ImageId), String> {
    match scene.primitives.first() {
        Some(krui_scene::DrawPrimitive::Image { payload, .. }) => match &payload.source {
            krui_ui_types::ImageSource::Decoded(img) => Ok((img.width, img.height, img.id)),
            other => Err(format!("expected decoded checker image, got {other:?}")),
        },
        other => Err(format!("expected checker Image at [0], got {other:?}")),
    }
}

#[test]
fn canvas_background_overrides_stage_clear_color_and_resize_logical_reports_changes()
-> Result<(), String> {
    let root = repo_root();
    let vbufs = VirtualBufferMap::new();
    let cb = root.join("crates/widgets/src/standard/checkbox_field.htmlx");
    let mut session = StudioSession::start(
        &cb,
        ArtboardPreset::Custom {
            width: 320,
            height: 200,
        },
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("start checkbox_field: {d:?}"))?;

    // Default Checker must prepend a cached theme-tinted checkerboard image at primitives[0].
    assert_eq!(session.snapshot().canvas_background, "checker");
    let first_scene = session.build_paint_scene(0);
    let expected_m3 = krui_preview::CheckerPalette::for_theme(
        Some(krui_widgets::themes::BuiltInTheme::Material3Expressive),
        krui_style::ColorScheme::Light,
    );
    assert_eq!(first_scene.clear_color, expected_m3.cell_a);
    let (w, h, first_id) = checker_image_meta(&first_scene)?;
    assert_eq!((w, h), (320, 200));
    let second_scene = session.build_paint_scene(0);
    let (_, _, second_id) = checker_image_meta(&second_scene)?;
    assert_eq!(
        first_id, second_id,
        "identical frames must reuse cached checker payload"
    );

    // Solid presets and custom hex must update clear_color, snapshot slug, and auto-align polarity (Option 2A).
    for (slug, expected_color, expected_scheme) in [
        ("dark", krui_style::Color::rgb(0x18, 0x1b, 0x22), "dark"),
        ("neutral", krui_style::Color::rgb(0x47, 0x55, 0x69), "dark"),
        ("light", krui_style::Color::rgb(0xf8, 0xfa, 0xfc), "light"),
        ("#123456", krui_style::Color::rgb(0x12, 0x34, 0x56), "dark"),
        ("#eef2f6", krui_style::Color::rgb(0xee, 0xf2, 0xf6), "light"),
    ] {
        assert!(session.apply_command(
            StudioCommand::SetCanvasBackground {
                bg: slug.to_string(),
            },
            &vbufs
        ));
        let snap = session.snapshot();
        assert_eq!(snap.canvas_background, slug);
        assert_eq!(
            snap.effective_color_scheme, expected_scheme,
            "effective_color_scheme mismatch for canvas bg {slug}"
        );
        assert_eq!(
            session.build_paint_scene(0).clear_color,
            expected_color,
            "clear_color mismatch for canvas bg {slug}"
        );
    }

    // Switching back to Theme restores theme clear_color.
    assert!(session.apply_command(
        StudioCommand::SetCanvasBackground {
            bg: "theme".to_string(),
        },
        &vbufs
    ));
    assert_eq!(
        session.build_paint_scene(0).clear_color,
        krui_style::Color::TRANSPARENT
    );

    // resize_logical tracks standalone changes and returns false for no-op or device frame.
    assert!(session.resize_logical(640, 420));
    assert_eq!(session.logical_size(), (640, 420));
    assert!(!session.resize_logical(640, 420));
    session.set_device_frame(Some(krui_preview::DeviceFramePreset::Iphone15));
    assert!(!session.resize_logical(500, 300));
    Ok(())
}

#[test]
fn solid_canvas_bg_resets_explicit_scheme_and_preserves_manual_override() -> Result<(), String> {
    let root = repo_root();
    let vbufs = VirtualBufferMap::new();
    let cb = root.join("crates/widgets/src/standard/checkbox_field.htmlx");
    let mut session = StudioSession::start(
        &cb,
        ArtboardPreset::Custom {
            width: 320,
            height: 200,
        },
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("start checkbox_field: {d:?}"))?;

    assert!(session.apply_command(
        StudioCommand::SetCanvasBackground {
            bg: "light".to_string(),
        },
        &vbufs
    ));
    session.set_color_scheme(krui_style::ColorSchemePreference::Dark);
    assert_eq!(session.snapshot().effective_color_scheme, "dark");
    assert!(session.apply_command(
        StudioCommand::SetCanvasBackground {
            bg: "dark".to_string(),
        },
        &vbufs
    ));
    assert_eq!(
        session.scheme_pref(),
        krui_style::ColorSchemePreference::System
    );
    assert_eq!(session.snapshot().effective_color_scheme, "dark");
    Ok(())
}

#[test]
fn host_page_preserves_mode_on_reload_and_restores_state_on_exit_plus_device_frame_scale()
-> Result<(), String> {
    let root = repo_root();
    let vbufs = VirtualBufferMap::new();
    let btn = root.join("crates/widgets/src/standard/button.htmlx");
    let mut session = StudioSession::start(
        &btn,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("start button: {d:?}"))?;

    assert!(session.apply_command(StudioCommand::SetRenderScale { scale: 2.0 }, &vbufs));
    session.set_device_frame(Some(krui_preview::DeviceFramePreset::Iphone15));
    assert!(
        (session.snapshot().render_scale - 1.0).abs() < f32::EPSILON,
        "device_frame renders at 1x so snapshot.render_scale must report 1.0"
    );
    session.set_device_frame(None);
    assert!((session.snapshot().render_scale - 2.0).abs() < f32::EPSILON);

    assert!(session.apply_command(
        StudioCommand::MutateField {
            path: "label".to_string(),
            kind: "string".to_string(),
            value: "KeepHostExit".to_string(),
        },
        &vbufs
    ));
    let first_host = session
        .snapshot()
        .workbench
        .hosts
        .first()
        .cloned()
        .ok_or_else(|| "expected button.htmlx to have at least one host caller".to_string())?;
    assert!(session.apply_command(
        StudioCommand::SetHostPreview {
            file: Some(first_host.file.clone()),
        },
        &vbufs
    ));
    assert_eq!(session.snapshot().workbench.mode, "host");
    assert_eq!(session.reload(&vbufs), ReloadOutcome::Remounted);
    assert_eq!(session.snapshot().workbench.mode, "host");
    assert!(session.apply_command(
        StudioCommand::SetTheme {
            slug: "tailwind".to_string(),
        },
        &vbufs
    ));
    assert_eq!(session.snapshot().workbench.mode, "host");

    assert!(session.apply_command(
        StudioCommand::SetWorkbenchMode {
            mode: "fit".to_string(),
        },
        &vbufs
    ));
    let exited = session.snapshot();
    assert_eq!(exited.workbench.mode, "fit");
    assert!(
        exited
            .fields
            .iter()
            .any(|f| f.name == "label" && f.value == "KeepHostExit"),
        "exiting HostPage must preserve mutated component state, got {:?}",
        exited.fields
    );

    // ResetState/restart while in HostPage must re-seed component defaults.
    assert!(session.apply_command(
        StudioCommand::SetHostPreview {
            file: Some(first_host.file),
        },
        &vbufs
    ));
    assert_eq!(session.restart(&vbufs), ReloadOutcome::Remounted);
    assert_eq!(session.snapshot().workbench.mode, "host");
    assert!(session.apply_command(
        StudioCommand::SetWorkbenchMode {
            mode: "fit".to_string(),
        },
        &vbufs
    ));
    assert!(
        !session
            .snapshot()
            .fields
            .iter()
            .any(|f| f.name == "label" && f.value == "KeepHostExit"),
        "restart() in HostPage must reset stale widget state"
    );
    Ok(())
}
