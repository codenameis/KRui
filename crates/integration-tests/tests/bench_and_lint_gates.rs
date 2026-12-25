#![cfg(test)]
#![forbid(unsafe_code)]
//! Workspace lint-inheritance, attribute-bypass, and `krui-bench` failure-injection gates.

use std::fs;
use std::path::{Path, PathBuf};
use syn::visit::{self, Visit};
use syn::Item;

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
        if in_members {
            if let Some(m) = line.strip_prefix('"').and_then(|s| s.split('"').next()) {
                members.push(m.to_string());
            }
        }
    }
    assert!(members.len() >= 20, "expected >= 20 workspace members");
    for member in members {
        let manifest = root.join(&member).join("Cargo.toml");
        let text = fs::read_to_string(&manifest).expect("read member manifest");
        assert!(
            text.contains("[lints]") && text.contains("workspace = true"),
            "{} must inherit `[lints] workspace = true`",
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
        val <= 80,
        "too-many-lines-threshold must be <= 80, got {val}"
    );
}

struct LintAttrScanner<'a> {
    path: &'a Path,
    allow_jni_unsafe_expect: bool,
    jni_unsafe_expects: usize,
    violations: &'a mut Vec<String>,
}

fn attr_is_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        if !attr.path().is_ident("cfg") {
            return false;
        }
        let mut is_test = false;
        let ok = attr
            .parse_nested_meta(|meta| {
                is_test |= meta.path.is_ident("test");
                Ok(())
            })
            .is_ok();
        ok && is_test
    })
}

impl<'ast> Visit<'ast> for LintAttrScanner<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        let attrs = match item {
            Item::Mod(m) => &m.attrs,
            Item::Fn(f) => &f.attrs,
            Item::Impl(i) => &i.attrs,
            Item::Struct(s) => &s.attrs,
            Item::Enum(e) => &e.attrs,
            _ => &[][..],
        };
        if attr_is_cfg_test(attrs) {
            return;
        }
        visit::visit_item(self, item);
    }

    fn visit_attribute(&mut self, attr: &'ast syn::Attribute) {
        let ident = attr
            .path()
            .get_ident()
            .map(std::string::ToString::to_string)
            .unwrap_or_default();
        let tokens = match &attr.meta {
            syn::Meta::List(ml) => ml.tokens.to_string(),
            _ => String::new(),
        };
        if ident == "allow" || (ident == "cfg_attr" && tokens.contains("allow(")) {
            self.violations
                .push(format!("{}: forbidden `{tokens}`", self.path.display()));
        }
        if ident == "expect" || (ident == "cfg_attr" && tokens.contains("expect(")) {
            let ok_jni = self.allow_jni_unsafe_expect && tokens.contains("unsafe_code");
            if ok_jni {
                self.jni_unsafe_expects += 1;
            } else {
                self.violations
                    .push(format!("{}: forbidden `{tokens}`", self.path.display()));
            }
        }
        visit::visit_attribute(self, attr);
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
        let ast = syn::parse_file(&src).expect("parse rs");
        let allow_jni = path.ends_with(Path::new("android-ffi/src/jni_entrypoints.rs"));
        let mut scanner = LintAttrScanner {
            path: &path,
            allow_jni_unsafe_expect: allow_jni,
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
    let status = std::process::Command::new(env!("CARGO"))
        .args(["build", "--quiet", "-p", "krui", "--bin", "krui-bench"])
        .current_dir(&root)
        .status()
        .expect("build krui-bench");
    assert!(
        status.success(),
        "cargo build -p krui --bin krui-bench failed"
    );
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    let bench_exe = root.join("target").join(profile).join(exe_name);
    let slow = std::process::Command::new(&bench_exe)
        .env("KRUI_BENCH_WARMUP_FRAMES", "2")
        .env("KRUI_BENCH_MEASURED_FRAMES", "5")
        .env("KRUI_BENCH_INJECT_SLOW_US", "9000")
        .output()
        .expect("run krui-bench slow");
    assert!(!slow.status.success(), "expected non-zero exit on slow p99");
    let miss = std::process::Command::new(&bench_exe)
        .env("KRUI_BENCH_WARMUP_FRAMES", "2")
        .env("KRUI_BENCH_MEASURED_FRAMES", "5")
        .env("KRUI_BENCH_FORCE_MISSING_WGPU", "1")
        .output()
        .expect("run krui-bench missing wgpu");
    assert!(
        !miss.status.success(),
        "expected non-zero exit on missing wgpu"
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
