#![cfg(test)]
#![forbid(unsafe_code)]
//! Change-locality gates (ADR-0002):
//! - R1: Contract enum matches forbid wildcard `_ =>` arms + ratchet `DrawPrimitive` match files.
//! - R2: Shells construct `HostInputEvent::` in at most one production file per crate.
//! - R3: Heavy external engine libraries have single owner crates.
//! - R5: Role-based filenames ban chunk suffixes (with exact ratchets for legacy `_ops` / history tests).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use syn::visit::{self, Visit};
use syn::{ExprMatch, Item, UseTree};

mod change_locality_gate {
    pub mod contract_slots;
}
use change_locality_gate::contract_slots::{collect_contract_slots, pat_is_catch_all_at_slot};

const CONTRACT_ENUMS: &[&str] = &[
    "DrawPrimitive",
    "CanvasCommand",
    "HostInputEvent",
    "HostImeCommand",
    "UiDomEventKind",
];

const SHELL_CRATES: &[&str] = &["winit", "android-ffi", "kms", "engine-host", "shell-ios"];

const BANNED_SUFFIXES: &[&str] = &["_aux", "_ext", "_misc"];

const LEGACY_OPS_ALLOWLIST: &[&str] = &[];

const LEGACY_HISTORY_TESTS: &[&str] = &[
    "crates/charts/tests/round7_charts_regressions.rs",
    "crates/charts/tests/wave3b_charts_regressions.rs",
    "crates/charts/tests/wave4_charts_audit_regressions.rs",
    "crates/core/tests/round12_core_regressions.rs",
    "crates/core/tests/round6_core_regressions.rs",
    "crates/core/tests/round7_core_regressions.rs",
    "crates/core/tests/wave2_core_audit_regressions.rs",
    "crates/core/tests/wave2b_regressions.rs",
    "crates/core/tests/wave3_sloppy_frontend_shield.rs",
    "crates/core/tests/wave4_core_input_and_restyle_regressions.rs",
    "crates/core/tests/wave4_core_paint_and_media_regressions.rs",
    "crates/css-engine/tests/round7_css_regressions.rs",
    "crates/css-engine/tests/wave2b_regressions.rs",
    "crates/css-engine/tests/wave3_css_audit_regressions.rs",
    "crates/css-engine/tests/wave4_css_spec_regressions.rs",
    "crates/css-engine/tests/wave4a_regressions.rs",
    "crates/renderer/tests/round7_renderer_regressions.rs",
    "crates/renderer/tests/wave1_lvgl_parity.rs",
    "crates/renderer/tests/wave3a_damage_regressions.rs",
    "crates/renderer/tests/wave4_renderer_regressions.rs",
    "crates/signals/tests/wave2_callback_and_context.rs",
    "crates/signals/tests/wave2_memory_diet.rs",
    "crates/style/tests/wave2b_regressions.rs",
    "crates/style/tests/wave5_style_regressions.rs",
    "crates/text/tests/round7_text_regressions.rs",
    "crates/text/tests/wave2b_nowrap_align.rs",
    "crates/web-dom/tests/round7_web_dom_regressions.rs",
];

// Measured per-crate ceiling on prod files matching `DrawPrimitive` (ratchet downward over time).
const DRAW_PRIMITIVE_MATCH_FILE_CEILINGS: &[(&str, usize)] =
    &[("core", 2), ("renderer", 3), ("scene", 2)];

const EXTERNAL_LIB_OWNERS: &[(&str, &[&str])] = &[
    ("taffy", &["krui-css-engine"]),
    ("cssparser", &["krui-css-engine"]),
    ("cosmic_text", &["krui-text"]),
    ("tiny_skia", &["krui-renderer"]),
    (
        "wgpu",
        &[
            "krui-renderer",
            "krui-winit",
            "krui-engine-host",
            "krui-android-ffi",
            "krui-shell-ios",
            "krui-bevy",
        ],
    ),
];

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_rs_files(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(p);
        }
    }
}

