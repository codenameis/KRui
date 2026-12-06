#![forbid(unsafe_code)]

use krui_compiler::{
    compile_krui_source_from_path, compile_krui_source_with_virtual_buffers, CompiledNodeKind,
    VirtualBufferMap,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

struct TempWorkspace {
    root: PathBuf,
}

impl TempWorkspace {
    fn new(label: &str) -> Self {
        let seq = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "krui_pkg_kit_test_{}_{}_{}",
            label,
            std::process::id(),
            seq
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create temp workspace");
        Self { root }
    }

    fn write(&self, rel: &str, content: &str) -> PathBuf {
        let full = self.root.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create parent dir");
        }
        std::fs::write(&full, content).expect("write test fixture");
        full
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn setup_two_pack_kit_workspace(ws: &TempWorkspace) -> PathBuf {
    ws.write(
        "my-kit/Cargo.toml",
        r#"[package]
name = "my-kit"
version = "0.1.0"
edition = "2021"
"#,
    );
    ws.write(
        "my-kit/components/shared_base.css",
        ".shared-btn { padding-left: 12px; background-color: #112233; }\n",
    );
    ws.write(
        "my-kit/components/actions.krui",
        r#"<link rel="stylesheet" href="shared_base.css" />
<style>.kit-action-only { color: #aa0000; }</style>
<component name="KitBtn"><button class="shared-btn kit-action-only"><slot/></button></component>
"#,
    );
    ws.write(
        "my-kit/components/dialogs.krui",
        r#"<link rel="stylesheet" href="shared_base.css" />
<style>.kit-dialog-card { padding-top: 16px; }</style>
<component name="KitDialog"><div class="kit-dialog-card"><button class="shared-btn">OK</button></div></component>
"#,
    );
    ws.write(
        "my-kit/kit.krui",
        r#"<link rel="krui-kit" href="components/actions.krui" />
<link rel="krui-kit" href="components/dialogs.krui" />
"#,
    );
    ws.write(
        "my-kit/themes/custom.css",
        ".shared-btn { background-color: #445566; }\n",
    );
    ws.write(
        "app/Cargo.toml",
        r#"[package]
name = "sample-app"
version = "0.1.0"
edition = "2021"

[dependencies]
my-kit = { path = "../my-kit" }
"#,
    );
    ws.write("app/views/app.krui", "<div>placeholder</div>")
}

#[test]
fn pkg_uri_rejects_traversal_malformed_and_unknown_crates() {
    let ws = TempWorkspace::new("security");
    let app_krui = setup_two_pack_kit_workspace(&ws);

    for bad_href in [
        "pkg://my-kit/../app/Cargo.toml",
        "pkg://my-kit/./kit.krui",
        "pkg://bad.crate/kit.krui",
        "pkg://my-kit//abs.css",
        "pkg:///missing.css",
        "pkg://my-kit/",
        "pkg://does-not-exist-crate/kit.krui",
    ] {
        let src = format!(r#"<link rel="stylesheet" href="{bad_href}" /><div>x</div>"#);
        let err = compile_krui_source_from_path(&app_krui, &src)
            .expect_err(&format!("expected CompileError for `{bad_href}`"));
        assert!(!err.message.is_empty());
    }
}

#[test]
fn pkg_kit_loads_on_demand_deduplicates_shared_css_and_preserves_cascade() {
    let ws = TempWorkspace::new("lazy_cascade");
    let app_krui = setup_two_pack_kit_workspace(&ws);
    let src = r#"
<link rel="krui-kit" href="pkg://my_kit/kit.krui" />
<link rel="stylesheet" href="pkg://my-kit/themes/custom.css" />
<KitDialog />
"#;
    let doc = compile_krui_source_from_path(&app_krui, src).expect("compile with pkg://my_kit");
    let joined = doc.stylesheets.join("\n---\n");

    assert!(
        joined.contains(".kit-dialog-card"),
        "activated dialogs pack `<style>` must be included: {joined}"
    );
    assert!(
        !joined.contains(".kit-action-only"),
        "unused actions pack `<style>` must NOT be included: {joined}"
    );
    assert_eq!(
        joined.matches(".shared-btn { padding-left: 12px;").count(),
        1,
        "shared pack stylesheet must be deduplicated once"
    );
    let comp_pos = joined
        .find(".shared-btn { padding-left: 12px;")
        .expect("shared base css present");
    let layer_pos = joined
        .find("@layer components")
        .expect("pack css wrapped in @layer components");
    let theme_pos = joined
        .find(".shared-btn { background-color: #445566; }")
        .expect("theme author css present");
    assert!(
        layer_pos <= comp_pos && comp_pos < theme_pos,
        "component sheets must precede author theme sheets for cascade"
    );

    assert!(doc
        .external_component_paths
        .iter()
        .any(|p| p.ends_with(Path::new("kit.krui"))));
    assert!(doc
        .external_component_paths
        .iter()
        .any(|p| p.ends_with(Path::new("dialogs.krui"))));
    assert!(!doc
        .external_component_paths
        .iter()
        .any(|p| p.ends_with(Path::new("actions.krui"))));
}

#[test]
fn kit_component_override_precedence_works() {
    let ws = TempWorkspace::new("override");
    let app_krui = setup_two_pack_kit_workspace(&ws);

    ws.write(
        "kit2/Cargo.toml",
        "[package]\nname = \"kit2\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    ws.write(
        "kit2/kit.krui",
        r#"<component name="KitBtn"><span id="from-kit2"><slot/></span></component>"#,
    );
    ws.write(
        "app/Cargo.toml",
        r#"[package]
name = "sample-app"
version = "0.1.0"
edition = "2021"

[dependencies]
my-kit = { path = "../my-kit" }
kit2 = { path = "../kit2" }
"#,
    );

    let src_later = r#"
<link rel="krui-kit" href="pkg://my-kit/kit.krui" />
<link rel="krui-kit" href="pkg://kit2/kit.krui" />
<KitBtn>Go</KitBtn>
"#;
    let doc_later =
        compile_krui_source_from_path(&app_krui, src_later).expect("later kit override");
    assert_eq!(doc_later.roots[0].id.as_deref(), Some("from-kit2"));

    ws.write(
        "app/views/components/KitBtn.krui",
        r#"<p id="from-local"><slot/></p>"#,
    );
    let doc_local = compile_krui_source_from_path(&app_krui, src_later).expect("local override");
    assert_eq!(doc_local.roots[0].id.as_deref(), Some("from-local"));

    let src_inline = r#"
<link rel="krui-kit" href="pkg://my-kit/kit.krui" />
<component name="KitBtn"><section id="from-inline"><slot/></section></component>
<KitBtn>Go</KitBtn>
"#;
    let doc_inline =
        compile_krui_source_from_path(&app_krui, src_inline).expect("inline template override");
    assert_eq!(doc_inline.roots[0].id.as_deref(), Some("from-inline"));
}

#[test]
fn kit_virtual_buffers_and_cycle_rejection_work() {
    let ws = TempWorkspace::new("vbuf_cycle");
    let app_krui = setup_two_pack_kit_workspace(&ws);

    let dialogs_path =
        std::fs::canonicalize(ws.root.join("my-kit/components/dialogs.krui")).expect("canon dlgs");
    let theme_path =
        std::fs::canonicalize(ws.root.join("my-kit/themes/custom.css")).expect("canon theme");
    let mut vbufs = VirtualBufferMap::new();
    vbufs.insert(
        dialogs_path,
        r#"<component name="KitDialog"><article id="from-vbuf-dlg"></article></component>"#
            .to_string(),
    );
    vbufs.insert(theme_path, ".shared-btn { color: #abcdef; }\n".to_string());
    let src_vbuf = r#"
<link rel="krui-kit" href="pkg://my-kit/kit.krui" />
<link rel="stylesheet" href="pkg://my-kit/themes/custom.css" />
<KitDialog />
"#;
    let doc_vbuf = compile_krui_source_with_virtual_buffers(&app_krui, Some(src_vbuf), &vbufs)
        .expect("virtual buffer pkg:// compilation");
    assert_eq!(doc_vbuf.roots[0].id.as_deref(), Some("from-vbuf-dlg"));
    assert!(matches!(doc_vbuf.roots[0].kind, CompiledNodeKind::Element));
    assert!(doc_vbuf.stylesheets.join("\n").contains("#abcdef"));

    ws.write(
        "my-kit/cycle_a.krui",
        r#"<link rel="krui-kit" href="cycle_b.krui" />"#,
    );
    ws.write(
        "my-kit/cycle_b.krui",
        r#"<link rel="krui-kit" href="cycle_a.krui" />"#,
    );
    let cycle_src = r#"<link rel="krui-kit" href="pkg://my-kit/cycle_a.krui" /><div>x</div>"#;
    assert!(compile_krui_source_from_path(&app_krui, cycle_src).is_err());
}

#[test]
fn kit_blocks_relative_parent_escapes_top_level_markup_and_supports_pkg_font_urls() {
    let ws = TempWorkspace::new("kit_containment_and_font");
    let app_krui = setup_two_pack_kit_workspace(&ws);
    ws.write("outside.css", ".leaked { color: #ff0000; }\n");
    ws.write(
        "outside_kit.krui",
        r#"<component name="Leaked"><div/></component>"#,
    );
    ws.write("my-kit/assets/demo.ttf", "DUMMY_FONT_BYTES");

    ws.write(
        "my-kit/escape_subkit.krui",
        r#"<link rel="krui-kit" href="../outside_kit.krui" /><component name="Ok"><div/></component>"#,
    );
    let esc_kit_src = r#"<link rel="krui-kit" href="pkg://my-kit/escape_subkit.krui" /><Ok/>"#;
    let esc_kit_err = compile_krui_source_from_path(&app_krui, esc_kit_src)
        .expect_err("relative krui-kit link escaping crate root must be rejected");
    assert!(
        esc_kit_err.message.contains("escaped crate root"),
        "unexpected kit escape error: {}",
        esc_kit_err.message
    );

    ws.write(
        "my-kit/escape_css.krui",
        r#"<link rel="stylesheet" href="../outside.css" /><component name="BadCss"><div/></component>"#,
    );
    let esc_css_src = r#"<link rel="krui-kit" href="pkg://my-kit/escape_css.krui" /><BadCss/>"#;
    let esc_css_err = compile_krui_source_from_path(&app_krui, esc_css_src)
        .expect_err("relative stylesheet escaping kit crate root must be rejected");
    assert!(
        esc_css_err.message.contains("escaped crate root"),
        "unexpected css escape error: {}",
        esc_css_err.message
    );

    ws.write(
        "my-kit/bad_root_markup.krui",
        "<component name=\"OnlyTpl\"><div/></component>\n<div id=\"stray-root\">bad</div>\n",
    );
    let stray_src = r#"<link rel="krui-kit" href="pkg://my-kit/bad_root_markup.krui" /><OnlyTpl/>"#;
    assert!(
        compile_krui_source_from_path(&app_krui, stray_src).is_err(),
        "kit with stray top-level markup outside <component> must fail"
    );

    let font_src = r#"
<style>
@font-face {
    font-family: "KitFont";
    src: url("pkg://my-kit/assets/demo.ttf") format("truetype");
}
.txt { font-family: "KitFont"; }
</style>
<div class="txt">hello</div>
"#;
    let font_doc =
        compile_krui_source_from_path(&app_krui, font_src).expect("pkg:// font url compiles");
    assert_eq!(font_doc.embedded_font_files.len(), 1);
    assert!(font_doc
        .stylesheets
        .join("\n")
        .contains("url(\"krui://inline/"));
}
