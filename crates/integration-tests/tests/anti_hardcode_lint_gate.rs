//! Static anti-hardcode hygiene gate enforcing zero theme Color::rgb overrides and zero dev paths.

#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use syn::visit::{self, Visit};
use syn::{ExprCall, ExprStruct, Item, Lit};

mod anti_hardcode_lint_gate {
    pub mod cold_permit;
}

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

fn meta_is_cfg_test(meta: &syn::Meta) -> bool {
    match meta {
        syn::Meta::Path(p) => p.is_ident("test"),
        syn::Meta::NameValue(_) => false,
        syn::Meta::List(ml) => {
            if ml.path.is_ident("not") {
                return false;
            }
            if ml.path.is_ident("all") {
                ml.parse_args_with(
                    syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
                )
                .is_ok_and(|items| {
                    items.iter().any(meta_is_cfg_test) && !items.iter().any(meta_negates_test)
                })
            } else if ml.path.is_ident("any") {
                ml.parse_args_with(
                    syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
                )
                .is_ok_and(|items| !items.is_empty() && items.iter().all(meta_is_cfg_test))
            } else {
                false
            }
        }
    }
}

fn contains_color_literal(val: &str) -> bool {
    let lower = val.to_ascii_lowercase();
    if lower.contains("rgb(")
        || lower.contains("rgba(")
        || lower.contains("hsl(")
        || lower.contains("hsla(")
    {
        return true;
    }
    let bytes = val.as_bytes();
    let mut i = 0_usize;
    while i < bytes.len() {
        if bytes[i] == b'#' {
            let prev_ident =
                i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_hexdigit() {
                j += 1;
            }
            let hex_len = j - (i + 1);
            let next_ident =
                j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_');
            if !prev_ident && !next_ident && matches!(hex_len, 3 | 4 | 6 | 8) {
                return true;
            }
            i = j;
        } else {
            i += 1;
        }
    }
    false
}

fn has_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && attr
                .parse_args::<syn::Meta>()
                .is_ok_and(|m| meta_is_cfg_test(&m))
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
        if self.check_colors
            && let syn::Expr::Path(ep) = &*node.func
        {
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
            if self.check_colors && contains_color_literal(&val) {
                self.violations.push(format!(
                    "{} embeds color literal `{val}`",
                    self.path.display()
                ));
            }
            for needle in self.needles {
                if val.contains(needle) {
                    self.violations
                        .push(format!("{} contains `{needle}`", self.path.display()));
                }
            }
        }
        visit::visit_lit(self, node);
    }

    fn visit_item_macro(&mut self, m: &'ast syn::ItemMacro) {
        if !has_cfg_test(&m.attrs) {
            visit::visit_item_macro(self, m);
        }
    }

    fn visit_expr_macro(&mut self, m: &'ast syn::ExprMacro) {
        if !has_cfg_test(&m.attrs) {
            visit::visit_expr_macro(self, m);
        }
    }

    fn visit_stmt_macro(&mut self, m: &'ast syn::StmtMacro) {
        if !has_cfg_test(&m.attrs) {
            visit::visit_stmt_macro(self, m);
        }
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.scan_macro_tokens_for_hardcodes(&mac.tokens);
        visit::visit_macro(self, mac);
    }
}

impl HardcodeAstScan<'_> {
    fn scan_macro_tokens_for_hardcodes(&mut self, tokens: &proc_macro2::TokenStream) {
        use proc_macro2::TokenTree;
        let trees: Vec<TokenTree> = tokens.clone().into_iter().collect();
        let mut i = 0_usize;
        while i < trees.len() {
            match &trees[i] {
                TokenTree::Group(g) => {
                    self.scan_macro_tokens_for_hardcodes(&g.stream());
                    i += 1;
                }
                TokenTree::Literal(lit) => {
                    if let Ok(syn::Lit::Str(ls)) = syn::parse_str::<syn::Lit>(&lit.to_string()) {
                        let val = ls.value();
                        if self.check_colors && contains_color_literal(&val) {
                            self.violations.push(format!(
                                "{} embeds macro color literal `{val}`",
                                self.path.display()
                            ));
                        }
                        for needle in self.needles {
                            if val.contains(needle) {
                                self.violations.push(format!(
                                    "{} macro contains `{needle}`",
                                    self.path.display()
                                ));
                            }
                        }
                    }
                    i += 1;
                }
                TokenTree::Ident(id) if self.check_colors => {
                    if let (
                        Some(TokenTree::Punct(p1)),
                        Some(TokenTree::Punct(p2)),
                        Some(TokenTree::Ident(method)),
                    ) = (trees.get(i + 1), trees.get(i + 2), trees.get(i + 3))
                        && p1.as_char() == ':'
                        && p2.as_char() == ':'
                        && p1.spacing() == proc_macro2::Spacing::Joint
                    {
                        let pair = format!("{id}::{method}");
                        if matches!(
                            pair.as_str(),
                            "Color::rgb" | "Color::rgba" | "Color::from_rgba8" | "theme::rgba"
                        ) {
                            self.violations.push(format!(
                                "{} calls `{pair}(...)` inside macro",
                                self.path.display()
                            ));
                        }
                    }
                    i += 1;
                }
                _ => i += 1,
            }
        }
    }
}