fn rel_slash(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn is_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        if !a.path().is_ident("cfg") {
            return false;
        }
        a.parse_args::<syn::Meta>().is_ok_and(|m| match m {
            syn::Meta::Path(p) => p.is_ident("test"),
            syn::Meta::List(ml) if ml.path.is_ident("all") => ml
                .parse_args_with(
                    syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
                )
                .is_ok_and(|items| {
                    items
                        .iter()
                        .any(|it| matches!(it, syn::Meta::Path(p) if p.is_ident("test")))
                }),
            _ => false,
        })
    })
}

fn item_attrs(item: &Item) -> &[syn::Attribute] {
    match item {
        Item::Mod(m) => &m.attrs,
        Item::Fn(f) => &f.attrs,
        Item::Impl(i) => &i.attrs,
        Item::Struct(s) => &s.attrs,
        Item::Enum(e) => &e.attrs,
        Item::Const(c) => &c.attrs,
        Item::Static(s) => &s.attrs,
        Item::Trait(t) => &t.attrs,
        Item::Type(t) => &t.attrs,
        Item::Use(u) => &u.attrs,
        _ => &[],
    }
}

fn use_tree_globs_contract_enum(tree: &UseTree, prefix: &mut Vec<String>) -> Option<&'static str> {
    match tree {
        UseTree::Path(p) => {
            prefix.push(p.ident.to_string());
            let hit = use_tree_globs_contract_enum(&p.tree, prefix);
            prefix.pop();
            hit
        }
        UseTree::Glob(_) => prefix
            .iter()
            .find_map(|seg| CONTRACT_ENUMS.iter().copied().find(|&en| seg == en)),
        UseTree::Group(g) => g
            .items
            .iter()
            .find_map(|item| use_tree_globs_contract_enum(item, prefix)),
        UseTree::Name(_) | UseTree::Rename(_) => None,
    }
}

fn scan_contract_wildcards(label: &str, src: &str) -> (Vec<String>, bool) {
    let Ok(ast) = syn::parse_file(src) else {
        return (vec![format!("{label}: parse error")], false);
    };
    struct Scanner<'a> {
        label: &'a str,
        violations: Vec<String>,
        matches_draw_primitive: bool,
    }
    impl<'ast> Visit<'ast> for Scanner<'_> {
        fn visit_item(&mut self, item: &'ast Item) {
            if is_cfg_test(item_attrs(item)) {
                return;
            }
            if let Item::Use(u) = item {
                let mut prefix = Vec::new();
                if let Some(en) = use_tree_globs_contract_enum(&u.tree, &mut prefix) {
                    self.violations.push(format!(
                        "{}: glob import `use {en}::*;` obscures exhaustive match checks",
                        self.label
                    ));
                }
                return;
            }
            visit::visit_item(self, item);
        }

        fn visit_expr_match(&mut self, node: &'ast ExprMatch) {
            let mut slots = BTreeMap::new();
            let mut path = Vec::new();
            for arm in &node.arms {
                collect_contract_slots(&arm.pat, &mut path, &mut slots);
            }
            if !slots.is_empty() {
                if slots.values().any(|&en| en == "DrawPrimitive") {
                    self.matches_draw_primitive = true;
                }
                for (slot_path, en) in &slots {
                    let has_wildcard = node.arms.iter().any(|arm| {
                        arm.guard.is_none() && pat_is_catch_all_at_slot(&arm.pat, slot_path)
                    });
                    if has_wildcard {
                        self.violations.push(format!(
                            "{}: wildcard/catch-all arm in match on contract enum `{en}`",
                            self.label
                        ));
                        break;
                    }
                }
            }
            visit::visit_expr_match(self, node);
        }
    }
    let mut s = Scanner {
        label,
        violations: Vec::new(),
        matches_draw_primitive: false,
    };
    s.visit_file(&ast);
    (s.violations, s.matches_draw_primitive)
}

