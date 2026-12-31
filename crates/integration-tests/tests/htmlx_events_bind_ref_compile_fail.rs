#![cfg(test)]
//! Compile-time guardrail verification for extended DOM events (U3), `bind:*` (U4), and `ref` (U5).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempCrate {
    dir: PathBuf,
}

impl TempCrate {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "krui_htmlx_ebr_cf_{name}_{}_{seq}",
            std::process::id()
        ));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).expect("create temp crate dir");

        let ws_root = krui_integration_tests::workspace_root();
        let ws_root_str = ws_root.to_string_lossy().replace('\\', "/");
        let ui_path_str = ws_root
            .join("crates/ui")
            .to_string_lossy()
            .replace('\\', "/");
        let manifest = format!(
            "[package]\nname = \"ebr-cf-{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nui = {{ path = \"{ui_path_str}\", default-features = false }}\nkrui = {{ path = \"{ws_root_str}\", default-features = false }}\n"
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

fn assert_case(name: &str, files: &[(&str, &str)], expected: &[&str]) {
    let crate_dir = TempCrate::new(name, files);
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
fn rejects_invalid_event_payloads_and_modifiers() {
    assert_case(
        "event_wrong_payload_type",
        &[
            ("src/lib.rs", "pub mod pad;"),
            (
                "src/pad.rs",
                "use krui::WheelEvent;\nuse ui::View;\n#[derive(View)]\npub struct Pad {}\nimpl Pad { fn on_wheel(&mut self, _e: WheelEvent) {} }",
            ),
            (
                "src/pad.htmlx",
                "<div @pointermove=\"on_wheel($event)\"></div>",
            ),
        ],
        &["E0308"],
    );
    assert_case(
        "event_dollar_event_on_click",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::View;\n#[derive(View)]\npub struct Bad {}\nimpl Bad { fn on_c(&mut self, _e: u32) {} }",
            ),
            ("src/bad.htmlx", "<button @click=\"on_c($event)\"></button>"),
        ],
        &["does not provide a payload"],
    );
    assert_case(
        "event_dollar_value_on_pointer",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::View;\n#[derive(View)]\npub struct Bad {}\nimpl Bad { fn on_p(&mut self, _v: String) {} }",
            ),
            ("src/bad.htmlx", "<div @pointerdown=\"on_p($value)\"></div>"),
        ],
        &["provides typed `$event`, not `$value`"],
    );
    assert_case(
        "event_dollar_event_on_custom_emit",
        &[
            ("src/lib.rs", "pub mod my_chip;\npub mod bad;"),
            (
                "src/my_chip.rs",
                "use ui::{Emit, Widget};\n#[derive(Widget)]\npub struct MyChip { picked: Emit<u64> }",
            ),
            ("src/my_chip.htmlx", "<button></button>"),
            (
                "src/bad.rs",
                "use crate::my_chip::MyChip;\nuse ui::View;\n#[derive(View)]\npub struct Bad {}\nimpl Bad { fn on_p(&mut self, _v: u64) {} }",
            ),
            (
                "src/bad.htmlx",
                "<div><my-chip @picked=\"on_p($event)\" /></div>",
            ),
        ],
        &["uses `$value`, not `$event`"],
    );
    assert_case(
        "event_prevent_on_click_rejected",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::View;\n#[derive(View)]\npub struct Bad {}\nimpl Bad { fn on_c(&mut self) {} }",
            ),
            ("src/bad.htmlx", "<button @click.prevent=\"on_c\"></button>"),
        ],
        &["`.prevent` modifier is not supported on `@click`"],
    );
}

