#![cfg(test)]
#![forbid(unsafe_code)]
//! Workspace lint-inheritance, attribute-bypass, and `krui-bench` failure-injection gates.

use std::fs;
use std::path::{Path, PathBuf};
use syn::Item;
use syn::visit::{self, Visit};

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

const SANCTIONED_UNSAFE_SHELLS: &[&str] = &["android-ffi", "shell-ios"];
const SANCTIONED_FFI_ENTRYPOINT_FILES: &[&str] = &[
    "android-ffi/src/jni_entrypoints.rs",
    "shell-ios/src/ffi_entrypoints.rs",
];

fn parse_manifest_lint_inheritance(text: &str) -> (bool, bool) {
    let mut section = String::new();
    let mut inherits_lints = false;
    let mut has_override = false;
    for line in text.lines().map(str::trim) {
        let clean = line.split('#').next().unwrap_or("").trim();
        if clean.starts_with('[') && clean.ends_with(']') {
            section = clean.chars().filter(|c| !c.is_whitespace()).collect();
            has_override |= section.starts_with("[lints.");
            continue;
        }
        if section == "[lints]" && !clean.is_empty() {
            let Some((key, val)) = clean.split_once('=') else {
                has_override = true;
                continue;
            };
            if key.trim() == "workspace" {
                inherits_lints |= val.trim() == "true";
            } else {
                has_override = true;
            }
        }
    }
    (inherits_lints, has_override)
}

#[test]
fn workspace_manifests_inherit_workspace_lints_and_clippy_budget() {
    let root = krui_integration_tests::workspace_root();
    let root_toml = fs::read_to_string(root.join("Cargo.toml")).expect("read root Cargo.toml");
    let mut in_members = false;
    let mut members = Vec::new();
    for line in root_toml.lines().map(str::trim) {
        if line.starts_with("members") && line.contains('[') {
            in_members = true;
            continue;
        }
        if in_members && line.starts_with(']') {
            break;
        }
        if in_members && let Some(m) = line.strip_prefix('"').and_then(|s| s.split('"').next()) {
            members.push(m.to_string());
        }
    }
    assert!(members.len() >= 20, "expected >= 20 workspace members");
    for member in members {
        let manifest = root.join(&member).join("Cargo.toml");
        let text = fs::read_to_string(&manifest).expect("read member manifest");
        let (inherits_lints, has_override) = parse_manifest_lint_inheritance(&text);
        assert!(
            inherits_lints,
            "{} must inherit `[lints] workspace = true`",
            manifest.display()
        );
        let norm = member.replace('\\', "/");
        let is_sanctioned_shell = SANCTIONED_UNSAFE_SHELLS
            .iter()
            .any(|s| norm == format!("crates/{s}"));
        assert!(
            !has_override || is_sanctioned_shell,
            "{} must not override `[lints.*]` outside sanctioned shells ({SANCTIONED_UNSAFE_SHELLS:?})",
            manifest.display()
        );
    }
    let clippy = fs::read_to_string(root.join("clippy.toml")).expect("read clippy.toml");
    let line = clippy
        .lines()
        .find(|l| l.trim_start().starts_with("too-many-lines-threshold"))
        .expect("clippy.toml must set too-many-lines-threshold");
    let val: usize = line
        .split('=')
        .nth(1)
        .expect("threshold value")
        .trim()
        .parse()
        .expect("numeric threshold");
    assert!(
        val <= 120,
        "too-many-lines-threshold must be <= 120, got {val}"
    );
}

struct LintAttrScanner<'a> {
    path: &'a Path,
    allow_jni_unsafe_expect: bool,
    jni_unsafe_expects: usize,
    violations: &'a mut Vec<String>,
}