fn has_host_input_event_construction(src: &str) -> bool {
    let Ok(ast) = syn::parse_file(src) else {
        return false;
    };
    struct Finder {
        found: bool,
    }
    impl<'ast> Visit<'ast> for Finder {
        fn visit_item(&mut self, item: &'ast Item) {
            if is_cfg_test(item_attrs(item)) {
                return;
            }
            visit::visit_item(self, item);
        }
        fn visit_path(&mut self, path: &'ast syn::Path) {
            let segs: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
            if segs.windows(2).any(|w| w[0] == "HostInputEvent") {
                self.found = true;
            }
            visit::visit_path(self, path);
        }
    }
    let mut f = Finder { found: false };
    f.visit_file(&ast);
    f.found
}

fn has_banned_suffix(stem: &str) -> bool {
    if BANNED_SUFFIXES.iter().any(|suf| stem.ends_with(suf)) {
        return true;
    }
    for prefix in ["_part", "_wave", "_round"] {
        if let Some(pos) = stem.rfind(prefix) {
            let tail = &stem[pos + prefix.len()..];
            if tail.chars().all(|c| c.is_ascii_digit()) {
                return true;
            }
        }
    }
    false
}

fn is_history_test_name(name: &str) -> bool {
    for marker in ["round", "wave"] {
        let mut rest = name;
        while let Some(idx) = rest.find(marker) {
            let after = &rest[idx + marker.len()..];
            if after.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                return true;
            }
            rest = after;
        }
    }
    false
}

fn collect_root_use_idents(tree: &UseTree, out: &mut BTreeSet<String>) {
    match tree {
        UseTree::Path(p) => {
            out.insert(p.ident.to_string());
        }
        UseTree::Name(n) => {
            out.insert(n.ident.to_string());
        }
        UseTree::Rename(r) => {
            out.insert(r.ident.to_string());
        }
        UseTree::Group(g) => {
            for item in &g.items {
                collect_root_use_idents(item, out);
            }
        }
        UseTree::Glob(_) => {}
    }
}

fn prod_external_lib_uses(src: &str) -> BTreeSet<String> {
    let Ok(ast) = syn::parse_file(src) else {
        return BTreeSet::new();
    };
    struct Collector {
        roots: BTreeSet<String>,
    }
    impl<'ast> Visit<'ast> for Collector {
        fn visit_item(&mut self, item: &'ast Item) {
            if is_cfg_test(item_attrs(item)) {
                return;
            }
            if let Item::Use(u) = item {
                collect_root_use_idents(&u.tree, &mut self.roots);
                return;
            }
            visit::visit_item(self, item);
        }
        fn visit_path(&mut self, path: &'ast syn::Path) {
            if let Some(first) = path.segments.first() {
                let s = first.ident.to_string();
                if EXTERNAL_LIB_OWNERS.iter().any(|(lib, _)| *lib == s) {
                    self.roots.insert(s);
                }
            }
            visit::visit_path(self, path);
        }
    }
    let mut c = Collector {
        roots: BTreeSet::new(),
    };
    c.visit_file(&ast);
    c.roots
}

fn crate_package_name(dir: &Path) -> Option<String> {
    let text = fs::read_to_string(dir.join("Cargo.toml")).ok()?;
    let mut in_pkg = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_pkg = line == "[package]";
            continue;
        }
        if in_pkg && line.starts_with("name") {
            let val = line.split_once('=')?.1.trim().trim_matches('"');
            return Some(val.to_string());
        }
    }
    None
}

