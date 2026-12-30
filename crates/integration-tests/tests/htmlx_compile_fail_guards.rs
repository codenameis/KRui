#![cfg(test)]
//! Compile-time guardrail verification for `.htmlx` + `#[derive(Widget)]` / `#[derive(View)]`.
//!
//! Spawns `cargo check` on minimal RAII temp crates sharing the workspace target directory so
//! every negative invariant from Section 7.4 is proven to fail compilation with the expected error.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempCrate {
    dir: PathBuf,
}

impl TempCrate {
    fn new(name: &str, files: &[(&str, &str)], use_desktop: bool) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("krui_htmlx_cf_{name}_{}_{seq}", std::process::id()));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).expect("create temp crate dir");

        let ws_root = krui_integration_tests::workspace_root();
        let ws_root_str = ws_root.to_string_lossy().replace('\\', "/");
        let ui_path = ws_root.join("crates/ui");
        let ui_path_str = ui_path.to_string_lossy().replace('\\', "/");
        let krui_dep = if use_desktop {
            format!(
                "krui = {{ path = \"{ws_root_str}\", default-features = false, features = [\"desktop\"] }}\n"
            )
        } else {
            String::new()
        };
        let manifest = format!(
            "[package]\nname = \"cf-{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nui = {{ path = \"{ui_path_str}\", default-features = false }}\n{krui_dep}"
        );
        fs::write(dir.join("Cargo.toml"), manifest).expect("write temp Cargo.toml");
        let lock_src = ws_root.join("Cargo.lock");
        if lock_src.is_file() {
            drop(fs::copy(&lock_src, dir.join("Cargo.lock")));
        }
        for (rel, content) in files {
            let full = dir.join(rel);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).expect("create temp parent dir");
            }
            fs::write(full, content).expect("write temp fixture file");
        }
        Self { dir }
    }
}

impl Drop for TempCrate {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.dir));
    }
}

fn assert_case(name: &str, files: &[(&str, &str)], use_desktop: bool, expected: &[&str]) {
    let crate_dir = TempCrate::new(name, files, use_desktop);
    let target_dir = krui_integration_tests::workspace_root().join("target");
    let output = Command::new("cargo")
        .args([
            "check",
            "--offline",
            "--manifest-path",
            &crate_dir.dir.join("Cargo.toml").to_string_lossy(),
            "--target-dir",
            &target_dir.to_string_lossy(),
        ])
        .output()
        .expect("spawn cargo check");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "expected compile failure in {:?}, but cargo check succeeded!\nstderr:\n{stderr}",
        crate_dir.dir
    );
    for needle in expected {
        assert!(
            stderr.contains(needle),
            "expected diagnostic containing `{needle}` in {:?}\nactual stderr:\n{stderr}",
            crate_dir.dir
        );
    }
    let _ = Path::new(&crate_dir.dir);
}

#[test]
fn rejects_htmlx_root_violations() {
    assert_case(
        "multi_root",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::Widget;\n#[derive(Widget)]\npub struct Bad {}",
            ),
            ("src/bad.htmlx", "<div></div><span></span>"),
        ],
        false,
        &["exactly one top-level"],
    );
    assert_case(
        "template_root",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::Widget;\n#[derive(Widget)]\npub struct Bad {}",
            ),
            (
                "src/bad.htmlx",
                "<template if=\"true\"><div></div></template>",
            ),
        ],
        false,
        &["`<template>` cannot be the top-level root"],
    );
    assert_case(
        "fake_wrapper",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::Widget;\n#[derive(Widget)]\npub struct Bad {}",
            ),
            ("src/bad.htmlx", "<ui-control><div></div></ui-control>"),
        ],
        false,
        &["fake wrapper tag `<ui-control>` is forbidden"],
    );
}

