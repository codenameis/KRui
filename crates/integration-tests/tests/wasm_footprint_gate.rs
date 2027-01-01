#![cfg(test)]
#![forbid(unsafe_code)]
//! WASM dependency footprint gate (ADR-0002): ensures `wasm32` DOM targets never pull in
//! native engine, layout, text-shaping, or GPU crates, and `ui-macros` stays free of `taffy`/`slotmap`.

use std::collections::BTreeSet;
use std::process::Command;

const WASM_FORBIDDEN_CRATES: &[&str] = &[
    "wgpu",
    "taffy",
    "cosmic-text",
    "tiny-skia",
    "krui-core",
    "krui-css-engine",
    "krui-assets",
    "krui-host-api",
    "krui-scene",
    "krui-a11y",
    "krui-htmlx-parser",
    "krui-winit",
    "krui-native",
    "krui-preview",
    "krui-cli",
    "tokio",
    "ureq",
    "krui-text",
    "krui-renderer",
    "krui-ui-reactive",
    "krui-signals",
];

const UI_MACROS_FORBIDDEN_CRATES: &[&str] = &["taffy", "slotmap"];

fn parse_cargo_tree_crates(stdout: &str) -> BTreeSet<String> {
    stdout
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|tok| !tok.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn find_forbidden(present: &BTreeSet<String>, forbidden: &[&str]) -> Vec<String> {
    forbidden
        .iter()
        .filter(|&&name| present.contains(name))
        .map(|&name| name.to_owned())
        .collect()
}

fn run_cargo_tree(args: &[&str]) -> BTreeSet<String> {
    let root = krui_integration_tests::workspace_root();
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .arg("tree")
        .args(args)
        .current_dir(root)
        .output()
        .expect("run cargo tree");
    assert!(
        output.status.success(),
        "cargo tree {:?} failed ({}):\n{}",
        args,
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("utf-8 cargo tree output");
    parse_cargo_tree_crates(&stdout)
}

#[test]
fn wasm_targets_exclude_native_engine_and_gpu_crates() {
    let cases: &[(&str, &[&str])] = &[
        (
            "krui --features web",
            &[
                "--target",
                "wasm32-unknown-unknown",
                "-p",
                "krui",
                "--no-default-features",
                "--features",
                "web",
                "-e",
                "normal,no-proc-macro",
                "--prefix",
                "none",
            ],
        ),
        (
            "krui-showcase --features web-dom",
            &[
                "--target",
                "wasm32-unknown-unknown",
                "-p",
                "krui-showcase",
                "--no-default-features",
                "--features",
                "web-dom",
                "-e",
                "normal,no-proc-macro",
                "--prefix",
                "none",
            ],
        ),
    ];
    for (label, args) in cases {
        let present = run_cargo_tree(args);
        assert!(
            !present.is_empty(),
            "expected non-empty dependency graph for {label}"
        );
        let hits = find_forbidden(&present, WASM_FORBIDDEN_CRATES);
        assert!(
            hits.is_empty(),
            "wasm target `{label}` pulled forbidden native/GPU crates: {hits:?}"
        );
    }
}

#[test]
fn ui_macros_excludes_taffy_and_slotmap() {
    let present = run_cargo_tree(&["-p", "ui-macros", "-e", "normal", "--prefix", "none"]);
    assert!(
        !present.is_empty(),
        "expected non-empty dependency graph for ui-macros"
    );
    let hits = find_forbidden(&present, UI_MACROS_FORBIDDEN_CRATES);
    assert!(
        hits.is_empty(),
        "ui-macros pulled forbidden layout crates: {hits:?}"
    );
}

#[test]
fn cargo_tree_parser_detects_forbidden_crates_on_synthetic_output() {
    let sample = "\
krui v0.1.0 (C:/repo)
krui-web v0.1.0 (C:/repo/crates/web-dom)
taffy v0.15.0 (*)
wgpu v31.0.0
";
    let parsed = parse_cargo_tree_crates(sample);
    assert_eq!(parsed.len(), 4);
    assert!(parsed.contains("krui-web"));
    assert_eq!(
        find_forbidden(&parsed, WASM_FORBIDDEN_CRATES),
        vec!["wgpu".to_string(), "taffy".to_string()]
    );
    assert_eq!(
        find_forbidden(&parsed, UI_MACROS_FORBIDDEN_CRATES),
        vec!["taffy".to_string()]
    );
}