#[test]
fn contract_enums_forbid_wildcard_match_arms_and_ratchet_file_count() {
    let root = krui_integration_tests::workspace_root();
    let mut violations = Vec::new();
    let mut dp_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut scan_targets = Vec::new();
    scan_targets.push(("krui".to_string(), root.join("src")));
    if let Ok(apps) = fs::read_dir(root.join("apps")) {
        for entry in apps.flatten() {
            let src_dir = entry.path().join("src");
            if src_dir.is_dir() {
                scan_targets.push((
                    format!("app:{}", entry.file_name().to_string_lossy()),
                    src_dir,
                ));
            }
        }
    }
    for entry in fs::read_dir(root.join("crates"))
        .expect("read crates dir")
        .flatten()
    {
        let crate_dir = entry.file_name().to_string_lossy().to_string();
        if matches!(crate_dir.as_str(), "integration-tests" | "bench") {
            continue;
        }
        let src_dir = entry.path().join("src");
        if src_dir.is_dir() {
            scan_targets.push((crate_dir, src_dir));
        }
    }
    for (crate_dir, src_dir) in scan_targets {
        let mut files = Vec::new();
        collect_rs_files(&src_dir, &mut files);
        for path in files {
            let src = fs::read_to_string(&path).expect("read source");
            let label = rel_slash(&root, &path);
            let (errs, matches_dp) = scan_contract_wildcards(&label, &src);
            violations.extend(errs);
            if matches_dp {
                *dp_counts.entry(crate_dir.clone()).or_default() += 1;
            }
        }
    }
    assert!(
        violations.is_empty(),
        "R1 contract enum wildcard violations:\n{}",
        violations.join("\n")
    );
    let ceilings: BTreeMap<&str, usize> =
        DRAW_PRIMITIVE_MATCH_FILE_CEILINGS.iter().copied().collect();
    for (krate, count) in &dp_counts {
        let max = ceilings.get(krate.as_str()).copied().unwrap_or(0);
        assert!(
            *count <= max,
            "R1 ratchet exceeded: crate `{krate}` has {count} DrawPrimitive match files (ceiling {max})"
        );
    }
}

