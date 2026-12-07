//! Six static architectural gates enforcing the Slim `#[state_holder]` 4-layer boundary
//! across `apps/showcase`, `crates/ui`, and workspace crates.

use std::path::{Path, PathBuf};
use syn::visit::{self, Visit};
use syn::{
    Attribute, Fields, ItemEnum, ItemImpl, ItemMod, ItemStruct, ItemTrait, ItemType, UseTree,
};

const FORBIDDEN_SERVICE_IDENTS: &[&str] = &[
    "Signal",
    "ReadSignal",
    "Computed",
    "Effect",
    "AsyncQuery",
    "AsyncCommand",
    "AsyncWatch",
    "Element",
    "ViewTree",
    "winit",
    "wgpu",
    "web_sys",
    "krui_ui",
    "krui_preview",
    "krui_winit",
    "krui_core",
];

const SHOWCASE_MAX_FILE_LINES: usize = 500;
const SHOWCASE_MAX_FN_LINES: usize = 60;

pub(super) fn verify_all_six_static_gates(root: &Path) {
    let mut violations = Vec::new();
    check_gate1_no_legacy_state(root, &mut violations);
    check_gate2_ui_pure_components(root, &mut violations);
    check_gate3_slim_state_holders(root, &mut violations);
    check_gate4_showcase_private_state_mods(root, &mut violations);
    check_gate5_showcase_services_purity(root, &mut violations);
    check_gate6_showcase_cleanliness(root, &mut violations);
    assert!(
        violations.is_empty(),
        "Slim #[state_holder] static architectural gate(s) failed:\n{}",
        violations.join("\n")
    );
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !matches!(name, "target" | "node_modules" | ".git") {
                collect_rs_files(&path, out);
            }
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn collect_src_dirs(parent: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let src = entry.path().join("src");
        if src.is_dir() {
            out.push(src);
        }
    }
}

fn rel_display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn parse_ast(root: &Path, path: &Path) -> (String, syn::File) {
    let raw = std::fs::read_to_string(path).expect("read rust source file");
    let ast = syn::parse_file(&raw)
        .unwrap_or_else(|e| panic!("parse AST `{}`: {e}", rel_display(root, path)));
    (raw, ast)
}

fn is_attr_named(attr: &Attribute, name: &str) -> bool {
    attr.path()
        .segments
        .last()
        .is_some_and(|seg| seg.ident == name)
}

struct LegacyIdentVisitor<'a> {
    rel: &'a str,
    violations: &'a mut Vec<String>,
}

impl<'ast> Visit<'ast> for LegacyIdentVisitor<'_> {
    fn visit_ident(&mut self, ident: &'ast syn::Ident) {
        if ident == "ShowcaseState" || ident == "FromAppState" {
            self.violations.push(format!(
                "[Gate 1] legacy identifier `{ident}` in `{}`",
                self.rel
            ));
        }
    }
}

struct LegacyDefVisitor<'a> {
    rel: &'a str,
    violations: &'a mut Vec<String>,
}

impl LegacyDefVisitor<'_> {
    fn is_forbidden_def(&self, ident: &syn::Ident) -> bool {
        ident == "ShowcaseState"
            || (ident == "FromAppState" && self.rel != "crates/patterns/src/mvvm.rs")
    }
}