#[test]
fn rejects_two_way_bind_violations() {
    assert_case(
        "bind_value_non_string",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::View;\n#[derive(View)]\npub struct Bad { count: i32 }",
            ),
            ("src/bad.htmlx", "<input bind:value=\"count\" />"),
        ],
        &["BindValueField"],
    );
    assert_case(
        "bind_checked_non_bool",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::View;\n#[derive(View)]\npub struct Bad { label: String }",
            ),
            (
                "src/bad.htmlx",
                "<input type=\"checkbox\" bind:checked=\"label\" />",
            ),
        ],
        &["BindCheckedField"],
    );
    assert_case(
        "bind_on_prop_rejected",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::{Prop, Widget};\n#[derive(Widget)]\npub struct Bad { name: Prop<String> }",
            ),
            ("src/bad.htmlx", "<input bind:value=\"name\" />"),
        ],
        &["must be a local field, not `Prop`"],
    );
    assert_case(
        "bind_on_custom_component_rejected",
        &[
            ("src/lib.rs", "pub mod child_box;\npub mod bad;"),
            (
                "src/child_box.rs",
                "use ui::Widget;\n#[derive(Widget)]\npub struct ChildBox {}",
            ),
            ("src/child_box.htmlx", "<div></div>"),
            (
                "src/bad.rs",
                "use crate::child_box::ChildBox;\nuse ui::View;\n#[derive(View)]\npub struct Bad { name: String }",
            ),
            (
                "src/bad.htmlx",
                "<div><child-box bind:value=\"name\" /></div>",
            ),
        ],
        &["only supported on native HTML form elements"],
    );
    assert_case(
        "bind_conflict_with_input_rejected",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::View;\n#[derive(View)]\npub struct Bad { name: String }\nimpl Bad { fn on_in(&mut self, _v: String) {} }",
            ),
            (
                "src/bad.htmlx",
                "<input bind:value=\"name\" @input=\"on_in($value)\" />",
            ),
        ],
        &["conflicts with `:value` or `@input`"],
    );
    assert_case(
        "bind_checked_radio_rejected",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::View;\n#[derive(View)]\npub struct Bad { chosen: bool }",
            ),
            (
                "src/bad.htmlx",
                "<input type=\"radio\" bind:checked=\"chosen\" />",
            ),
        ],
        &["requires an explicit static `<input type=\"checkbox\">`"],
    );
    assert_case(
        "bind_checked_untyped_rejected",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::View;\n#[derive(View)]\npub struct Bad { chosen: bool }",
            ),
            ("src/bad.htmlx", "<input bind:checked=\"chosen\" />"),
        ],
        &["requires an explicit static `<input type=\"checkbox\">`"],
    );
}

#[test]
fn rejects_node_ref_violations() {
    assert_case(
        "ref_missing_field",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::View;\n#[derive(View)]\npub struct Bad {}",
            ),
            ("src/bad.htmlx", "<input ref=\"email\" />"),
        ],
        &["unknown field `email` in `ref=\"email\"`"],
    );
    assert_case(
        "ref_non_noderef_field",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::View;\n#[derive(View)]\npub struct Bad { email: String }",
            ),
            ("src/bad.htmlx", "<input ref=\"email\" />"),
        ],
        &["requires `email` to have type `NodeRef`"],
    );
    assert_case(
        "ref_on_custom_component",
        &[
            ("src/lib.rs", "pub mod child_box;\npub mod bad;"),
            (
                "src/child_box.rs",
                "use ui::Widget;\n#[derive(Widget)]\npub struct ChildBox {}",
            ),
            ("src/child_box.htmlx", "<div></div>"),
            (
                "src/bad.rs",
                "use crate::child_box::ChildBox;\nuse ui::{NodeRef, View};\n#[derive(View)]\npub struct Bad { box_ref: NodeRef }",
            ),
            ("src/bad.htmlx", "<div><child-box ref=\"box_ref\" /></div>"),
        ],
        &["unsupported on custom component tags"],
    );
    assert_case(
        "ref_inside_each",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::{NodeRef, View};\n#[derive(View)]\npub struct Bad { items: Vec<u32>, row: NodeRef }",
            ),
            (
                "src/bad.htmlx",
                "<div><template each=\"item in items\" key=\"item\"><span ref=\"row\"></span></template></div>",
            ),
        ],
        &["cannot appear inside `<template each>`"],
    );
    assert_case(
        "ref_duplicate_name",
        &[
            ("src/lib.rs", "pub mod bad;"),
            (
                "src/bad.rs",
                "use ui::{NodeRef, View};\n#[derive(View)]\npub struct Bad { email: NodeRef }",
            ),
            (
                "src/bad.htmlx",
                "<div><input ref=\"email\" /><input ref=\"email\" /></div>",
            ),
        ],
        &["duplicate `ref=\"email\"`"],
    );
}