#[test]
fn shells_construct_host_input_event_in_at_most_one_prod_file() {
    let root = krui_integration_tests::workspace_root();
    let mut violations = Vec::new();
    for shell in SHELL_CRATES {
        let src_dir = root.join("crates").join(shell).join("src");
        if !src_dir.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_rs_files(&src_dir, &mut files);
        let mut hits = Vec::new();
        for path in files {
            let src = fs::read_to_string(&path).expect("read shell source");
            if has_host_input_event_construction(&src) {
                hits.push(rel_slash(&root, &path));
            }
        }
        if hits.len() > 1 {
            violations.push(format!(
                "R2 violation in shell `{shell}`: {} files construct HostInputEvent:: ({})",
                hits.len(),
                hits.join(", ")
            ));
        }
    }
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

#[test]
fn external_engine_libraries_have_single_owner_crates() {
    let root = krui_integration_tests::workspace_root();
    let owners: BTreeMap<&str, &[&str]> = EXTERNAL_LIB_OWNERS.iter().copied().collect();
    let mut violations = Vec::new();
    let mut pkg_dirs = vec![root.clone()];
    if let Ok(apps) = fs::read_dir(root.join("apps")) {
        pkg_dirs.extend(apps.flatten().map(|e| e.path()));
    }
    pkg_dirs.extend(
        fs::read_dir(root.join("crates"))
            .expect("read crates dir")
            .flatten()
            .map(|e| e.path()),
    );
    for dir_path in pkg_dirs {
        let Some(pkg) = crate_package_name(&dir_path) else {
            continue;
        };
        if matches!(pkg.as_str(), "krui-integration-tests" | "krui-bench") {
            continue;
        }
        let src_dir = dir_path.join("src");
        if !src_dir.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_rs_files(&src_dir, &mut files);
        for path in files {
            let src = fs::read_to_string(&path).expect("read source");
            let used = prod_external_lib_uses(&src);
            for lib in used {
                if let Some(allowed) = owners.get(lib.as_str())
                    && !allowed.contains(&pkg.as_str())
                {
                    violations.push(format!(
                        "R3 violation: `{pkg}` ({}) uses `{lib}` (allowed owners: {allowed:?})",
                        rel_slash(&root, &path)
                    ));
                }
            }
        }
    }
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

#[test]
fn module_and_test_filenames_follow_role_naming_and_ratchet() {
    let root = krui_integration_tests::workspace_root();
    let ops_allowed: BTreeSet<&str> = LEGACY_OPS_ALLOWLIST.iter().copied().collect();
    let history_allowed: BTreeSet<&str> = LEGACY_HISTORY_TESTS.iter().copied().collect();
    let mut prod_files = Vec::new();
    collect_rs_files(&root.join("src"), &mut prod_files);
    collect_rs_files(&root.join("apps"), &mut prod_files);
    for entry in fs::read_dir(root.join("crates"))
        .expect("read crates")
        .flatten()
    {
        if entry.path().join("src").is_dir() {
            collect_rs_files(&entry.path().join("src"), &mut prod_files);
        }
    }
    let mut violations = Vec::new();
    for path in prod_files {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let rel = rel_slash(&root, &path);
        if has_banned_suffix(stem) {
            violations.push(format!("R5 banned chunk suffix: {rel}"));
        }
        if stem.ends_with("_ops") && !ops_allowed.contains(rel.as_str()) {
            violations.push(format!("R5 new `_ops` file outside ratchet: {rel}"));
        }
    }
    for entry in fs::read_dir(root.join("crates"))
        .expect("read crates")
        .flatten()
    {
        let tests_dir = entry.path().join("tests");
        if !tests_dir.is_dir() {
            continue;
        }
        let mut test_files = Vec::new();
        collect_rs_files(&tests_dir, &mut test_files);
        for path in test_files {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let rel = rel_slash(&root, &path);
            if is_history_test_name(name) && !history_allowed.contains(rel.as_str()) {
                violations.push(format!("R5 new history-named test file: {rel}"));
            }
        }
    }
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

fn has_doc_hidden(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("doc") && a.parse_args::<syn::Ident>().is_ok_and(|id| id == "hidden")
    })
}

fn is_workspace_crate_ident(ident: &str) -> bool {
    ident.starts_with("krui_") || matches!(ident, "krui" | "ui" | "ui_macros")
}

fn scan_public_workspace_reexports(label: &str, src: &str) -> Vec<String> {
    let Ok(ast) = syn::parse_file(src) else {
        return vec![format!("{label}: parse error")];
    };
    struct ReexportScanner<'a> {
        label: &'a str,
        in_ui_private_mod: bool,
        violations: Vec<String>,
    }
    impl<'ast> Visit<'ast> for ReexportScanner<'_> {
        fn visit_item(&mut self, item: &'ast Item) {
            if is_cfg_test(item_attrs(item)) {
                return;
            }
            if let Item::Mod(m) = item {
                let prev = self.in_ui_private_mod;
                if self.label == "crates/ui/src/lib.rs"
                    && m.ident == "__private"
                    && has_doc_hidden(&m.attrs)
                {
                    self.in_ui_private_mod = true;
                }
                visit::visit_item_mod(self, m);
                self.in_ui_private_mod = prev;
                return;
            }
            if let Item::Use(u) = item {
                if matches!(u.vis, syn::Visibility::Public(_)) {
                    let mut roots = BTreeSet::new();
                    collect_root_use_idents(&u.tree, &mut roots);
                    for root in roots {
                        if !is_workspace_crate_ident(&root) {
                            continue;
                        }
                        let allowed_ui_macros =
                            self.label == "crates/ui/src/lib.rs" && root == "ui_macros";
                        let allowed_ui_private = self.in_ui_private_mod;
                        if !allowed_ui_macros && !allowed_ui_private {
                            self.violations.push(format!(
                                "{}: forbidden `pub use {root}::...` outside facade",
                                self.label
                            ));
                        }
                    }
                }
                return;
            }
            visit::visit_item(self, item);
        }
    }
    let mut s = ReexportScanner {
        label,
        in_ui_private_mod: false,
        violations: Vec::new(),
    };
    s.visit_file(&ast);
    s.violations
}