impl<'ast> Visit<'ast> for LegacyDefVisitor<'_> {
    fn visit_item_struct(&mut self, i: &'ast ItemStruct) {
        if self.is_forbidden_def(&i.ident) {
            self.violations.push(format!(
                "[Gate 1] legacy struct `{}` in `{}`",
                i.ident, self.rel
            ));
        }
        visit::visit_item_struct(self, i);
    }

    fn visit_item_enum(&mut self, i: &'ast ItemEnum) {
        if self.is_forbidden_def(&i.ident) {
            self.violations.push(format!(
                "[Gate 1] legacy enum `{}` in `{}`",
                i.ident, self.rel
            ));
        }
        visit::visit_item_enum(self, i);
    }

    fn visit_item_trait(&mut self, i: &'ast ItemTrait) {
        if self.is_forbidden_def(&i.ident) {
            self.violations.push(format!(
                "[Gate 1] legacy trait `{}` in `{}`",
                i.ident, self.rel
            ));
        }
        visit::visit_item_trait(self, i);
    }

    fn visit_item_type(&mut self, i: &'ast ItemType) {
        if self.is_forbidden_def(&i.ident) {
            self.violations.push(format!(
                "[Gate 1] legacy type alias `{}` in `{}`",
                i.ident, self.rel
            ));
        }
        visit::visit_item_type(self, i);
    }
}

fn check_gate1_no_legacy_state(root: &Path, violations: &mut Vec<String>) {
    if root.join("apps/showcase/src/state").exists() {
        violations.push("[Gate 1] legacy directory `apps/showcase/src/state` exists".to_string());
    }
    let mut showcase_files = Vec::new();
    collect_rs_files(&root.join("apps/showcase/src"), &mut showcase_files);
    for path in showcase_files {
        let rel = rel_display(root, &path);
        let (_, ast) = parse_ast(root, &path);
        LegacyIdentVisitor {
            rel: &rel,
            violations,
        }
        .visit_file(&ast);
    }
    let mut crate_srcs = Vec::new();
    collect_src_dirs(&root.join("crates"), &mut crate_srcs);
    for dir in crate_srcs {
        let mut files = Vec::new();
        collect_rs_files(&dir, &mut files);
        for path in files {
            let rel = rel_display(root, &path);
            let (_, ast) = parse_ast(root, &path);
            LegacyDefVisitor {
                rel: &rel,
                violations,
            }
            .visit_file(&ast);
        }
    }
}

struct UiAttrVisitor<'a> {
    rel: &'a str,
    violations: &'a mut Vec<String>,
}

impl<'ast> Visit<'ast> for UiAttrVisitor<'_> {
    fn visit_attribute(&mut self, attr: &'ast Attribute) {
        if is_attr_named(attr, "state_holder") {
            self.violations.push(format!(
                "[Gate 2] `crates/ui` must not contain `#[state_holder]`: `{}`",
                self.rel
            ));
        }
        visit::visit_attribute(self, attr);
    }
}

fn check_gate2_ui_pure_components(root: &Path, violations: &mut Vec<String>) {
    let mut ui_files = Vec::new();
    collect_rs_files(&root.join("crates/ui/src"), &mut ui_files);
    for path in ui_files {
        let rel = rel_display(root, &path);
        if path.file_name().and_then(|n| n.to_str()) == Some("mod.rs") {
            violations.push(format!(
                "[Gate 2] forbidden `mod.rs` under `crates/ui/src`: `{rel}`"
            ));
        }
        let (_, ast) = parse_ast(root, &path);
        UiAttrVisitor {
            rel: &rel,
            violations,
        }
        .visit_file(&ast);
    }
}

struct StateHolderVisitor<'a> {
    rel: &'a str,
    violations: &'a mut Vec<String>,
}

impl<'ast> Visit<'ast> for StateHolderVisitor<'_> {
    fn visit_item_impl(&mut self, item: &'ast ItemImpl) {
        if item.attrs.iter().any(|a| is_attr_named(a, "state_holder")) {
            self.violations.push(format!(
                "[Gate 3] legacy `#[state_holder] impl` forbidden in `{}`",
                self.rel
            ));
        }
        visit::visit_item_impl(self, item);
    }

    fn visit_item_struct(&mut self, item: &'ast ItemStruct) {
        if item.attrs.iter().any(|a| is_attr_named(a, "state_holder")) {
            check_state_holder_fields(item, self.rel, self.violations);
        }
        visit::visit_item_struct(self, item);
    }
}

