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
        "crates/widgets/src/standard/button.htmlx",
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
  <input type="text" d:value="초기값" value={text} />
  <template if={flag} d:if="true"><button type="button" @click={on_save}>저장</button></template>
  <template each={item in items} key={item.id} d:count="4"><div class="row">{item.label}</div></template>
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

    let digit_path = root.join("crates/widgets/src/liquid_glass/digit_entry.htmlx");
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

    let split_path = root.join("crates/widgets/src/material3/split_button.htmlx");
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

    let snack_path = root.join("crates/widgets/src/material3/snackbar.htmlx");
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

    let stat_path = root.join("crates/widgets/src/tailwind/stat_card.htmlx");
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

    let icon_path = root.join("crates/widgets/src/standard/icon.htmlx");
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

#[test]
fn newly_created_and_deleted_sibling_css_hot_patches_without_restart() -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("krui_sibling_css_e2e_{}", std::process::id()));
    drop(fs::remove_dir_all(&tmp));
    fs::create_dir_all(&tmp).map_err(|e| format!("mkdir failed: {e}"))?;
    let htmlx_path = tmp.join("fresh_widget.htmlx");
    let rs_path = tmp.join("fresh_widget.rs");
    let css_path = tmp.join("fresh_widget.css");
    fs::write(&rs_path, "pub struct FreshWidget;\n")
        .map_err(|e| format!("write rs failed: {e}"))?;
    fs::write(&htmlx_path, r#"<div class="box">Fresh</div>"#)
        .map_err(|e| format!("write htmlx failed: {e}"))?;

    let mut vbufs = VirtualBufferMap::new();
    let mut session = StudioSession::start(
        &htmlx_path,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::None,
        &vbufs,
    )
    .map_err(|d| format!("start failed: {d:?}"))?;
    assert!(
        !session
            .tracked_files()
            .iter()
            .any(|p| p.ends_with("fresh_widget.css")),
        "missing sibling css must not start tracked"
    );
    assert_eq!(session.reload_count(), 0);
    assert_eq!(session.snapshot().style_patch_count, 0);
    let r0 = select_node_rect(&mut session, "root", &vbufs)?;
    assert!((r0.width - 120.0).abs() > 1.0 || (r0.height - 60.0).abs() > 1.0);

    let css_key = normalize_path_key(&css_path);
    vbufs.insert(
        css_key.clone(),
        ".box { width: 120px; height: 60px; background-color: #2563eb; }".to_string(),
    );
    assert_eq!(session.reload(&vbufs), ReloadOutcome::CssPatched);
    assert_eq!(session.reload_count(), 0);
    assert_eq!(session.snapshot().style_patch_count, 1);
    assert!(
        session
            .tracked_files()
            .iter()
            .any(|p| p.ends_with("fresh_widget.css")),
        "virtual sibling css must join tracked_files"
    );
    let r1 = select_node_rect(&mut session, "root", &vbufs)?;
    assert_rect_approx(r1, 120.0, 60.0, "virtual css create");
    assert_eq!(session.reload(&vbufs), ReloadOutcome::Unchanged);

    fs::write(
        &css_path,
        ".box { width: 180px; height: 80px; background-color: #059669; }",
    )
    .map_err(|e| format!("write css failed: {e}"))?;
    vbufs.remove(&css_key);
    assert_eq!(session.reload(&vbufs), ReloadOutcome::CssPatched);
    assert_eq!(session.reload_count(), 0);
    assert_eq!(session.snapshot().style_patch_count, 2);
    let r2 = select_node_rect(&mut session, "root", &vbufs)?;
    assert_rect_approx(r2, 180.0, 80.0, "disk css write");

    fs::remove_file(&css_path).map_err(|e| format!("remove css failed: {e}"))?;
    assert_eq!(session.reload(&vbufs), ReloadOutcome::CssPatched);
    assert_eq!(session.reload_count(), 0);
    assert_eq!(session.snapshot().style_patch_count, 3);
    assert!(session.active_diagnostic().is_none());
    assert!(
        !session
            .tracked_files()
            .iter()
            .any(|p| p.ends_with("fresh_widget.css")),
        "deleted sibling css must leave tracked_files cleanly"
    );
    let r3 = select_node_rect(&mut session, "root", &vbufs)?;
    assert_rect_not_approx(r3, 180.0, 80.0, "unstyled after css delete");
    assert_eq!(session.reload(&vbufs), ReloadOutcome::Unchanged);

    drop(fs::remove_dir_all(&tmp));
    Ok(())
}