#[test]
fn only_facade_reexports_workspace_crates() {
    let root = krui_integration_tests::workspace_root();
    let mut violations = Vec::new();
    for entry in fs::read_dir(root.join("crates"))
        .expect("read crates dir")
        .flatten()
    {
        let crate_dir = entry.file_name().to_string_lossy().to_string();
        if matches!(crate_dir.as_str(), "integration-tests" | "bench") {
            continue;
        }
        let src_dir = entry.path().join("src");
        if !src_dir.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_rs_files(&src_dir, &mut files);
        for path in files {
            let src = fs::read_to_string(&path).expect("read source");
            let label = rel_slash(&root, &path);
            violations.extend(scan_public_workspace_reexports(&label, &src));
        }
    }
    assert!(
        violations.is_empty(),
        "P4b facade-only re-export violations:\n{}",
        violations.join("\n")
    );
}

#[test]
fn ast_and_suffix_scanners_handle_synthetic_cases() {
    let bad = r#"
        fn draw(p: DrawPrimitive) {
            match p {
                DrawPrimitive::PopLayer => {}
                _ => {}
            }
        }
        #[cfg(test)]
        mod tests {
            fn ok(p: DrawPrimitive) {
                match p { DrawPrimitive::PopLayer => {} _ => {} }
            }
        }
    "#;
    let (errs, dp) = scan_contract_wildcards("synth.rs", bad);
    assert!(dp);
    assert_eq!(errs.len(), 1);
    let catch_all = r#"
        use krui_scene::DrawPrimitive::*;
        fn draw(p: DrawPrimitive) {
            match p {
                DrawPrimitive::PopLayer | _ => {}
            }
        }
        fn draw2(p: DrawPrimitive) {
            match p {
                DrawPrimitive::PopLayer => {}
                other => { let _ = other; }
            }
        }
    "#;
    let (catch_errs, catch_dp) = scan_contract_wildcards("catch.rs", catch_all);
    assert!(catch_dp);
    assert_eq!(catch_errs.len(), 3, "unexpected catch_errs: {catch_errs:?}");
    let slot_bypass = r#"
        fn a(p: DrawPrimitive, flag: bool) {
            match (p, flag) {
                (DrawPrimitive::PopLayer, _) => {}
                (_, true) => {}
                (_, false) => {}
            }
        }
        fn b(p: DrawPrimitive, w: W) {
            match (p, w) {
                (DrawPrimitive::PopLayer, _) => {}
                (x, W { .. }) => { let _ = x; }
            }
        }
        fn c(opt: Option<DrawPrimitive>) {
            match opt {
                Some(DrawPrimitive::PopLayer) => {}
                Some(other) => { let _ = other; }
                None => {}
            }
        }
    "#;
    let (slot_errs, slot_dp) = scan_contract_wildcards("slots.rs", slot_bypass);
    assert!(slot_dp);
    assert_eq!(slot_errs.len(), 3, "unexpected slot_errs: {slot_errs:?}");
    let reexport_bad = r#"
        pub use krui_ui_types::NodeId;
        pub(crate) use krui_ui_types::Size;
        #[cfg(test)]
        mod tests { pub use krui_scene::PaintScene; }
    "#;
    assert_eq!(
        scan_public_workspace_reexports("crates/sample/src/lib.rs", reexport_bad).len(),
        1
    );
    let reexport_ui = r#"
        pub use ui_macros::{View, Widget};
        #[doc(hidden)]
        pub mod __private { pub use krui_ui_types::NodeId; }
    "#;
    assert!(scan_public_workspace_reexports("crates/ui/src/lib.rs", reexport_ui).is_empty());
    assert!(!has_banned_suffix("shorthand_extract"));
    assert!(has_banned_suffix("foo_ext"));
    assert!(has_banned_suffix("foo_aux"));
    assert!(has_banned_suffix("foo_wave4"));
    assert!(has_banned_suffix("foo_part2"));
    assert!(has_banned_suffix("foo_round12"));
    assert!(has_banned_suffix("foo_misc"));
}
