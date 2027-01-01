#![cfg(test)]
#![forbid(unsafe_code)]
//! CI architecture gate enforcing §4 internal dependency allowlist, crate/module DAG acyclicity,
//! and Sans-IO engine purity via `cargo metadata --no-deps` and `syn` AST inspection.

mod architecture_dependency_gate {
    pub mod ast_scan;
    pub mod metadata_graph;
}

use architecture_dependency_gate::ast_scan::{
    collect_rs_files, find_all_nested_sibling_sccs, scan_env_only_file, scan_module_deps,
    scan_sans_io_file, verify_text_font_loader_gating,
};
use architecture_dependency_gate::metadata_graph::{
    filter_out_proc_macro_edges, find_sccs, find_transitive_path, parse_internal_deps,
    parse_proc_macro_crates, parse_publish_flags,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::process::Command;

const VERIFY_TOOL_DEPS: &[&str] = &[
    "krui",
    "ui",
    "krui-native",
    "krui-host-api",
    "krui-core",
    "krui-scene",
    "krui-css-engine",
    "krui-text",
    "krui-a11y",
    "krui-renderer",
    "krui-web",
    "krui-charts",
    "krui-controls",
    "krui-assets",
    "krui-winit",
    "krui-ui-reactive",
    "krui-ui-types",
    "krui-signals",
    "krui-style",
];

const SHELL_DEPS: &[&str] = &[
    "krui-host-api",
    "krui-scene",
    "krui-a11y",
    "krui-renderer",
    "krui-ui-types",
    "krui-style",
];

struct AllowedCrateEntry {
    name: &'static str,
    reason: &'static str,
    deps: &'static [&'static str],
}

const fn entry(
    name: &'static str,
    reason: &'static str,
    deps: &'static [&'static str],
) -> AllowedCrateEntry {
    AllowedCrateEntry { name, reason, deps }
}