#[test]
fn rejects_legacy_markup_violations() {
    assert_case(
        "style_tag",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::Widget;\n#[derive(Widget)]\npub struct Bad {}",
            ),
            ("src/bad.htmlx", "<div><style>.a{}</style></div>"),
        ],
        false,
        &["`<style>` tags are forbidden"],
    );
    assert_case(
        "legacy_layout_attr",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::Widget;\n#[derive(Widget)]\npub struct Bad {}",
            ),
            ("src/bad.htmlx", "<div gap=\"8\"></div>"),
        ],
        false,
        &["legacy layout attribute `gap` is forbidden"],
    );
    assert_case(
        "each_missing_key",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::Widget;\n#[derive(Widget)]\npub struct Bad { items: Vec<u64> }",
            ),
            (
                "src/bad.htmlx",
                "<ul><template each=\"x in items\"><li>{{ x }}</li></template></ul>",
            ),
        ],
        false,
        &["requires a `key=\"...\"` attribute"],
    );
}

#[test]
fn rejects_binding_typos_and_type_mismatches() {
    assert_case(
        "unknown_field",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::Widget;\n#[derive(Widget)]\npub struct Bad { title: String }",
            ),
            ("src/bad.htmlx", "<div>{{ titel }}</div>"),
        ],
        false,
        &["unknown field or loop variable `titel`"],
    );
    assert_case(
        "prop_typo",
        &[
            ("src/lib.rs", "pub mod child;\npub mod parent;"),
            (
                "src/child.rs",
                "use ui::{Prop, Widget};\n#[derive(Widget)]\npub struct ChildItem { title: Prop<String> }",
            ),
            ("src/child.htmlx", "<span>{{ title }}</span>"),
            (
                "src/parent.rs",
                "use crate::child::ChildItem;\nuse ui::View;\n#[derive(View)]\npub struct Parent { label: String }",
            ),
            (
                "src/parent.htmlx",
                "<div><child-item :titel=\"label\" /></div>",
            ),
        ],
        false,
        &["__ui_set_prop_titel"],
    );
    assert_case(
        "prop_type_mismatch",
        &[
            ("src/lib.rs", "pub mod child;\npub mod parent;"),
            (
                "src/child.rs",
                "use ui::{Prop, Widget};\n#[derive(Widget)]\npub struct ChildItem { id: Prop<u64> }",
            ),
            ("src/child.htmlx", "<span>{{ id }}</span>"),
            (
                "src/parent.rs",
                "use crate::child::ChildItem;\nuse ui::View;\n#[derive(View)]\npub struct Parent { bad_id: String }",
            ),
            (
                "src/parent.htmlx",
                "<div><child-item :id=\"bad_id\" /></div>",
            ),
        ],
        false,
        &["E0308"],
    );
    assert_case(
        "emit_typo",
        &[
            ("src/lib.rs", "pub mod child;\npub mod parent;"),
            (
                "src/child.rs",
                "use ui::{Emit, Widget};\n#[derive(Widget)]\npub struct ChildItem { select: Emit<u64> }",
            ),
            ("src/child.htmlx", "<button></button>"),
            (
                "src/parent.rs",
                "use crate::child::ChildItem;\nuse ui::View;\n#[derive(View)]\npub struct Parent {}\nimpl Parent { fn on_sel(&mut self, _v: u64) {} }",
            ),
            (
                "src/parent.htmlx",
                "<div><child-item @selct=\"on_sel($value)\" /></div>",
            ),
        ],
        false,
        &["__ui_drain_emit_selct"],
    );
    assert_case(
        "emit_type_mismatch",
        &[
            ("src/lib.rs", "pub mod child;\npub mod parent;"),
            (
                "src/child.rs",
                "use ui::{Emit, Widget};\n#[derive(Widget)]\npub struct ChildItem { select: Emit<String> }",
            ),
            ("src/child.htmlx", "<button></button>"),
            (
                "src/parent.rs",
                "use crate::child::ChildItem;\nuse ui::View;\n#[derive(View)]\npub struct Parent {}\nimpl Parent { fn on_sel(&mut self, _v: u64) {} }",
            ),
            (
                "src/parent.htmlx",
                "<div><child-item @select=\"on_sel($value)\" /></div>",
            ),
        ],
        false,
        &["E0308"],
    );
}