fn check_state_holder_fields(item: &ItemStruct, rel: &str, violations: &mut Vec<String>) {
    let Fields::Named(named) = &item.fields else {
        violations.push(format!(
            "[Gate 3] `#[state_holder] struct {}` in `{rel}` must use named fields",
            item.ident
        ));
        return;
    };
    let pub_count = named
        .named
        .iter()
        .filter(|f| matches!(f.vis, syn::Visibility::Public(_)))
        .count();
    let non_pub_count = named.named.len().saturating_sub(pub_count);
    if pub_count > 6 || non_pub_count > 1 {
        violations.push(format!(
            "[Gate 3] `{}` in `{rel}` exceeds field limits (pub={pub_count} <= 6, non_pub={non_pub_count} <= 1)",
            item.ident
        ));
    }
}

fn check_gate3_slim_state_holders(root: &Path, violations: &mut Vec<String>) {
    let mut src_dirs = Vec::new();
    collect_src_dirs(&root.join("crates"), &mut src_dirs);
    collect_src_dirs(&root.join("apps"), &mut src_dirs);
    for dir in src_dirs {
        let mut files = Vec::new();
        collect_rs_files(&dir, &mut files);
        for path in files {
            let rel = rel_display(root, &path);
            let (_, ast) = parse_ast(root, &path);
            StateHolderVisitor {
                rel: &rel,
                violations,
            }
            .visit_file(&ast);
        }
    }
}

struct PrivateStateModVisitor<'a> {
    rel: &'a str,
    violations: &'a mut Vec<String>,
}

impl<'ast> Visit<'ast> for PrivateStateModVisitor<'_> {
    fn visit_item_mod(&mut self, item: &'ast ItemMod) {
        if item.ident == "state" && !matches!(item.vis, syn::Visibility::Inherited) {
            self.violations.push(format!(
                "[Gate 4] `mod state` in `{}` must have inherited (private) visibility",
                self.rel
            ));
        }
        visit::visit_item_mod(self, item);
    }
}

fn check_gate4_showcase_private_state_mods(root: &Path, violations: &mut Vec<String>) {
    let mut files = Vec::new();
    collect_rs_files(&root.join("apps/showcase/src/features"), &mut files);
    for path in files {
        if path.file_name().and_then(|n| n.to_str()) != Some("mod.rs") {
            continue;
        }
        let rel = rel_display(root, &path);
        let (_, ast) = parse_ast(root, &path);
        PrivateStateModVisitor {
            rel: &rel,
            violations,
        }
        .visit_file(&ast);
    }
}

struct ServicePurityVisitor<'a> {
    rel: &'a str,
    violations: &'a mut Vec<String>,
}

impl ServicePurityVisitor<'_> {
    fn check_ident(&mut self, ident: &syn::Ident, context: &str) {
        let name = ident.to_string();
        if FORBIDDEN_SERVICE_IDENTS.contains(&name.as_str()) {
            self.violations.push(format!(
                "[Gate 5] services layer `{}` references forbidden `{name}` in {context}",
                self.rel
            ));
        }
    }

    fn scan_use_tree(&mut self, tree: &UseTree) {
        match tree {
            UseTree::Path(p) => {
                self.check_ident(&p.ident, "use path");
                self.scan_use_tree(&p.tree);
            }
            UseTree::Name(n) => self.check_ident(&n.ident, "use name"),
            UseTree::Rename(r) => self.check_ident(&r.ident, "use rename"),
            UseTree::Glob(_) => {}
            UseTree::Group(g) => {
                for item in &g.items {
                    self.scan_use_tree(item);
                }
            }
        }
    }
}

impl<'ast> Visit<'ast> for ServicePurityVisitor<'_> {
    fn visit_attribute(&mut self, attr: &'ast Attribute) {
        if is_attr_named(attr, "state_holder") || is_attr_named(attr, "component") {
            self.violations.push(format!(
                "[Gate 5] services layer `{}` must not use UI/reactive attributes",
                self.rel
            ));
        }
        visit::visit_attribute(self, attr);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        self.scan_use_tree(&item.tree);
        visit::visit_item_use(self, item);
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        for seg in &path.segments {
            self.check_ident(&seg.ident, "type/expr path");
        }
        visit::visit_path(self, path);
    }
}