const ALLOWED_INTERNAL_DEPS: &[AllowedCrateEntry] = &[
    entry("krui-style", "R4(dep): zero-dep pure CSS value leaf", &[]),
    entry(
        "krui-signals",
        "R4(dep): zero-dep reactive kernel leaf",
        &[],
    ),
    entry(
        "krui-ui-types",
        "R4(dep): pure host-neutral contracts without signals",
        &["krui-style"],
    ),
    entry(
        "krui-ui-reactive",
        "R4(dep): orphan-rule bridge joining ui-types and signals",
        &["krui-ui-types", "krui-signals", "krui-style"],
    ),
    entry(
        "krui-css-engine",
        "R4(opt-dep): sole CSS+Taffy owner (taffy feature-gated)",
        &["krui-style"],
    ),
    entry(
        "krui-text",
        "R4(opt-dep): cosmic-text owner isolating system-fonts OS I/O",
        &["krui-style"],
    ),
    entry(
        "krui-a11y",
        "R4(dep): neutral AccessTree shared by core and shells",
        &["krui-style"],
    ),
    entry(
        "krui-htmlx-parser",
        "R4(dep): zero-dep .htmlx AST/expr parser shared by ui-macros and krui-preview",
        &[],
    ),
    entry(
        "ui-macros",
        "R4(target): host proc-macro crate for .htmlx/css_scope",
        &["krui-css-engine", "krui-htmlx-parser"],
    ),
    entry(
        "krui-preview",
        "R4(target): standalone .htmlx live preview studio engine (dev-only)",
        &[
            "krui-htmlx-parser",
            "krui-css-engine",
            "krui-core",
            "krui-controls",
            "krui-scene",
            "krui-style",
            "krui-text",
            "krui-ui-types",
        ],
    ),
    entry(
        "krui-cli",
        "R4(target): developer CLI host (krui serve --panel) for IDE live preview",
        &[
            "krui-preview",
            "krui-core",
            "krui-renderer",
            "krui-scene",
            "krui-style",
        ],
    ),
    entry(
        "krui-scene",
        "R4(dep): pure display list decoupling renderer from host-api",
        &["krui-ui-types", "krui-style"],
    ),
    entry(
        "krui-charts",
        "R4(opt-dep): optional Sans-IO 2D/3D chart user control",
        &["ui", "krui-ui-types", "krui-signals", "krui-style"],
    ),
    entry(
        "krui-controls",
        "R4(opt-dep): reusable pure-CSS standard widgets and 3 built-in themes (Sans-IO)",
        &["ui", "krui-ui-types"],
    ),
    entry(
        "krui-web",
        "R4(target): wasm32 browser DOM + canvas island backend",
        &["krui-ui-types", "krui-style"],
    ),
    entry(
        "krui-assets",
        "R4(target): I/O asset loader adapter isolated from Sans-IO core",
        &["krui-ui-types"],
    ),
    entry(
        "ui",
        "R4(dep): backend-neutral frontend isolated from signals/core",
        &["ui-macros", "krui-ui-types"],
    ),
    entry(
        "krui-host-api",
        "R4(dep): HostedApp contract consumed by shells without core",
        &["krui-scene", "krui-a11y", "krui-ui-types", "krui-style"],
    ),
    entry(
        "krui-renderer",
        "R4(opt-dep): isolates wgpu/tiny-skia behind gpu feature",
        &["krui-scene", "krui-ui-types", "krui-style"],
    ),
    entry(
        "krui-core",
        "R4(dep): Sans-IO retained engine decoupled from shells/IO",
        &[
            "krui-host-api",
            "krui-scene",
            "krui-css-engine",
            "krui-text",
            "krui-a11y",
            "krui-ui-reactive",
            "krui-ui-types",
            "krui-signals",
            "krui-style",
        ],
    ),
    entry(
        "krui-winit",
        "R4(target): desktop winit windowing/OS shell",
        SHELL_DEPS,
    ),
    entry(
        "krui-android-ffi",
        "R4(target): Android JNI cdylib shell (sanctioned-unsafe)",
        SHELL_DEPS,
    ),
    entry(
        "krui-kms",
        "R4(target): Linux DRM/evdev kiosk shell",
        SHELL_DEPS,
    ),
    entry(
        "krui-engine-host",
        "R4(target): 3D engine in-pass HUD shell",
        SHELL_DEPS,
    ),
    entry(
        "krui-native",
        "R4(dep): sole composition root wiring ui and krui-core",
        &[
            "ui",
            "krui-core",
            "krui-host-api",
            "krui-scene",
            "krui-a11y",
            "krui-ui-types",
            "krui-style",
        ],
    ),
    entry(
        "krui-bevy",
        "R4(opt-dep): isolates optional bevy_ecs/bevy_app/viewport",
        &[
            "ui",
            "krui-host-api",
            "krui-renderer",
            "krui-signals",
            "krui-ui-types",
        ],
    ),
    entry(
        "krui",
        "R4(dep): unified SDK facade and platform launcher",
        &[
            "ui",
            "krui-signals",
            "krui-style",
            "krui-ui-reactive",
            "krui-ui-types",
            "krui-charts",
            "krui-native",
            "krui-host-api",
            "krui-scene",
            "krui-winit",
            "krui-charts",
            "krui-controls",
            "krui-assets",
            "krui-web",
        ],
    ),
    entry(
        "krui-showcase",
        "R4(target): reference desktop and wasm32 showcase app",
        &["krui", "ui"],
    ),
    entry(
        "krui-bench",
        "R4(target): isolated benchmark harness binary",
        VERIFY_TOOL_DEPS,
    ),
    entry(
        "krui-integration-tests",
        "R4(target): isolated workspace verification suite",
        VERIFY_TOOL_DEPS,
    ),
];

const FORBIDDEN_HOST_AND_RENDER_TARGETS: &[&str] = &[
    "krui-signals",
    "krui-ui-reactive",
    "krui-core",
    "ui",
    "krui-native",
    "krui-web",
];

const FORBIDDEN_UI_FRONTEND_TARGETS: &[&str] = &[
    "krui-signals",
    "krui-ui-reactive",
    "krui-core",
    "krui-winit",
];