#[test]
fn rejects_widget_view_boundary_violations() {
    assert_case(
        "widget_with_use",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::{Use, Widget};\npub trait Svc {}\n#[derive(Widget)]\npub struct Bad { svc: Use<dyn Svc> }",
            ),
            ("src/bad.htmlx", "<div></div>"),
        ],
        false,
        &["cannot declare `Use<S>` service fields"],
    );
    assert_case(
        "widget_with_view_child",
        &[
            ("src/lib.rs", "pub mod inner_view;\npub mod bad_widget;"),
            (
                "src/inner_view.rs",
                "use ui::View;\n#[derive(View)]\npub struct InnerView {}",
            ),
            ("src/inner_view.htmlx", "<div></div>"),
            (
                "src/bad_widget.rs",
                "use crate::inner_view::InnerView;\nuse ui::Widget;\n#[derive(Widget)]\npub struct BadWidget {}",
            ),
            ("src/bad_widget.htmlx", "<div><inner-view /></div>"),
        ],
        false,
        &["WidgetNode"],
    );
    assert_case(
        "launch_widget_root",
        &[
            (
                "src/main.rs",
                "mod chip;\nfn main() { let ctx = (); ::krui::launch::<chip::Chip, _>(ctx); }",
            ),
            (
                "src/chip.rs",
                "use ui::Widget;\n#[derive(Widget)]\npub struct Chip {}",
            ),
            ("src/chip.htmlx", "<button></button>"),
        ],
        true,
        &["ViewRoot"],
    );
    assert_case(
        "missing_nested_provide",
        &[
            (
                "src/main.rs",
                "mod child_view;\nmod parent_view;\nstruct EmptyApp;\nfn main() { let app = EmptyApp; ::krui::launch::<parent_view::ParentView, _>(app); }",
            ),
            (
                "src/child_view.rs",
                "use ui::{Use, View};\npub trait SubSvc: Send + Sync {}\n#[derive(View)]\npub struct ChildView { svc: Use<dyn SubSvc> }",
            ),
            ("src/child_view.htmlx", "<section></section>"),
            (
                "src/parent_view.rs",
                "use crate::child_view::ChildView;\nuse ui::View;\n#[derive(View)]\npub struct ParentView {}",
            ),
            ("src/parent_view.htmlx", "<main><child-view /></main>"),
        ],
        true,
        &["Provide<(dyn SubSvc + 'static)>"],
    );
}

#[test]
fn rejects_component_file_layout_violations() {
    assert_case(
        "mod_rs_forbidden",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad/mod.rs",
                "use ui::Widget;\n#[derive(Widget)]\npub struct Bad {}",
            ),
            ("src/bad/mod.htmlx", "<div></div>"),
        ],
        false,
        &["forbidden inside `mod.rs`"],
    );
    assert_case(
        "two_components_one_file",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::Widget;\n#[derive(Widget)]\npub struct WidgetOne {}\n#[derive(Widget)]\npub struct WidgetTwo {}",
            ),
            ("src/bad.htmlx", "<div></div>"),
        ],
        false,
        &["UI_SINGLE_COMPONENT_PER_FILE_GUARD"],
    );
    assert_case(
        "duplicate_event_binding",
        &[
            ("src/lib.rs", "pub mod dup_btn;"),
            (
                "src/dup_btn.rs",
                "use ui::Widget;\n#[derive(Widget)]\npub struct DupBtn {}\nimpl DupBtn { fn on_a(&mut self) {} fn on_b(&mut self) {} }",
            ),
            (
                "src/dup_btn.htmlx",
                "<button @click=\"on_a\" @click=\"on_b\"></button>",
            ),
        ],
        false,
        &["duplicate event binding"],
    );
    assert_case(
        "missing_htmlx_no_krui_fallback",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::Widget;\n#[derive(Widget)]\npub struct Bad {}",
            ),
            ("src/bad.krui", "<div></div>"),
        ],
        false,
        &[
            "missing required sibling template",
            ".krui` fallback is forbidden",
        ],
    );
}