#[test]
fn showcase_and_ui_forbid_hardcoded_color_rgb_theme_overrides() {
    let root = krui_integration_tests::workspace_root();
    let mut files = Vec::new();
    collect_rs_files(&root.join("apps/showcase/src"), &mut files);
    collect_rs_files(&root.join("crates/ui/src"), &mut files);
    collect_rs_files(&root.join("crates/controls/src"), &mut files);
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
                if let syn::Expr::Lit(el) = side
                    && let syn::Lit::Str(ls) = &el.lit
                {
                    self.flag_if_needle("cmp literal", &ls.value());
                }
            }
        }
        visit::visit_expr_binary(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        let name = node.method.to_string();
        if matches!(
            name.as_str(),
            "starts_with" | "ends_with" | "contains" | "eq_ignore_ascii_case"
        ) {
            for arg in &node.args {
                if let syn::Expr::Lit(el) = arg
                    && let syn::Lit::Str(ls) = &el.lit
                {
                    self.flag_if_needle(&format!("method `{name}` literal"), &ls.value());
                }
            }
        }
        visit::visit_expr_method_call(self, node);
    }

    fn visit_expr_macro(&mut self, node: &'ast syn::ExprMacro) {
        if node.mac.path.is_ident("matches") {
            let tokens = node.mac.tokens.to_string();
            self.flag_if_needle("matches! macro", &tokens);
        }
        visit::visit_expr_macro(self, node);
    }
}

impl BranchSniffScan<'_> {
    fn flag_if_needle(&mut self, kind: &str, value: &str) {
        let lower = value.to_ascii_lowercase();
        if lower == "material-sans" && self.path.ends_with(Path::new("style/src/font.rs")) {
            return;
        }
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
    let excluded = ["integration-tests", "bench", "controls", "preview", "cli"];
    let mut dirs = Vec::new();
    for entry in fs::read_dir(root.join("crates"))
        .expect("read crates dir")
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().to_string();
        if excluded.contains(&name.as_str()) {
            continue;
        }
        let src_dir = entry.path().join("src");
        if src_dir.is_dir() {
            dirs.push(format!("crates/{name}/src"));
        }
    }
    dirs.push("src".to_string());
    assert!(
        dirs.len() >= 20,
        "expected >= 20 Tier-A runtime crate dirs, got {}: {dirs:?}",
        dirs.len()
    );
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
    for dir in &dirs {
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

#[test]
fn hardcode_scan_catches_hex_rgba_and_cfg_all_test_not_test() {
    let sample = r##"
#[cfg(all(test, not(test)))]
const HIDDEN: &str = "#38bdf8";
const GLASS: &str = "rgba(24, 42, 70, 0.90)";
const TOKEN: &str = "--stress-accent-obsidian";
const LABEL: &str = "item-#1";
"##;
    let ast = syn::parse_file(sample).expect("parse sample");
    let mut violations = Vec::new();
    HardcodeAstScan {
        path: Path::new("synthetic.rs"),
        check_colors: true,
        needles: &[],
        violations: &mut violations,
    }
    .visit_file(&ast);
    assert_eq!(violations.len(), 2, "unexpected violations: {violations:?}");
    assert!(violations.iter().any(|v| v.contains("#38bdf8")));
    assert!(violations.iter().any(|v| v.contains("rgba(")));
}