fn meta_negates_test(meta: &syn::Meta) -> bool {
    match meta {
        syn::Meta::List(ml) if ml.path.is_ident("not") => ml
            .parse_args::<syn::Meta>()
            .is_ok_and(|inner| matches!(inner, syn::Meta::Path(p) if p.is_ident("test"))),
        syn::Meta::List(ml) if ml.path.is_ident("all") || ml.path.is_ident("any") => ml
            .parse_args_with(
                syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
            )
            .is_ok_and(|items| items.iter().any(meta_negates_test)),
        _ => false,
    }
}

fn meta_contains_cfg_test(meta: &syn::Meta) -> bool {
    match meta {
        syn::Meta::Path(p) => p.is_ident("test"),
        syn::Meta::List(ml) if ml.path.is_ident("all") => {
            let Ok(nested) = ml.parse_args_with(
                syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
            ) else {
                return false;
            };
            nested.iter().any(meta_contains_cfg_test) && !nested.iter().any(meta_negates_test)
        }
        syn::Meta::List(ml) if ml.path.is_ident("any") => {
            let Ok(nested) = ml.parse_args_with(
                syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
            ) else {
                return false;
            };
            !nested.is_empty() && nested.iter().all(meta_contains_cfg_test)
        }
        syn::Meta::List(_) | syn::Meta::NameValue(_) => false,
    }
}

fn attr_is_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        if !attr.path().is_ident("cfg") {
            return false;
        }
        let Ok(nested) = attr.parse_args_with(
            syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
        ) else {
            return false;
        };
        nested.iter().any(meta_contains_cfg_test)
    })
}

fn expect_meta_is_unsafe_code(ml: &syn::MetaList) -> bool {
    let Ok(args) = ml.parse_args_with(
        syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
    ) else {
        return false;
    };
    let mut lint_count = 0_usize;
    let mut only_unsafe = true;
    for arg in &args {
        if let syn::Meta::NameValue(nv) = arg
            && nv.path.is_ident("reason")
        {
            continue;
        }
        lint_count += 1;
        if !matches!(arg, syn::Meta::Path(p) if p.is_ident("unsafe_code")) {
            only_unsafe = false;
        }
    }
    lint_count > 0 && only_unsafe
}

impl LintAttrScanner<'_> {
    fn check_meta(&mut self, meta: &syn::Meta) {
        let path = meta.path();
        if path.is_ident("unsafe") {
            if let syn::Meta::List(ml) = meta
                && let Ok(args) = ml.parse_args_with(
                    syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
                )
            {
                for inner in &args {
                    self.check_meta(inner);
                }
            }
            return;
        }
        if path.is_ident("allow") {
            self.violations.push(format!(
                "{}: forbidden `allow` attribute",
                self.path.display()
            ));
            return;
        }
        if path.is_ident("expect") {
            let ok_jni = self.allow_jni_unsafe_expect
                && matches!(meta, syn::Meta::List(ml) if expect_meta_is_unsafe_code(ml));
            if ok_jni {
                self.jni_unsafe_expects += 1;
            } else {
                self.violations.push(format!(
                    "{}: forbidden `expect` attribute",
                    self.path.display()
                ));
            }
            return;
        }
        if (path.is_ident("export_name") || path.is_ident("no_mangle"))
            && !self.allow_jni_unsafe_expect
        {
            let name = path
                .get_ident()
                .map_or_else(|| "export".to_string(), ToString::to_string);
            self.violations.push(format!(
                "{}: forbidden `{name}` attribute outside sanctioned FFI entrypoints",
                self.path.display()
            ));
            return;
        }
        if path.is_ident("cfg_attr")
            && let syn::Meta::List(ml) = meta
            && let Ok(args) = ml.parse_args_with(
                syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
            )
        {
            for inner in args.iter().skip(1) {
                self.check_meta(inner);
            }
        }
    }
}