const FORBIDDEN_TRANSITIVE_DEPS: &[(&str, &[&str])] = &[
    ("krui-ui-types", &["krui-signals"]),
    ("krui-web", &["krui-signals", "krui-ui-reactive"]),
    ("krui-winit", FORBIDDEN_HOST_AND_RENDER_TARGETS),
    ("krui-engine-host", FORBIDDEN_HOST_AND_RENDER_TARGETS),
    ("krui-kms", FORBIDDEN_HOST_AND_RENDER_TARGETS),
    ("krui-android-ffi", FORBIDDEN_HOST_AND_RENDER_TARGETS),
    ("krui-host-api", FORBIDDEN_HOST_AND_RENDER_TARGETS),
    ("krui-renderer", FORBIDDEN_HOST_AND_RENDER_TARGETS),
    ("krui-scene", FORBIDDEN_HOST_AND_RENDER_TARGETS),
    ("krui-assets", FORBIDDEN_HOST_AND_RENDER_TARGETS),
    ("ui", FORBIDDEN_UI_FRONTEND_TARGETS),
    (
        "krui-charts",
        &["krui-core", "krui-native", "krui-css-engine"],
    ),
    (
        "krui-controls",
        &[
            "krui-core",
            "krui-native",
            "krui-css-engine",
            "krui-signals",
        ],
    ),
    (
        "krui-bevy",
        &["krui-core", "krui-native", "krui-engine-host", "krui-winit"],
    ),
];

const SANS_IO_CRATES: &[&str] = &[
    "crates/core/src",
    "crates/css-engine/src",
    "crates/scene/src",
    "crates/a11y/src",
    "crates/host-api/src",
    "crates/style/src",
    "crates/signals/src",
    "crates/ui/src",
    "crates/ui-reactive/src",
    "crates/ui-types/src",
    "crates/htmlx-parser/src",
    "crates/text/src",
    "crates/charts/src",
    "crates/controls/src",
    "crates/bevy/src",
];

fn validate_allowlist_and_dag(
    graph: &BTreeMap<String, BTreeSet<String>>,
    allowlist: &[AllowedCrateEntry],
) -> Vec<String> {
    let allowed_map: BTreeMap<&str, BTreeSet<&str>> = allowlist
        .iter()
        .map(|e| (e.name, e.deps.iter().copied().collect()))
        .collect();
    let mut violations = Vec::new();
    for e in allowlist {
        if e.reason.trim().is_empty() {
            violations.push(format!(
                "R4 missing existence reason for crate `{}`",
                e.name
            ));
        }
    }
    for (pkg, deps) in graph {
        let Some(allowed) = allowed_map.get(pkg.as_str()) else {
            violations.push(format!("unlisted workspace crate `{pkg}` in §4 allowlist"));
            continue;
        };
        for dep in deps {
            if !allowed.contains(dep.as_str()) {
                violations.push(format!("forbidden internal dependency: `{pkg}` -> `{dep}`"));
            }
        }
    }
    for scc in find_sccs(graph) {
        violations.push(format!("workspace crate cycle: {}", scc.join(" <-> ")));
    }
    violations
}

fn validate_forbidden_transitive_deps(
    graph: &BTreeMap<String, BTreeSet<String>>,
    rules: &[(&str, &[&str])],
) -> Vec<String> {
    let mut violations = Vec::new();
    for &(origin, forbidden_targets) in rules {
        if !graph.contains_key(origin) {
            violations.push(format!(
                "missing workspace crate `{origin}` for transitive dependency rule"
            ));
            continue;
        }
        for &target in forbidden_targets {
            if let Some(path) = find_transitive_path(graph, origin, target) {
                violations.push(format!(
                    "forbidden transitive dependency: {}",
                    path.join(" -> ")
                ));
            }
        }
    }
    violations
}

fn run_cargo_metadata_json() -> String {
    let root = krui_integration_tests::workspace_root();
    let output = Command::new("cargo")
        .args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--manifest-path",
            &root.join("Cargo.toml").to_string_lossy(),
        ])
        .output()
        .expect("run cargo metadata");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("utf-8 cargo metadata")
}