#[test]
fn invalid_sibling_css_recovery_and_uppercase_htmlx_hot_patch() -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("krui_upper_css_e2e_{}", std::process::id()));
    drop(fs::remove_dir_all(&tmp));
    fs::create_dir_all(&tmp).map_err(|e| format!("mkdir failed: {e}"))?;
    let htmlx_path = tmp.join("fresh_widget.htmlx");
    let css_path = tmp.join("fresh_widget.css");
    fs::write(&htmlx_path, r#"<div class="box">Fresh</div>"#)
        .map_err(|e| format!("write htmlx failed: {e}"))?;

    let vbufs = VirtualBufferMap::new();
    let mut session = StudioSession::start(
        &htmlx_path,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::None,
        &vbufs,
    )
    .map_err(|d| format!("start failed: {d:?}"))?;

    // Invalid UTF-8 sibling CSS sets diagnostic; deleting it must clear the stuck banner.
    fs::write(&css_path, [0xff_u8, 0xfe, 0xfd])
        .map_err(|e| format!("write invalid css failed: {e}"))?;
    assert!(matches!(session.reload(&vbufs), ReloadOutcome::Failed(_)));
    assert!(session.active_diagnostic().is_some());
    fs::remove_file(&css_path).map_err(|e| format!("remove invalid css failed: {e}"))?;
    assert_eq!(session.reload(&vbufs), ReloadOutcome::CssPatched);
    assert!(
        session.active_diagnostic().is_none(),
        "deleting invalid sibling css must clear diagnostic banner"
    );
    assert_eq!(session.reload(&vbufs), ReloadOutcome::Unchanged);

    // Uppercase `.HTMLX` extension must still support sibling `.css` CSS-only hot-patching.
    let upper_htmlx = tmp.join("UpperCard.HTMLX");
    let upper_css = tmp.join("UpperCard.css");
    fs::write(&upper_htmlx, r#"<div class="upper">Upper</div>"#)
        .map_err(|e| format!("write upper htmlx failed: {e}"))?;
    let mut upper_vbufs = VirtualBufferMap::new();
    let mut upper = StudioSession::start(
        &upper_htmlx,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::None,
        &upper_vbufs,
    )
    .map_err(|d| format!("upper start failed: {d:?}"))?;
    upper_vbufs.insert(
        normalize_path_key(&upper_css),
        ".upper { width: 150px; height: 45px; }".to_string(),
    );
    assert_eq!(upper.reload(&upper_vbufs), ReloadOutcome::CssPatched);
    assert_eq!(upper.reload_count(), 0);
    let ru = select_node_rect(&mut upper, "root", &upper_vbufs)?;
    assert!(
        (ru.width - 150.0).abs() < 0.5 && (ru.height - 45.0).abs() < 0.5,
        "expected 150x45 for uppercase .HTMLX sibling css, got {ru:?}"
    );

    drop(fs::remove_dir_all(&tmp));
    Ok(())
}

#[test]
fn multi_component_cascade_order_and_ghost_extra_css_stay_consistent() -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("krui_cascade_order_e2e_{}", std::process::id()));
    drop(fs::remove_dir_all(&tmp));
    fs::create_dir_all(&tmp).map_err(|e| format!("mkdir failed: {e}"))?;
    let z_htmlx = tmp.join("z_page.htmlx");
    let z_css = tmp.join("z_page.css");
    let a_htmlx = tmp.join("a_card.htmlx");
    let a_css = tmp.join("a_card.css");
    let extra_css = tmp.join("extra.css");

    fs::write(&a_htmlx, r#"<div class="card-box">Child</div>"#)
        .map_err(|e| format!("write a_card.htmlx: {e}"))?;
    fs::write(&a_css, ".card-box { width: 110px; height: 40px; }")
        .map_err(|e| format!("write a_card.css: {e}"))?;
    fs::write(&z_htmlx, r#"<div class="box"><a-card /></div>"#)
        .map_err(|e| format!("write z_page.htmlx: {e}"))?;
    fs::write(&z_css, ".box { width: 140px; height: 50px; }")
        .map_err(|e| format!("write z_page.css: {e}"))?;
    fs::write(&extra_css, ".box { min-width: 260px; min-height: 90px; }")
        .map_err(|e| format!("write extra.css: {e}"))?;

    let mut vbufs = VirtualBufferMap::new();
    let mut session = StudioSession::start(
        &z_htmlx,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::None,
        &vbufs,
    )
    .map_err(|d| format!("start z_page failed: {d:?}"))?;
    assert_eq!(
        session.reload(&vbufs),
        ReloadOutcome::Unchanged,
        "DFS mount order must match hot-patch hash order even when child sorts before parent"
    );

    let main_path = repo_root().join("apps/showcase/src/ui/pages/main_page.htmlx");
    let mut main_session = StudioSession::start(
        &main_path,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("main_page start: {d:?}"))?;
    assert_eq!(main_session.reload(&vbufs), ReloadOutcome::Unchanged);

    vbufs.insert(
        normalize_path_key(&a_css),
        ".card-box { width: 220px; height: 44px; }".to_string(),
    );
    assert_eq!(session.reload(&vbufs), ReloadOutcome::CssPatched);
    assert_eq!(session.reload_count(), 0);
    let rc = select_node_rect(&mut session, "root/0:a-card", &vbufs)?;
    assert!(
        (rc.width - 220.0).abs() < 0.5 && (rc.height - 44.0).abs() < 0.5,
        "expected child 220x44 after hot-patch, got {rc:?}"
    );

    // Removed extra CSS must not be promoted into scoped sheets after a failed remount.
    session.set_extra_stylesheets(vec![extra_css], &vbufs);
    let re = select_node_rect(&mut session, "root", &vbufs)?;
    assert!(
        (re.width - 260.0).abs() < 0.5,
        "expected extra.css width 260, got {re:?}"
    );
    let z_key = normalize_path_key(&z_htmlx);
    vbufs.insert(z_key.clone(), "<div><span>bad</div>".to_string());
    session.set_extra_stylesheets(Vec::new(), &vbufs);
    assert!(session.active_diagnostic().is_some());
    vbufs.remove(&z_key);
    assert_eq!(session.reload(&vbufs), ReloadOutcome::CssPatched);
    assert!(session.active_diagnostic().is_none());
    assert!(
        !session
            .tracked_files()
            .iter()
            .any(|p| p.ends_with("extra.css")),
        "removed extra.css must be dropped from tracked_files"
    );
    let restored = select_node_rect(&mut session, "root", &vbufs)?;
    assert!(
        (restored.width - 140.0).abs() < 0.5,
        "expected z_page.css width 140 after extra.css removal, got {restored:?}"
    );

    drop(fs::remove_dir_all(&tmp));
    Ok(())
}

#[test]
fn failed_switch_target_preserves_selection_and_recovers_on_reload() -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("krui_switch_recover_e2e_{}", std::process::id()));
    drop(fs::remove_dir_all(&tmp));
    fs::create_dir_all(&tmp).map_err(|e| format!("mkdir failed: {e}"))?;
    let good_htmlx = tmp.join("good.htmlx");
    let good_rs = tmp.join("good.rs");
    let broken_htmlx = tmp.join("broken.htmlx");
    let broken_rs = tmp.join("broken.rs");
    fs::write(
        &good_rs,
        "#[derive(View)]\npub struct GoodView {\n    title: String,\n}\nimpl Default for GoodView {\n    fn default() -> Self {\n        Self {\n            title: \"Good\".to_string(),\n        }\n    }\n}\n",
    )
    .map_err(|e| format!("write good.rs: {e}"))?;
    fs::write(&good_htmlx, r#"<div class="box">{title}</div>"#)
        .map_err(|e| format!("write good.htmlx: {e}"))?;
    fs::write(
        &broken_rs,
        "#[derive(View)]\npub struct BrokenView {\n    title: String,\n}\nimpl Default for BrokenView {\n    fn default() -> Self {\n        Self {\n            title: \"Broken\".to_string(),\n        }\n    }\n}\n",
    )
    .map_err(|e| format!("write broken.rs: {e}"))?;
    fs::write(&broken_htmlx, "<div><span>unclosed</div>")
        .map_err(|e| format!("write broken.htmlx: {e}"))?;

    let mut vbufs = VirtualBufferMap::new();
    let mut session = StudioSession::start(
        &good_htmlx,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::None,
        &vbufs,
    )
    .map_err(|d| format!("start good.htmlx failed: {d:?}"))?;
    assert!(
        session
            .snapshot()
            .fields
            .iter()
            .any(|f| f.name == "title" && f.value == "Good"),
        "expected initial title=Good, got {:?}",
        session.snapshot().fields
    );

    assert!(session.apply_command(
        StudioCommand::SelectNode {
            path_key: "root".to_string(),
        },
        &vbufs
    ));
    drop(session.build_paint_scene(0));
    assert!(session.snapshot().selected.is_some());
    assert!(matches!(
        session.switch_target(&broken_htmlx, &vbufs),
        ReloadOutcome::Failed(_)
    ));
    assert!(session.active_diagnostic().is_some());
    assert!(session.snapshot().selected.is_some());

    vbufs.insert(
        normalize_path_key(&broken_htmlx),
        r#"<div class="fixed">{title}</div>"#.to_string(),
    );
    assert_eq!(session.reload(&vbufs), ReloadOutcome::Remounted);
    assert!(session.active_diagnostic().is_none());
    assert!(session.snapshot().selected.is_none());
    assert!(
        session
            .snapshot()
            .fields
            .iter()
            .any(|f| f.name == "title" && f.value == "Broken"),
        "recovered target must seed broken.rs defaults instead of stale good.rs state: {:?}",
        session.snapshot().fields
    );
    assert!(
        session
            .snapshot()
            .visual_tree
            .iter()
            .any(|row| row.source_file.ends_with("broken.htmlx")),
        "expected visual tree from recovered broken.htmlx"
    );

    drop(fs::remove_dir_all(&tmp));
    Ok(())
}