impl<'ast> Visit<'ast> for LintAttrScanner<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        let attrs = match item {
            Item::Mod(m) => &m.attrs,
            Item::Fn(f) => &f.attrs,
            Item::Impl(i) => &i.attrs,
            Item::Struct(s) => &s.attrs,
            Item::Enum(e) => &e.attrs,
            Item::ForeignMod(fm) => &fm.attrs,
            Item::Union(u) => &u.attrs,
            Item::Const(c) => &c.attrs,
            Item::Static(s) => &s.attrs,
            Item::Trait(t) => &t.attrs,
            Item::Type(t) => &t.attrs,
            Item::Use(u) => &u.attrs,
            _ => &[][..],
        };
        if attr_is_cfg_test(attrs) {
            return;
        }
        visit::visit_item(self, item);
    }

    fn visit_attribute(&mut self, attr: &'ast syn::Attribute) {
        self.check_meta(&attr.meta);
        visit::visit_attribute(self, attr);
    }

    fn visit_item_macro(&mut self, m: &'ast syn::ItemMacro) {
        if !attr_is_cfg_test(&m.attrs) {
            visit::visit_item_macro(self, m);
        }
    }

    fn visit_expr_macro(&mut self, m: &'ast syn::ExprMacro) {
        if !attr_is_cfg_test(&m.attrs) {
            visit::visit_expr_macro(self, m);
        }
    }

    fn visit_stmt_macro(&mut self, m: &'ast syn::StmtMacro) {
        if !attr_is_cfg_test(&m.attrs) {
            visit::visit_stmt_macro(self, m);
        }
    }

    fn visit_impl_item_macro(&mut self, m: &'ast syn::ImplItemMacro) {
        if !attr_is_cfg_test(&m.attrs) {
            visit::visit_impl_item_macro(self, m);
        }
    }

    fn visit_trait_item_macro(&mut self, m: &'ast syn::TraitItemMacro) {
        if !attr_is_cfg_test(&m.attrs) {
            visit::visit_trait_item_macro(self, m);
        }
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.scan_macro_tokens(&mac.tokens);
        visit::visit_macro(self, mac);
    }
}

impl LintAttrScanner<'_> {
    fn scan_macro_tokens(&mut self, tokens: &proc_macro2::TokenStream) {
        use proc_macro2::{Delimiter, TokenTree};
        let trees: Vec<TokenTree> = tokens.clone().into_iter().collect();
        let mut i = 0_usize;
        while i < trees.len() {
            match &trees[i] {
                TokenTree::Punct(p) if p.as_char() == '#' => {
                    let next = match trees.get(i + 1) {
                        Some(TokenTree::Punct(b)) if b.as_char() == '!' => trees.get(i + 2),
                        other => other,
                    };
                    if let Some(TokenTree::Group(g)) = next
                        && g.delimiter() == Delimiter::Bracket
                    {
                        if let Ok(meta) = syn::parse2::<syn::Meta>(g.stream()) {
                            self.check_meta(&meta);
                        } else {
                            self.scan_macro_tokens(&g.stream());
                        }
                    }
                    i += 1;
                }
                TokenTree::Group(g) => {
                    self.scan_macro_tokens(&g.stream());
                    i += 1;
                }
                _ => i += 1,
            }
        }
    }
}

fn try_skip_raw_string(bytes: &[u8], i: usize, line: &mut usize) -> Option<usize> {
    if bytes.get(i) != Some(&b'r') {
        return None;
    }
    let prev_ident = if i == 0 {
        false
    } else if matches!(bytes[i - 1], b'b' | b'c') {
        i >= 2 && (bytes[i - 2].is_ascii_alphanumeric() || bytes[i - 2] == b'_')
    } else {
        bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'
    };
    if prev_ident {
        return None;
    }
    let mut j = i + 1;
    let mut hashes = 0_usize;
    while bytes.get(j) == Some(&b'#') {
        hashes += 1;
        j += 1;
    }
    if bytes.get(j) != Some(&b'"') {
        return None;
    }
    j += 1;
    while j < bytes.len() {
        if bytes[j] == b'\n' {
            *line += 1;
        }
        if bytes[j] == b'"'
            && j + hashes < bytes.len()
            && bytes[j + 1..j + 1 + hashes].iter().all(|&b| b == b'#')
        {
            return Some(j + 1 + hashes);
        }
        j += 1;
    }
    Some(bytes.len())
}