fn check_gate5_showcase_services_purity(root: &Path, violations: &mut Vec<String>) {
    let mut files = Vec::new();
    collect_rs_files(&root.join("apps/showcase/src/services"), &mut files);
    for path in files {
        let rel = rel_display(root, &path);
        let (_, ast) = parse_ast(root, &path);
        ServicePurityVisitor {
            rel: &rel,
            violations,
        }
        .visit_file(&ast);
    }
}

fn check_gate6_showcase_cleanliness(root: &Path, violations: &mut Vec<String>) {
    let mut files = Vec::new();
    collect_rs_files(&root.join("apps/showcase/src"), &mut files);
    for path in files {
        let rel = rel_display(root, &path);
        let raw = std::fs::read_to_string(&path).expect("read showcase rs");
        let normalized = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if normalized.contains("Rc<dyn Fn") || normalized.contains(".set_theme(") {
            violations.push(format!(
                "[Gate 6] forbidden `Rc<dyn Fn` or `.set_theme(` in `{rel}`"
            ));
        }
        let lines: Vec<&str> = raw.lines().collect();
        if lines.len() > SHOWCASE_MAX_FILE_LINES {
            violations.push(format!(
                "[Gate 6] `{rel}` has {} lines (limit <= {SHOWCASE_MAX_FILE_LINES})",
                lines.len()
            ));
        }
        check_fn_lengths_max60(&rel, &lines, violations);
    }
}

fn check_fn_lengths_max60(rel: &str, lines: &[&str], violations: &mut Vec<String>) {
    let (mut in_fn, mut fn_start, mut depth, mut seen_brace) = (false, 0_usize, 0_i32, false);
    for (idx, &raw_line) in lines.iter().enumerate() {
        let trimmed = raw_line.trim_start();
        if !in_fn && is_rust_fn_header(trimmed) {
            in_fn = true;
            fn_start = idx + 1;
            depth = 0;
            seen_brace = false;
        }
        if !in_fn {
            continue;
        }
        let (opens, closes, ends_semi) = count_code_braces(raw_line);
        if opens > 0 {
            seen_brace = true;
        }
        depth += opens - closes;
        if seen_brace && depth <= 0 {
            let fn_len = (idx + 1) - fn_start + 1;
            if fn_len > SHOWCASE_MAX_FN_LINES {
                violations.push(format!(
                    "[Gate 6] function at `{rel}:{fn_start}` has {fn_len} lines (limit <= {SHOWCASE_MAX_FN_LINES})"
                ));
            }
            in_fn = false;
        } else if !seen_brace && ends_semi {
            in_fn = false;
        }
    }
}

fn is_rust_fn_header(mut s: &str) -> bool {
    if s.starts_with("//") || s.starts_with('#') {
        return false;
    }
    if let Some(rest) = s.strip_prefix("pub") {
        let after = if rest.starts_with('(') {
            rest.split_once(')').map(|x| x.1.trim_start()).unwrap_or("")
        } else if rest.starts_with(char::is_whitespace) {
            rest.trim_start()
        } else {
            return false;
        };
        s = after;
    }
    for kw in ["default ", "async ", "unsafe ", "const "] {
        s = s.strip_prefix(kw).map(str::trim_start).unwrap_or(s);
    }
    s.starts_with("fn ")
}

fn count_code_braces(raw: &str) -> (i32, i32, bool) {
    let code = raw.split("//").next().unwrap_or("");
    let opens = code.bytes().filter(|&b| b == b'{').count() as i32;
    let closes = code.bytes().filter(|&b| b == b'}').count() as i32;
    let ends_semi = code.trim_end().ends_with(';');
    (opens, closes, ends_semi)
}