fn assert_rect_approx(rect: krui_style::LayoutRect, w: f32, h: f32, label: &str) {
    assert!(
        (rect.width - w).abs() < 0.5 && (rect.height - h).abs() < 0.5,
        "expected {w}x{h} for {label}, got {rect:?}"
    );
}

fn assert_rect_not_approx(rect: krui_style::LayoutRect, w: f32, h: f32, label: &str) {
    assert!(
        (rect.width - w).abs() > 1.0 && (rect.height - h).abs() > 1.0,
        "expected geometry != {w}x{h} for {label}, got {rect:?}"
    );
}

fn select_node_rect(
    session: &mut StudioSession,
    path_key: &str,
    vbufs: &VirtualBufferMap,
) -> Result<krui_style::LayoutRect, String> {
    assert!(session.apply_command(
        StudioCommand::SelectNode {
            path_key: path_key.to_string(),
        },
        vbufs
    ));
    drop(session.build_paint_scene(0));
    session
        .snapshot()
        .selected
        .map(|s| s.box_model.border_rect)
        .ok_or_else(|| format!("node `{path_key}` not found in snapshot"))
}

#[test]
fn component_workbench_fit_matrix_context_and_usage_snippet() -> Result<(), String> {
    let root = repo_root();
    let vbufs = VirtualBufferMap::new();
    let btn_path = root.join("crates/widgets/src/standard/button.htmlx");
    let mut session = StudioSession::start(
        &btn_path,
        ArtboardPreset::Desktop1280x800,
        PreviewThemeChoice::Auto,
        &vbufs,
    )
    .map_err(|d| format!("button start failed: {d:?}"))?;
    let snap = session.snapshot();
    assert!(snap.workbench.is_standalone);
    assert_eq!(snap.workbench.mode, "fit");
    assert_eq!(
        (snap.width, snap.height),
        (1280, 800),
        "standalone widget must keep full artboard viewport without auto-shrinking"
    );
    assert!(
        snap.workbench.measured_width > 0 && snap.workbench.measured_height > 0,
        "measured metadata should still be populated: {:?}",
        snap.workbench
    );
    assert!(snap.workbench.usage_snippet.starts_with("<ui-button"));
    let u = &snap.workbench.usage_snippet;
    assert!(
        !u.contains("icon=\"Icon\"") && !u.contains("disabled="),
        "usage={u}"
    );
    assert!(
        snap.fields
            .iter()
            .any(|f| f.name == "icon" && f.value.is_empty()),
        "fields={:?}",
        snap.fields
    );
    assert!(
        snap.fields
            .iter()
            .any(|f| f.name == "variant" && !f.options.is_empty()),
        "fields={:?}",
        snap.fields
    );

    assert!(session.apply_command(
        StudioCommand::SetWorkbenchMode {
            mode: "matrix".to_string()
        },
        &vbufs
    ));
    assert!(session.apply_command(StudioCommand::SetMatrixThemeSplit { enabled: true }, &vbufs));
    let m_snap = session.snapshot();
    assert_eq!(m_snap.workbench.mode, "matrix");
    assert!(m_snap.workbench.theme_split && session.node_count() > 6);
    let scene = session.build_paint_scene(0);
    let svg_batches = scene
        .primitives
        .iter()
        .filter(|p| matches!(p, krui_scene::DrawPrimitive::CanvasBatch { commands, .. } if !commands.is_empty()))
        .count();
    assert!(
        svg_batches >= 4,
        "expected >=4 decoded SVG icon batches, got {svg_batches}"
    );

    assert_matrix_persistence_and_host_allowlist(&mut session, &vbufs);

    assert!(session.apply_command(
        StudioCommand::SetWorkbenchMode {
            mode: "card".to_string()
        },
        &vbufs
    ));
    assert_eq!(session.snapshot().workbench.mode, "card");

    if let Some(first_host) = snap.workbench.hosts.first() {
        assert!(session.apply_command(
            StudioCommand::SetHostPreview {
                file: Some(first_host.file.clone())
            },
            &vbufs,
        ));
        assert_eq!(session.snapshot().workbench.mode, "host");
    }
    Ok(())
}

fn assert_matrix_persistence_and_host_allowlist(
    session: &mut StudioSession,
    vbufs: &VirtualBufferMap,
) {
    assert!(session.apply_command(
        StudioCommand::SetTheme {
            slug: "tailwind".to_string()
        },
        vbufs
    ));
    assert_eq!(session.snapshot().workbench.mode, "matrix");
    assert!(session.apply_command(
        StudioCommand::MutateField {
            path: "label".to_string(),
            kind: "string".to_string(),
            value: "Save".to_string(),
        },
        vbufs
    ));
    assert_eq!(session.snapshot().workbench.mode, "matrix");
    assert!(session.apply_command(StudioCommand::ResetState, vbufs));
    assert_eq!(session.snapshot().workbench.mode, "matrix");
    assert!(!session.apply_command(
        StudioCommand::SetHostPreview {
            file: Some("C:\\Windows\\win.ini".to_string())
        },
        vbufs,
    ));
    assert_eq!(session.snapshot().workbench.mode, "matrix");
}