fn try_skip_string_or_char(src: &str, bytes: &[u8], i: usize, line: &mut usize) -> Option<usize> {
    if let Some(next) = try_skip_raw_string(bytes, i, line) {
        return Some(next);
    }
    if bytes[i] == b'"' {
        let mut j = i + 1;
        while j < bytes.len() {
            if bytes[j] == b'\\' {
                if bytes.get(j + 1) == Some(&b'\n') {
                    *line += 1;
                }
                j = (j + 2).min(bytes.len());
                continue;
            }
            if bytes[j] == b'\n' {
                *line += 1;
            }
            if bytes[j] == b'"' {
                return Some(j + 1);
            }
            j += 1;
        }
        return Some(bytes.len());
    }
    if bytes[i] == b'\'' {
        if bytes.get(i + 1) == Some(&b'\\') {
            let mut j = (i + 3).min(bytes.len());
            while j < bytes.len() && bytes[j] != b'\'' && bytes[j] != b'\n' {
                j += 1;
            }
            if bytes.get(j) == Some(&b'\'') {
                return Some(j + 1);
            }
        } else if let Some(ch) = src.get(i + 1..).and_then(|s| s.chars().next()) {
            let close = i + 1 + ch.len_utf8();
            if bytes.get(close) == Some(&b'\'') {
                return Some(close + 1);
            }
        }
    }
    None
}

fn scan_review_allow_comments(path: &Path, src: &str, violations: &mut Vec<String>) {
    let bytes = src.as_bytes();
    let mut i = 0_usize;
    let mut line = 1_usize;
    let mut block_depth = 0_usize;
    let mut block_start_line = 1_usize;
    let mut block_buf = String::new();
    while i < bytes.len() {
        let b = bytes[i];
        if block_depth > 0 {
            if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
                block_depth += 1;
                i += 2;
                continue;
            }
            if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                block_depth -= 1;
                i += 2;
                if block_depth == 0 {
                    if block_buf.contains("REVIEW-ALLOW") {
                        violations.push(format!(
                            "{}:{block_start_line}: forbidden `/* REVIEW-ALLOW */` comment",
                            path.display()
                        ));
                    }
                    block_buf.clear();
                }
                continue;
            }
            if b == b'\n' {
                line += 1;
            }
            block_buf.push(b as char);
            i += 1;
            continue;
        }
        if let Some(next) = try_skip_string_or_char(src, bytes, i, &mut line) {
            i = next;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            block_depth = 1;
            block_start_line = line;
            i += 2;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            let start = i;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            if src[start..i].contains("REVIEW-ALLOW") {
                violations.push(format!(
                    "{}:{line}: forbidden `// REVIEW-ALLOW` comment",
                    path.display()
                ));
            }
            continue;
        }
        if b == b'\n' {
            line += 1;
        }
        i += 1;
    }
}