#[test]
fn workspace_internal_dependencies_match_section4_allowlist() {
    let json = run_cargo_metadata_json();
    let graph = parse_internal_deps(&json).expect("parse cargo metadata JSON");
    assert!(
        graph.len() >= 26,
        "expected >= 26 workspace members, got {}",
        graph.len()
    );
    let violations = validate_allowlist_and_dag(&graph, ALLOWED_INTERNAL_DEPS);
    assert!(
        violations.is_empty(),
        "§4 dependency / DAG violations:\n{}",
        violations.join("\n")
    );
    let proc_macros = parse_proc_macro_crates(&json).expect("parse proc-macro crates");
    assert!(
        proc_macros.contains("ui-macros"),
        "expected ui-macros to be identified as a proc-macro crate: {proc_macros:?}"
    );
    let runtime_graph = filter_out_proc_macro_edges(&graph, &proc_macros);
    let transitive_violations =
        validate_forbidden_transitive_deps(&runtime_graph, FORBIDDEN_TRANSITIVE_DEPS);
    assert!(
        transitive_violations.is_empty(),
        "§4 forbidden transitive reachability violations:\n{}",
        transitive_violations.join("\n")
    );
}

#[test]
fn all_workspace_crates_are_unpublished() {
    let json = run_cargo_metadata_json();
    let flags = parse_publish_flags(&json).expect("parse publish flags");
    assert!(
        flags.len() >= 26,
        "expected >= 26 workspace members, got {}",
        flags.len()
    );
    let published: Vec<&str> = flags
        .iter()
        .filter(|(_, unpublished)| !**unpublished)
        .map(|(name, _)| name.as_str())
        .collect();
    assert!(
        published.is_empty(),
        "all workspace crates must set publish = false (or publish.workspace = true): {published:?}"
    );
}

#[test]
fn workspace_internal_modules_have_zero_sibling_cycles() {
    let root = krui_integration_tests::workspace_root();
    let mut violations = Vec::new();
    for entry in fs::read_dir(root.join("crates"))
        .expect("read crates dir")
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().to_string();
        if matches!(name.as_str(), "integration-tests" | "bench") {
            continue;
        }
        let src_dir = entry.path().join("src");
        if !src_dir.is_dir() {
            continue;
        }
        violations.extend(
            find_all_nested_sibling_sccs(&name, &src_dir).expect("scan nested module cycles"),
        );
    }
    assert!(
        violations.is_empty(),
        "internal sibling-module cycles detected:\n{}",
        violations.join("\n")
    );
}

#[test]
fn sans_io_crates_forbid_fs_env_process_net_thread_spawn_and_wall_clock() {
    let root = krui_integration_tests::workspace_root();
    let mut violations = Vec::new();
    for rel in SANS_IO_CRATES {
        let is_text = *rel == "crates/text/src";
        let mut files = Vec::new();
        collect_rs_files(&root.join(rel), &mut files);
        for path in files {
            let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if is_text && matches!(fname, "linux_font_loader.rs" | "windows_font_loader.rs") {
                continue;
            }
            let src = fs::read_to_string(&path).expect("read Sans-IO source");
            let label = path.to_string_lossy();
            violations.extend(scan_sans_io_file(&label, &src, is_text));
        }
    }
    let text_lib = fs::read_to_string(root.join("crates/text/src/lib.rs")).expect("read text lib");
    violations.extend(verify_text_font_loader_gating(&text_lib));
    assert!(
        violations.is_empty(),
        "Sans-IO purity violations:\n{}",
        violations.join("\n")
    );
}

