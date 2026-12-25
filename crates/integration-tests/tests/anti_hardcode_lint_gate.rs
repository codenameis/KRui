//! Static anti-hardcode hygiene gate enforcing zero theme Color::rgb overrides and zero dev paths.

use std::fs;
use std::path::{Path, PathBuf};
use syn::visit::{self, Visit};
use syn::{ExprCall, ExprStruct, Item, Lit};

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

fn has_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        if !attr.path().is_ident("cfg") {
            return false;
        }
        let mut is_test = false;
        let parsed = attr
            .parse_nested_meta(|meta| {
                if meta.path.is_ident("test") {
                    is_test = true;
                }
                Ok(())
            })
            .is_ok();
        parsed && is_test
    })
}

struct HardcodeAstScan<'a> {
    path: &'a Path,
    check_colors: bool,
    needles: &'a [&'a str],
    violations: &'a mut Vec<String>,
}

impl<'ast> Visit<'ast> for HardcodeAstScan<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        let attrs = match item {
            Item::Mod(m) => &m.attrs,
            Item::Fn(f) => &f.attrs,
            Item::Impl(i) => &i.attrs,
            Item::Struct(s) => &s.attrs,
            Item::Enum(e) => &e.attrs,
            Item::Const(c) => &c.attrs,
            Item::Static(s) => &s.attrs,
            _ => &[][..],
        };
        if has_cfg_test(attrs) {
            return;
        }
        visit::visit_item(self, item);
    }

    fn visit_expr_call(&mut self, node: &'ast ExprCall) {
        if self.check_colors {
            if let syn::Expr::Path(ep) = &*node.func {
                let path_s = ep
                    .path
                    .segments
                    .iter()
                    .map(|s| s.ident.to_string())
                    .collect::<Vec<_>>()
                    .join("::");
                if matches!(
                    path_s.as_str(),
                    "Color::rgb" | "Color::rgba" | "Color::from_rgba8" | "theme::rgba"
                ) || path_s.ends_with("::Color::rgb")
                    || path_s.ends_with("::Color::rgba")
                    || path_s.ends_with("::Color::from_rgba8")
                {
                    self.violations
                        .push(format!("{} calls `{path_s}(...)`", self.path.display()));
                }
            }
        }
        visit::visit_expr_call(self, node);
    }

    fn visit_expr_struct(&mut self, node: &'ast ExprStruct) {
        if self.check_colors
            && node
                .path
                .segments
                .last()
                .is_some_and(|s| s.ident == "Color")
        {
            self.violations.push(format!(
                "{} constructs `Color {{ .. }}`",
                self.path.display()
            ));
        }
        visit::visit_expr_struct(self, node);
    }

    fn visit_lit(&mut self, node: &'ast Lit) {
        if let Lit::Str(ls) = node {
            let val = ls.value();
            for needle in self.needles {
                if val.contains(needle) {
                    self.violations
                        .push(format!("{} contains `{needle}`", self.path.display()));
                }
            }
        }
        visit::visit_lit(self, node);
    }
}

#[test]
fn showcase_and_ui_forbid_hardcoded_color_rgb_theme_overrides() {
    let root = krui_integration_tests::workspace_root();
    let mut files = Vec::new();
    collect_rs_files(&root.join("apps/showcase/src"), &mut files);
    collect_rs_files(&root.join("crates/ui/src"), &mut files);
    assert!(!files.is_empty(), "expected source files to inspect");

    let mut violations = Vec::new();
    for path in files {
        let content = fs::read_to_string(&path).expect("read source file");
        let ast = syn::parse_file(&content).expect("parse source file");
        HardcodeAstScan {
            path: &path,
            check_colors: true,
            needles: &[],
            violations: &mut violations,
        }
        .visit_file(&ast);
    }
    assert!(
        violations.is_empty(),
        "hardcoded color overrides found:\n{}",
        violations.join("\n")
    );
}