#[test]
fn production_sources_forbid_allow_and_non_jni_expect() {
    let root = krui_integration_tests::workspace_root();
    let mut files = Vec::new();
    collect_rs_files(&root.join("src"), &mut files);
    collect_rs_files(&root.join("apps"), &mut files);
    if let Ok(entries) = fs::read_dir(root.join("crates")) {
        for entry in entries.flatten() {
            let src_dir = entry.path().join("src");
            if src_dir.is_dir() && !entry.path().ends_with("integration-tests") {
                collect_rs_files(&src_dir, &mut files);
            }
        }
    }
    let (mut violations, mut jni_expects) = (Vec::new(), 0_usize);
    for path in files {
        let src = fs::read_to_string(&path).expect("read rs");
        scan_review_allow_comments(&path, &src, &mut violations);
        let ast = syn::parse_file(&src).expect("parse rs");
        let allow_ffi_expect = SANCTIONED_FFI_ENTRYPOINT_FILES
            .iter()
            .any(|rel| path.ends_with(Path::new(rel)));
        let mut scanner = LintAttrScanner {
            path: &path,
            allow_jni_unsafe_expect: allow_ffi_expect,
            jni_unsafe_expects: 0,
            violations: &mut violations,
        };
        scanner.visit_file(&ast);
        jni_expects += scanner.jni_unsafe_expects;
    }
    assert!(
        jni_expects <= 10,
        "expected <= 10 JNI unsafe expects, got {jni_expects}"
    );
    assert!(
        violations.is_empty(),
        "lint bypass attributes found:\n{}",
        violations.join("\n")
    );
}

#[test]
fn krui_bench_fails_on_injected_slow_p99_and_missing_wgpu_backend() {
    let root = krui_integration_tests::workspace_root();
    let exe_name = if cfg!(windows) {
        "krui-bench.exe"
    } else {
        "krui-bench"
    };
    let mut build_args = vec![
        "build",
        "--quiet",
        "-p",
        "krui-bench",
        "--bin",
        "krui-bench",
    ];
    if !cfg!(debug_assertions) {
        build_args.push("--release");
    }
    let status = std::process::Command::new(env!("CARGO"))
        .args(&build_args)
        .current_dir(&root)
        .status()
        .expect("build krui-bench");
    assert!(
        status.success(),
        "cargo build -p krui-bench --bin krui-bench failed"
    );
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let bench_exe = target_dir.join(profile).join(exe_name);
    let slow = std::process::Command::new(&bench_exe)
        .arg("--allow-missing-wgpu")
        .env("KRUI_BENCH_WARMUP_FRAMES", "2")
        .env("KRUI_BENCH_MEASURED_FRAMES", "5")
        .env("KRUI_BENCH_INJECT_SLOW_US", "9000")
        .output()
        .expect("run krui-bench slow");
    let slow_stderr = String::from_utf8_lossy(&slow.stderr);
    assert!(!slow.status.success(), "expected non-zero exit on slow p99");
    assert!(
        slow_stderr.contains("exceeds frame p99 budget"),
        "expected p99 failure message, got: {slow_stderr}"
    );
    let mut miss_cmd = std::process::Command::new(&bench_exe);
    miss_cmd
        .env("KRUI_BENCH_WARMUP_FRAMES", "2")
        .env("KRUI_BENCH_MEASURED_FRAMES", "5")
        .env("KRUI_BENCH_FORCE_MISSING_WGPU", "1");
    if cfg!(debug_assertions) {
        miss_cmd.env("KRUI_BENCH_BUDGET_US", "250000");
    }
    let miss = miss_cmd.output().expect("run krui-bench missing wgpu");
    let miss_stderr = String::from_utf8_lossy(&miss.stderr);
    assert!(
        !miss.status.success(),
        "expected non-zero exit on missing wgpu"
    );
    assert!(
        miss_stderr.contains("backend is unavailable"),
        "expected missing-wgpu failure message, got: {miss_stderr}"
    );
    let mut allow_cmd = std::process::Command::new(&bench_exe);
    allow_cmd
        .arg("--allow-missing-wgpu")
        .env("KRUI_BENCH_WARMUP_FRAMES", "2")
        .env("KRUI_BENCH_MEASURED_FRAMES", "5")
        .env("KRUI_BENCH_FORCE_MISSING_WGPU", "1");
    if cfg!(debug_assertions) {
        allow_cmd.env("KRUI_BENCH_BUDGET_US", "250000");
    }
    let allow = allow_cmd
        .output()
        .expect("run krui-bench allow missing wgpu");
    assert!(
        allow.status.success(),
        "expected exit 0 with --allow-missing-wgpu: {}",
        String::from_utf8_lossy(&allow.stderr)
    );
}