#[test]
fn allowlist_and_cycle_validators_reject_forbidden_edges_unlisted_crates_and_cycles() {
    let mk = |pairs: &[(&str, &[&str])]| -> BTreeMap<String, BTreeSet<String>> {
        pairs
            .iter()
            .map(|(k, vs)| (k.to_string(), vs.iter().map(|v| v.to_string()).collect()))
            .collect()
    };
    let bad = mk(&[
        ("ui", &["krui-core"]),
        ("krui", &["krui-core"]),
        ("krui-bevy", &["krui-engine-host"]),
        ("mystery-crate", &[]),
        ("a", &["b"]),
        ("b", &["c"]),
        ("c", &["a"]),
    ]);
    let errs = validate_allowlist_and_dag(&bad, ALLOWED_INTERNAL_DEPS);
    assert!(errs.iter().any(|e| e.contains("`ui` -> `krui-core`")));
    assert!(errs.iter().any(|e| e.contains("`krui` -> `krui-core`")));
    assert!(
        errs.iter()
            .any(|e| e.contains("`krui-bevy` -> `krui-engine-host`"))
    );
    assert!(errs.iter().any(|e| e.contains("mystery-crate")));
    assert!(errs.iter().any(|e| e.contains("a <-> b <-> c")));

    let trans_graph = mk(&[
        ("krui-winit", &["krui-host-api"]),
        ("krui-host-api", &["krui-ui-types"]),
        ("krui-ui-types", &["krui-signals"]),
        ("krui-signals", &[]),
    ]);
    let trans_errs =
        validate_forbidden_transitive_deps(&trans_graph, &[("krui-winit", &["krui-signals"])]);
    assert_eq!(trans_errs.len(), 1);
    assert!(trans_errs[0].contains("krui-winit -> krui-host-api -> krui-ui-types -> krui-signals"));
}

