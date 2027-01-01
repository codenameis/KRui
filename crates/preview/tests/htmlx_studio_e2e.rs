//! End-to-end tests verifying real `.htmlx` templates, `d:*` design data, CSS hot-patch,
//! bidirectional source sync, and non-destructive diagnostic recovery in `krui-preview`.

use krui_preview::{
    ArtboardPreset, PreviewThemeChoice, ReloadOutcome, StudioCommand, StudioSession,
    VirtualBufferMap, normalize_path_key,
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
fn real_showcase_pages_mount_expand_controls_and_produce_paint_primitives() {
    let root = repo_root();
    let vbufs = VirtualBufferMap::new();
    for rel in [
        "apps/showcase/src/ui/pages/main_page.htmlx",
        "apps/showcase/src/ui/pages/common_page.htmlx",
        "crates/controls/src/standard/button.htmlx",
    ] {
        let path = root.join(rel);
        let mut session = StudioSession::start(
            &path,
            ArtboardPreset::Desktop1280x800,
            PreviewThemeChoice::Auto,
            &vbufs,
        )
        .unwrap_or_else(|d| panic!("failed to mount {rel}: {d:?}"));
        let scene = session.build_paint_scene(0);
        assert!(
            session.node_count() >= 1,
            "expected mounted nodes for {rel}"
        );
        assert!(
            !scene.primitives.is_empty(),
            "expected non-empty paint primitives for {rel}"
        );
        let snap = session.snapshot();
        assert!(!snap.visual_tree.is_empty());
    }
}

#[test]
fn design_attrs_css_hot_patch_source_sync_and_error_recovery() {
    let tmp = std::env::temp_dir().join(format!("krui_preview_e2e_{}", std::process::id()));
    drop(fs::remove_dir_all(&tmp));
    fs::create_dir_all(&tmp).expect("mkdir tmp");
    let htmlx_path = tmp.join("sample_card.htmlx");
    let css_path = tmp.join("sample_card.css");
    let rs_path = tmp.join("sample_card.rs");

    fs::write(
        &rs_path,
        "use ui::View;\n#[derive(View)]\npub struct SampleCard {\n    flag: bool,\n    items: Vec<String>,\n}\nimpl SampleCard { fn on_save(&mut self) {} }\n",
    )
    .expect("write rs");
    fs::write(
        &css_path,
        ".card { display: flex; flex-direction: column; width: 300px; height: 200px; padding: 12px; background-color: #202020; }",
    )
    .expect("write css");
    let htmlx = r#"<div class="card">
  <span d:text="한글 디자인 미리보기">런타임 기본값</span>
  <input type="text" d:value="초기값" bind:value="text" />
  <template if="flag" d:if="true"><button type="button" @click="on_save">저장</button></template>
  <template each="item in items" key="item.id" d:count="4"><div class="row">{{ item.label }}</div></template>
</div>"#;
    fs::write(&htmlx_path, htmlx).expect("write htmlx");

    let mut vbufs = VirtualBufferMap::new();
    let mut session = StudioSession::start(
        &htmlx_path,
        ArtboardPreset::Hmi800x480,
        PreviewThemeChoice::Material3Expressive,
        &vbufs,
    )
    .expect("start session");
    let _scene = session.build_paint_scene(0);
    let snap = session.snapshot();
    // Root div + span + input + button + 4 repeated rows = 8 nodes.
    assert_eq!(
        snap.visual_tree.len(),
        8,
        "expected d:if=true and d:count=4: {:?}",
        snap.visual_tree
    );
    assert!(snap.actions.iter().any(|a| a == "on_save"));

    // Bidirectional cursor -> repeated `<template each>` node resolution.
    assert!(session.apply_command(
        StudioCommand::SelectAtSource {
            file: htmlx_path.to_string_lossy().to_string(),
            line: 5,
            column: 65,
        },
        &vbufs
    ));
    let sel_snap = session.snapshot();
    let selected = sel_snap.selected.expect("selected row");
    assert_eq!(selected.tag, "div");
    assert_eq!(selected.line, 5);

    // CSS-only virtual update fast-patches without remounting.
    vbufs.insert(
        normalize_path_key(&css_path),
        ".card { display: flex; flex-direction: column; width: 320px; height: 220px; padding: 16px; background-color: #334155; }".to_string(),
    );
    assert_eq!(session.reload(&vbufs), ReloadOutcome::CssPatched);
    assert_eq!(session.reload_count(), 0);
    assert_eq!(session.snapshot().style_patch_count, 1);

    // Malformed `.htmlx` reports line/col diagnostic while preserving the last good tree.
    let prev_nodes = session.node_count();
    vbufs.insert(
        normalize_path_key(&htmlx_path),
        "<div><span>unclosed</div>".to_string(),
    );
    let fail = session.reload(&vbufs);
    match fail {
        ReloadOutcome::Failed(diag) => {
            assert_eq!(diag.line, 1);
            assert!(diag.message.contains("mismatched") || diag.message.contains("unclosed"));
        }
        other => panic!("expected Failed diagnostic, got {other:?}"),
    }
    assert_eq!(
        session.node_count(),
        prev_nodes,
        "last good tree must stay intact"
    );

    drop(fs::remove_dir_all(&tmp));
}

#[test]
fn auto_theme_icon_svg_dark_mode_and_smart_seeding_work_for_controls_and_pages()
-> Result<(), String> {
    let root = repo_root();
    let vbufs = VirtualBufferMap::new();

    let digit_path = root.join("crates/controls/src/liquid_glass/digit_entry.htmlx");
    let mut digit = StudioSession::start(
        &digit_path,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("digit_entry mount failed: {d:?}"))?;
    let _scene = digit.build_paint_scene(0);
    assert_eq!(
        digit.snapshot().resolved_theme.as_deref(),
        Some("liquid-glass")
    );
    let d_snap = digit.snapshot();
    assert!(
        d_snap
            .fields
            .iter()
            .any(|f| f.name == "d1" && f.value == "d1"),
        "expected d1 seeded to concise label, got {:?}",
        d_snap.fields
    );
    assert!(
        d_snap
            .visual_tree
            .first()
            .is_some_and(|r| r.tag == "div" && r.depth == 0),
        "synthetic stage wrapper must stay hidden from visual tree"
    );

    let split_path = root.join("crates/controls/src/material3/split_button.htmlx");
    let mut split = StudioSession::start(
        &split_path,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("split_button mount failed: {d:?}"))?;
    let _scene = split.build_paint_scene(0);
    assert_eq!(
        split.snapshot().resolved_theme.as_deref(),
        Some("material3-expressive")
    );
    split.set_color_scheme(krui_style::ColorSchemePreference::Dark);
    assert!(split.stage_root().is_some());

    let snack_path = root.join("crates/controls/src/material3/snackbar.htmlx");
    let mut snack = StudioSession::start(
        &snack_path,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("snackbar mount failed: {d:?}"))?;
    let snack_scene = snack.build_paint_scene(0);
    assert_eq!(
        snack.snapshot().resolved_theme.as_deref(),
        Some("material3-expressive")
    );
    assert!(
        snack
            .snapshot()
            .fields
            .iter()
            .any(|f| f.name == "visible" && f.value == "true"),
        "single-branch root overlay snackbar should default visible=true"
    );
    assert!(!snack_scene.primitives.is_empty());

    let stat_path = root.join("crates/controls/src/tailwind/stat_card.htmlx");
    let mut stat = StudioSession::start(
        &stat_path,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("stat_card mount failed: {d:?}"))?;
    let _scene = stat.build_paint_scene(0);
    assert_eq!(stat.snapshot().resolved_theme.as_deref(), Some("tailwind"));
    assert!(
        stat.snapshot()
            .fields
            .iter()
            .any(|f| f.name == "tone" && f.value == "up"),
        "expected tone seeded from == 'up' literal"
    );

    let main_path = root.join("apps/showcase/src/ui/pages/main_page.htmlx");
    let mut main = StudioSession::start(
        &main_path,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("main_page mount failed: {d:?}"))?;
    let _scene = main.build_paint_scene(0);
    assert_eq!(
        main.snapshot().resolved_theme.as_deref(),
        Some("material3-expressive"),
        "main_page should inherit Material3Expressive from child common_page"
    );

    let icon_path = root.join("crates/controls/src/standard/icon.htmlx");
    let mut icon = StudioSession::start(
        &icon_path,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("icon mount failed: {d:?}"))?;
    let _scene = icon.build_paint_scene(0);
    assert!(
        icon.snapshot()
            .fields
            .iter()
            .any(|f| f.name == "svg_src" && !f.value.is_empty()),
        "ui-icon standalone preview must derive non-empty svg_src"
    );
    Ok(())
}

#[test]
fn crate_user_css_via_include_str_is_auto_discovered_and_hot_patched() -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("krui_user_css_e2e_{}", std::process::id()));
    drop(fs::remove_dir_all(&tmp));
    fs::create_dir_all(tmp.join("src")).map_err(|e| format!("mkdir failed: {e}"))?;
    fs::write(
        tmp.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|e| format!("write Cargo.toml: {e}"))?;
    let brand_css = tmp.join("brand.css");
    fs::write(
        &brand_css,
        ":root { --brand: #ff0066; } .chip { background-color: var(--brand); color: #ffffff; }",
    )
    .map_err(|e| format!("write brand.css: {e}"))?;
    fs::write(
        tmp.join("src/lib.rs"),
        "pub const BRAND_CSS: &str = include_str!(\"../brand.css\");\n",
    )
    .map_err(|e| format!("write lib.rs: {e}"))?;
    let widget_htmlx = tmp.join("src/my_widget.htmlx");
    fs::write(&widget_htmlx, r#"<div class="chip">Brand</div>"#)
        .map_err(|e| format!("write htmlx: {e}"))?;

    let mut vbufs = VirtualBufferMap::new();
    let mut session = StudioSession::start(
        &widget_htmlx,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::None,
        &vbufs,
    )
    .map_err(|d| format!("start user crate session: {d:?}"))?;
    assert!(
        session
            .tracked_files()
            .iter()
            .any(|p| p.ends_with("brand.css")),
        "expected brand.css to be tracked: {:?}",
        session.tracked_files()
    );
    let _scene = session.build_paint_scene(0);

    vbufs.insert(
        normalize_path_key(&brand_css),
        ":root { --brand: #00aa88; } .chip { background-color: var(--brand); color: #ffffff; }"
            .to_string(),
    );
    assert_eq!(session.reload(&vbufs), ReloadOutcome::CssPatched);
    assert_eq!(session.snapshot().style_patch_count, 1);

    drop(fs::remove_dir_all(&tmp));
    Ok(())
}