#[test]
fn lint_attr_scanner_catches_cfg_attr_allow_and_review_allow() {
    let sample = "\
#[cfg_attr(all(), allow(clippy::unwrap_used))]
fn a() {}
#[cfg_attr(not(test), expect(dead_code))]
fn b() {}
#[cfg(all(test, unix))]
#[allow(dead_code)]
fn c() {}
#[cfg(any(test, not(test)))]
#[allow(dead_code)]
fn e() {}
fn d() {} // REVIEW-ALLOW: fake reason
/* REVIEW-ALLOW: block bypass */
fn f() {}
";
    let ast = syn::parse_file(sample).expect("parse synthetic source");
    let mut violations = Vec::new();
    let mut scanner = LintAttrScanner {
        path: Path::new("synthetic.rs"),
        allow_jni_unsafe_expect: false,
        jni_unsafe_expects: 0,
        violations: &mut violations,
    };
    scanner.visit_file(&ast);
    scan_review_allow_comments(Path::new("synthetic.rs"), sample, &mut violations);
    assert_eq!(violations.len(), 5, "unexpected violations: {violations:?}");
    assert!(violations.iter().any(|v| v.contains("allow")));
    assert!(violations.iter().any(|v| v.contains("expect")));
    assert!(violations.iter().any(|v| v.contains("// REVIEW-ALLOW")));
    assert!(violations.iter().any(|v| v.contains("/* REVIEW-ALLOW */")));
}

#[test]
fn lexer_scanner_ignores_string_openers_and_catches_cfg_contradiction() {
    let sample = r##"
fn safe<'a>(s: &'a str) -> &'a str { let _ = "/*"; let _ = r#"/*"#; let _ = "REVIEW-ALLOW"; let _ = ('\'', '\\', '"'); s }
fn line_bypass() {} // REVIEW-ALLOW: after string opener
/* REVIEW-ALLOW: after raw string opener */
#[cfg(all(test, not(test)))]
#[allow(dead_code)]
fn hidden_allow() {}
"##;
    let ast = syn::parse_file(sample).expect("parse sample");
    let mut violations = Vec::new();
    let mut scanner = LintAttrScanner {
        path: Path::new("synthetic.rs"),
        allow_jni_unsafe_expect: false,
        jni_unsafe_expects: 0,
        violations: &mut violations,
    };
    scanner.visit_file(&ast);
    scan_review_allow_comments(Path::new("synthetic.rs"), sample, &mut violations);
    assert_eq!(violations.len(), 3, "unexpected violations: {violations:?}");
    assert!(violations.iter().any(|v| v.contains("// REVIEW-ALLOW")));
    assert!(violations.iter().any(|v| v.contains("/* REVIEW-ALLOW */")));
    assert!(violations.iter().any(|v| v.contains("allow")));
}

#[test]
fn lint_attr_scanner_catches_unsafe_export_name_and_no_mangle() {
    let sample = r#"
#[unsafe(export_name = "evil")]
fn a() {}
#[unsafe(no_mangle)]
fn b() {}
#[no_mangle]
fn c() {}
#[export_name = "evil2"]
fn d() {}
"#;
    let ast = syn::parse_file(sample).expect("parse unsafe export sample");
    let mut violations = Vec::new();
    let mut scanner = LintAttrScanner {
        path: Path::new("synthetic.rs"),
        allow_jni_unsafe_expect: false,
        jni_unsafe_expects: 0,
        violations: &mut violations,
    };
    scanner.visit_file(&ast);
    assert_eq!(violations.len(), 4, "unexpected violations: {violations:?}");
    assert!(violations.iter().any(|v| v.contains("export_name")));
    assert!(violations.iter().any(|v| v.contains("no_mangle")));
}