#[test]
fn json_parser_handles_escapes_dep_kinds_and_rejects_malformed_inputs() {
    let ok_json = r#"{"packages":[
        {"name":"app","desc":"a\n\"b\"\uD83D\uDE00","dependencies":[
            {"name":"lib_norm","kind":null},
            {"name":"lib_build","kind":"build"},
            {"name":"lib_dev","kind":"dev"},
            {"name":"lib_tgt","kind":null,"target":"cfg(unix)"},
            {"name":"ext_dep","kind":null}
        ]},
        {"name":"lib_norm","dependencies":[]},
        {"name":"lib_build","dependencies":[]},
        {"name":"lib_dev","dependencies":[]},
        {"name":"lib_tgt","dependencies":[]}
    ]}"#;
    let graph = parse_internal_deps(ok_json).expect("valid metadata JSON");
    assert_eq!(
        graph["app"],
        ["lib_build", "lib_norm", "lib_tgt"]
            .into_iter()
            .map(String::from)
            .collect()
    );
    assert!(parse_internal_deps(r#"{"packages":[{"name":"a","dependencies":[]}]} tail"#).is_err());
    assert!(parse_internal_deps(r#"{"packages":[{"name":"a"}]}"#).is_err());
    assert!(parse_internal_deps(r#"{"packages":[{"name":"a","dependencies":"bad"}]}"#).is_err());
    assert!(
        parse_internal_deps(r#"{"packages":[{"name":"\uD800\u0041","dependencies":[]}]}"#).is_err()
    );
    assert!(parse_internal_deps(r#"{"packages":[{"name":"\uDC00","dependencies":[]}]}"#).is_err());
    let pub_flags = parse_publish_flags(
        r#"{"packages":[
            {"name":"priv","publish":[]},
            {"name":"def","publish":null},
            {"name":"pub_reg","publish":["crates-io"]}
        ]}"#,
    )
    .expect("valid publish flags JSON");
    assert!(pub_flags["priv"]);
    assert!(!pub_flags["def"]);
    assert!(!pub_flags["pub_reg"]);
}

#[test]
fn sans_io_and_module_cycle_ast_scanners_catch_bypasses_and_ignore_cfg_test() {
    let bad_src = r#"
        use std::env;
        use std::time::Instant as Clock;
        use std::thread;
        use std as s;
        use s::net;
        pub fn run() {
            let _ = Clock::now();
            let _ = thread::spawn(|| {});
            let _ = s::fs::read("x");
            let _ = <std::time::Instant>::now();
            let _ = std::thread::scope(|_| {});
            let _ = std::thread::park_timeout(std::time::Duration::from_millis(1));
            let _ = std::thread::sleep_ms(1);
            let _ok = std::thread::panicking();
        }
        #[cfg(any(feature = "system-fonts", target_os = "windows"))]
        fn sneaky() { let _ = std::fs::read("y"); }
        #[cfg(all(feature = "system-fonts", target_os = "windows"))]
        fn properly_gated() { let _ = std::fs::read("z"); }
        #[cfg(test)]
        mod tests { fn ok() { let _ = std::fs::read("fixture"); } }
    "#;
    let errs = scan_sans_io_file("sample.rs", bad_src, true);
    for needle in [
        "std::env",
        "std::net",
        "std::time::Instant::now",
        "std::thread::spawn",
        "std::fs::read",
        "UFCS path `std::time::Instant::now`",
        "std::thread::scope",
        "std::thread::park_timeout",
        "std::thread::sleep_ms",
    ] {
        assert!(
            errs.iter().any(|e| e.contains(needle)),
            "expected `{needle}` in {errs:?}"
        );
    }
    assert_eq!(
        errs.iter().filter(|e| e.contains("std::fs::read")).count(),
        2,
        "expected both s::fs::read and cfg(any(...)) sneaky() to be flagged (and properly_gated() skipped): {errs:?}"
    );
    assert!(!errs.iter().any(|e| e.contains("panicking")));
    assert!(!errs.iter().any(|e| e.contains("fixture")));
    assert!(
        !verify_text_font_loader_gating(
            r#"
            #[cfg(feature = "system-fonts")]
            mod linux_font_loader;
            #[cfg(any(feature = "system-fonts", target_os = "windows"))]
            mod windows_font_loader;
            "#
        )
        .is_empty()
    );
    assert!(
        !verify_text_font_loader_gating(
            r#"
            #[cfg(feature = "system-fonts")]
            mod linux_font_loader;
            #[cfg(feature = "system-fonts")]
            mod windows_font_loader;
            mod windows_font_loader;
            "#
        )
        .is_empty()
    );

    let super_deps = scan_module_deps("use super::b::item;", &["crate"], "a", 1).expect("parse");
    assert_eq!(super_deps, vec!["b".to_string()]);
    let nested_deps =
        scan_module_deps("use super::super::b::item;", &["crate"], "a", 2).expect("parse");
    assert_eq!(nested_deps, vec!["b".to_string()]);
    assert!(scan_module_deps("fn broken( {", &["crate"], "a", 1).is_err());
}

#[test]
fn renderer_forbids_direct_env_var_reads() {
    let root = krui_integration_tests::workspace_root();
    let mut files = Vec::new();
    collect_rs_files(&root.join("crates/renderer/src"), &mut files);
    assert!(!files.is_empty(), "expected renderer sources to inspect");
    let mut violations = Vec::new();
    for path in files {
        let src = fs::read_to_string(&path).expect("read renderer source");
        let label = path.to_string_lossy();
        violations.extend(scan_env_only_file(&label, &src));
    }
    assert!(
        violations.is_empty(),
        "krui-renderer must receive config via RendererRuntimeConfig instead of std::env:\n{}",
        violations.join("\n")
    );

    let bad = "use std::env;\nuse std as s;\nfn f() { let _ = s::env::var(\"X\"); }";
    let caught = scan_env_only_file("synthetic.rs", bad);
    assert!(caught.iter().any(|e| e.contains("use `std::env`")));
    assert!(caught.iter().any(|e| e.contains("path `std::env::var`")));

    let bad_extern = "extern crate std as s;\nfn f() { let _ = s::env::var(\"X\"); }";
    assert!(
        scan_env_only_file("extern.rs", bad_extern)
            .iter()
            .any(|e| e.contains("path `std::env::var`"))
    );

    let bad_macro = "fn f() { let _ = format!(\"{}\", std::env::var(\"X\").unwrap_or_default()); }\nmacro_rules! e { () => { std::env::var(\"X\") }; }";
    let macro_hits = scan_env_only_file("macro.rs", bad_macro);
    assert_eq!(
        macro_hits
            .iter()
            .filter(|e| e.contains("macro path `std::env::var`"))
            .count(),
        2,
        "expected both format! and macro_rules! env reads to be flagged: {macro_hits:?}"
    );

    let scoped_ok = "fn a() { use std as s; let _ = s::hint::black_box(1); }\nmod s { pub mod env { pub fn var(_: &str) {} } }\nfn b() { s::env::var(\"OK\"); }";
    assert!(
        scan_env_only_file("scoped.rs", scoped_ok).is_empty(),
        "function-local alias must not leak into sibling functions"
    );
}