#[test]
fn production_sources_forbid_developer_home_paths() {
    let root = krui_integration_tests::workspace_root();
    let mut files = Vec::new();
    collect_rs_files(&root.join("src"), &mut files);
    collect_rs_files(&root.join("apps"), &mut files);
    if let Ok(entries) = fs::read_dir(root.join("crates")) {
        for entry in entries.flatten() {
            let crate_dir = entry.path();
            if crate_dir.file_name().and_then(|n| n.to_str()) == Some("integration-tests") {
                continue;
            }
            let src_dir = crate_dir.join("src");
            if src_dir.is_dir() {
                collect_rs_files(&src_dir, &mut files);
            }
        }
    }
    assert!(!files.is_empty(), "expected production files to inspect");

    let win_back = ["C:", "\\Users\\"].concat();
    let win_fwd = ["C:", "/Users/"].concat();
    let mac_home = ["/", "Users/"].concat();
    let linux_home = ["/", "home/"].concat();
    let needles = [
        win_back.as_str(),
        win_fwd.as_str(),
        mac_home.as_str(),
        linux_home.as_str(),
    ];

    let mut violations = Vec::new();
    for path in files {
        let content = fs::read_to_string(&path).expect("read source file");
        let ast = syn::parse_file(&content).expect("parse source file");
        HardcodeAstScan {
            path: &path,
            check_colors: false,
            needles: &needles,
            violations: &mut violations,
        }
        .visit_file(&ast);
    }
    assert!(
        violations.is_empty(),
        "developer home paths found in production sources:\n{}",
        violations.join("\n")
    );
}

struct BranchSniffScan<'a> {
    path: &'a Path,
    needles: &'a [&'a str],
    violations: &'a mut Vec<String>,
}

impl<'ast> Visit<'ast> for BranchSniffScan<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        let attrs = match item {
            Item::Mod(m) => &m.attrs,
            Item::Fn(f) => &f.attrs,
            Item::Impl(i) => &i.attrs,
            Item::Struct(s) => &s.attrs,
            Item::Enum(e) => &e.attrs,
            _ => &[][..],
        };
        if has_cfg_test(attrs) {
            return;
        }
        visit::visit_item(self, item);
    }

    fn visit_pat(&mut self, pat: &'ast syn::Pat) {
        match pat {
            syn::Pat::Lit(pl) => {
                if let syn::Lit::Str(ls) = &pl.lit {
                    self.flag_if_needle("pat literal", &ls.value());
                }
            }
            syn::Pat::Path(pp) => self.flag_if_theme_preset(&pp.path),
            syn::Pat::TupleStruct(ts) => self.flag_if_theme_preset(&ts.path),
            syn::Pat::Struct(ps) => self.flag_if_theme_preset(&ps.path),
            _ => {}
        }
        visit::visit_pat(self, pat);
    }

    fn visit_expr_binary(&mut self, node: &'ast syn::ExprBinary) {
        if matches!(node.op, syn::BinOp::Eq(_) | syn::BinOp::Ne(_)) {
            for side in [&*node.left, &*node.right] {
                if let syn::Expr::Lit(el) = side {
                    if let syn::Lit::Str(ls) = &el.lit {
                        self.flag_if_needle("cmp literal", &ls.value());
                    }
                }
            }
        }
        visit::visit_expr_binary(self, node);
    }
}

impl BranchSniffScan<'_> {
    fn flag_if_needle(&mut self, kind: &str, value: &str) {
        let lower = value.to_ascii_lowercase();
        for needle in self.needles {
            if lower.contains(needle) {
                self.violations
                    .push(format!("{} {kind} `{value}`", self.path.display()));
            }
        }
    }

    fn flag_if_theme_preset(&mut self, path: &syn::Path) {
        if path.segments.iter().any(|s| s.ident == "ThemePreset") {
            self.violations
                .push(format!("{} branches on ThemePreset", self.path.display()));
        }
    }
}

#[test]
fn tier_a_runtime_crates_forbid_hardcoded_theme_or_test_sniffing_branches() {
    let root = krui_integration_tests::workspace_root();
    let dirs = [
        "crates/renderer/src",
        "crates/layout/src",
        "crates/a11y/src",
        "crates/signals/src",
        "crates/android-ffi/src",
    ];
    let needles = [
        "test_",
        "showcase",
        "demo",
        "dark-mode",
        "light-mode",
        "tailwind",
        "material",
    ];
    let mut violations = Vec::new();
    for dir in dirs {
        let mut files = Vec::new();
        collect_rs_files(&root.join(dir), &mut files);
        for path in files {
            let src = fs::read_to_string(&path).expect("read source file");
            let ast = syn::parse_file(&src).expect("parse source file");
            BranchSniffScan {
                path: &path,
                needles: &needles,
                violations: &mut violations,
            }
            .visit_file(&ast);
        }
    }
    assert!(
        violations.is_empty(),
        "hardcoded theme/test-sniffing branches found:\n{}",
        violations.join("\n")
    );
}
