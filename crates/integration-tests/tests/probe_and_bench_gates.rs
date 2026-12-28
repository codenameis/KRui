#![cfg(test)]
//! Pure-Rust workspace architecture, safety, module-hygiene, and fast-path micro-budget gates.

use krui_core::{ElementRoleFlags, ViewTree};
use std::fs;
use std::path::{Path, PathBuf};
use syn::Item;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

struct UnsafeAstCounter {
    count: usize,
}

impl<'ast> Visit<'ast> for UnsafeAstCounter {
    fn visit_expr_unsafe(&mut self, node: &'ast syn::ExprUnsafe) {
        self.count += 1;
        visit::visit_expr_unsafe(self, node);
    }

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        if node.sig.unsafety.is_some() {
            self.count += 1;
        }
        visit::visit_item_fn(self, node);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        if node.sig.unsafety.is_some() {
            self.count += 1;
        }
        visit::visit_impl_item_fn(self, node);
    }

    fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
        if node.unsafety.is_some() {
            self.count += 1;
        }
        visit::visit_item_impl(self, node);
    }

    fn visit_item_trait(&mut self, node: &'ast syn::ItemTrait) {
        if node.unsafety.is_some() {
            self.count += 1;
        }
        visit::visit_item_trait(self, node);
    }

    fn visit_item_foreign_mod(&mut self, node: &'ast syn::ItemForeignMod) {
        self.count += 1;
        visit::visit_item_foreign_mod(self, node);
    }

    fn visit_item_union(&mut self, node: &'ast syn::ItemUnion) {
        self.count += 1;
        visit::visit_item_union(self, node);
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

fn has_cfg_test_attr(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && attr
                .parse_args::<syn::Meta>()
                .is_ok_and(|m| meta_is_cfg_test(&m))
    })
}

struct CfgTestLineExcluder<'a> {
    excluded: &'a mut [bool],
}

impl CfgTestLineExcluder<'_> {
    fn mark_item(&mut self, attrs: &[syn::Attribute], span: proc_macro2::Span) {
        let start = attrs
            .iter()
            .map(|a| a.span().start().line)
            .fold(span.start().line, usize::min);
        let end = span.end().line;
        let max_idx = self.excluded.len().saturating_sub(1);
        let lo = start.max(1);
        let hi = end.min(max_idx);
        if lo <= hi {
            self.excluded[lo..=hi].fill(true);
        }
    }
}

impl<'ast> Visit<'ast> for CfgTestLineExcluder<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        let attrs = match item {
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
            _ => &[][..],
        };
        if has_cfg_test_attr(attrs) {
            self.mark_item(attrs, item.span());
            return;
        }
        visit::visit_item(self, item);
    }
}

fn prod_line_count(src: &str) -> usize {
    let total_lines = src.lines().count();
    let Ok(ast) = syn::parse_file(src) else {
        return total_lines;
    };
    let mut excluded = vec![false; total_lines + 1];
    CfgTestLineExcluder {
        excluded: &mut excluded,
    }
    .visit_file(&ast);
    let excluded_count = excluded.iter().skip(1).filter(|&&flag| flag).count();
    total_lines.saturating_sub(excluded_count)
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

fn meta_lists_unsafe_code(meta: &syn::Meta, lint_macro: &str) -> bool {
    let syn::Meta::List(ml) = meta else {
        return false;
    };
    if !ml.path.is_ident(lint_macro) {
        return false;
    }
    ml.parse_args_with(syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated)
        .is_ok_and(|args| {
            args.iter()
                .any(|m| matches!(m, syn::Meta::Path(p) if p.is_ident("unsafe_code")))
        })
}

fn has_inner_unsafe_lint(src: &str, lint_macro: &str) -> bool {
    let Ok(ast) = syn::parse_file(src) else {
        return false;
    };
    ast.attrs.iter().any(|attr| {
        matches!(attr.style, syn::AttrStyle::Inner(_))
            && meta_lists_unsafe_code(&attr.meta, lint_macro)
    })
}

struct ExportAttrAstCounter {
    count: usize,
}

impl ExportAttrAstCounter {
    fn count_meta(&mut self, meta: &syn::Meta) {
        let p = meta.path();
        if p.is_ident("no_mangle") || p.is_ident("export_name") {
            self.count += 1;
            return;
        }
        if p.is_ident("unsafe") {
            if let syn::Meta::List(ml) = meta
                && let Ok(args) = ml.parse_args_with(
                    syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
                )
            {
                for inner in &args {
                    self.count_meta(inner);
                }
            }
        } else if p.is_ident("cfg_attr")
            && let syn::Meta::List(ml) = meta
            && let Ok(args) = ml.parse_args_with(
                syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
            )
        {
            for inner in args.iter().skip(1) {
                self.count_meta(inner);
            }
        }
    }
}

impl<'ast> Visit<'ast> for ExportAttrAstCounter {
    fn visit_item(&mut self, item: &'ast Item) {
        let attrs = match item {
            Item::Mod(m) => &m.attrs,
            Item::Fn(f) => &f.attrs,
            Item::Static(s) => &s.attrs,
            _ => &[][..],
        };
        if has_cfg_test_attr(attrs) {
            return;
        }
        visit::visit_item(self, item);
    }

    fn visit_attribute(&mut self, attr: &'ast syn::Attribute) {
        self.count_meta(&attr.meta);
        visit::visit_attribute(self, attr);
    }
}

const SANCTIONED_UNSAFE_SHELLS: &[(&str, usize, usize)] = &[
    // (crate_dir_name, max_unsafe_blocks, max_exports)
    ("android-ffi", 0, 10),
    ("shell-ios", 0, 10),
];

fn is_sanctioned_unsafe_lib_root(path: &Path) -> bool {
    SANCTIONED_UNSAFE_SHELLS
        .iter()
        .any(|(name, _, _)| path.ends_with(Path::new(&format!("{name}/src/lib.rs"))))
}

fn check_sanctioned_unsafe_shells(root: &Path) {
    for &(name, max_unsafe_blocks, max_exports) in SANCTIONED_UNSAFE_SHELLS {
        let crate_dir = root.join("crates").join(name);
        let lib_rs = crate_dir.join("src/lib.rs");
        if !lib_rs.is_file() {
            continue;
        }
        let content = fs::read_to_string(&lib_rs).expect("read sanctioned shell lib.rs");
        assert!(
            has_inner_unsafe_lint(&content, "deny"),
            "{} must declare `#![deny(unsafe_code)]`",
            lib_rs.display()
        );
        let mut ffi_files = Vec::new();
        collect_rs_files(&crate_dir.join("src"), &mut ffi_files);
        let mut unsafe_count = 0usize;
        let mut export_count = 0usize;
        for path in ffi_files {
            let src = fs::read_to_string(&path).expect("read sanctioned shell source");
            let ast = syn::parse_file(&src).expect("parse sanctioned shell source");
            let mut counter = UnsafeAstCounter { count: 0 };
            counter.visit_file(&ast);
            unsafe_count += counter.count;
            let mut exports = ExportAttrAstCounter { count: 0 };
            exports.visit_file(&ast);
            export_count += exports.count;
        }
        assert!(
            unsafe_count <= max_unsafe_blocks,
            "{name} must keep <= {max_unsafe_blocks} `unsafe` items/blocks, found {unsafe_count}"
        );
        assert!(
            export_count <= max_exports,
            "{name} must expose <= {max_exports} exported symbols, found {export_count}"
        );
    }
}

fn collect_root_targets(dir: &Path, out: &mut Vec<PathBuf>) {
    for rel in ["src/lib.rs", "src/main.rs"] {
        let p = dir.join(rel);
        if p.is_file() {
            out.push(p);
        }
    }
    if let Ok(bins) = fs::read_dir(dir.join("src/bin")) {
        for bin in bins.flatten() {
            let main_rs = bin.path().join("main.rs");
            if main_rs.is_file() {
                out.push(main_rs);
            }
        }
    }
}

#[test]
fn crate_roots_enforce_unsafe_policy() {
    let root = krui_integration_tests::workspace_root();
    let mut root_files = Vec::new();
    collect_root_targets(&root, &mut root_files);
    for group in ["crates", "apps"] {
        if let Ok(entries) = fs::read_dir(root.join(group)) {
            for entry in entries.flatten() {
                collect_root_targets(&entry.path(), &mut root_files);
            }
        }
    }
    assert!(
        root_files.len() >= 20,
        "expected workspace lib and bin roots, found {}",
        root_files.len()
    );

    check_sanctioned_unsafe_shells(&root);
    for path in root_files {
        if is_sanctioned_unsafe_lib_root(&path) {
            continue;
        }
        let src = fs::read_to_string(&path).expect("read crate/bin root");
        assert!(
            has_inner_unsafe_lint(&src, "forbid"),
            "{} must declare `#![forbid(unsafe_code)]`",
            path.display()
        );
    }
}

#[test]
fn workspace_enforces_module_naming_and_file_line_budget() {
    let root = krui_integration_tests::workspace_root();
    let mut files = Vec::new();
    collect_rs_files(&root.join("src"), &mut files);
    collect_rs_files(&root.join("apps"), &mut files);
    collect_rs_files(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "expected workspace .rs files");

    let forbidden = [
        "mod.rs",
        "utils.rs",
        "helpers.rs",
        "common.rs",
        "manager.rs",
        "types.rs",
        "errors.rs",
        "traits.rs",
        "constants.rs",
        "misc.rs",
    ];
    let forbidden_suffixes = [
        "_helpers.rs",
        "_utils.rs",
        "_types.rs",
        "_traits.rs",
        "_extras.rs",
        "_misc.rs",
        "_data.rs",
    ];
    let mut violations = Vec::new();
    for path in files {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if forbidden.contains(&name) || forbidden_suffixes.iter().any(|suf| name.ends_with(suf)) {
            violations.push(format!("forbidden module file: {}", path.display()));
        }
        let src = fs::read_to_string(&path).expect("read rs file");
        if src
            .lines()
            .any(|l| l.trim_start().starts_with(concat!("#[", "path")))
        {
            violations.push(format!("forbidden #[path] split: {}", path.display()));
        }
        let line_count = src.lines().count();
        if line_count > 800 {
            violations.push(format!(
                "file exceeds 800 total lines ({line_count}): {}",
                path.display()
            ));
        }
        let is_non_prod = path.components().any(|c| {
            matches!(
                c.as_os_str().to_str(),
                Some("tests" | "benches" | "examples")
            )
        });
        if !is_non_prod {
            let prod_lines = prod_line_count(&src);
            if prod_lines > 800 {
                violations.push(format!(
                    "file exceeds 800 prod lines ({prod_lines}): {}",
                    path.display()
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "module/size hygiene violations:\n{}",
        violations.join("\n")
    );
}

#[test]
fn view_tree_inner_remains_slim_with_no_extra_pub_mods() {
    let root = krui_integration_tests::workspace_root();
    let path = root.join("crates/core/src/view_tree.rs");
    let src = fs::read_to_string(&path).expect("read view_tree.rs");
    let ast = syn::parse_file(&src).expect("parse view_tree.rs");

    let mut found_inner = false;
    let mut pub_mods = Vec::new();
    for item in &ast.items {
        match item {
            Item::Struct(st) if st.ident == "ViewTreeInner" => {
                found_inner = true;
                let count = st.fields.len();
                assert!(
                    count <= 8,
                    "ViewTreeInner must stay <= 8 fields, found {count}"
                );
            }
            Item::Mod(m) if matches!(m.vis, syn::Visibility::Public(_)) => {
                pub_mods.push(m.ident.to_string());
            }
            _ => {}
        }
    }
    assert!(found_inner, "expected struct ViewTreeInner in view_tree.rs");
    for name in pub_mods {
        assert_eq!(
            name, "static_ir",
            "view_tree.rs may expose at most `pub mod static_ir`, found `pub mod {name}`"
        );
    }
}

#[test]
fn steady_state_view_tree_rebuild_performs_zero_relayouts() {
    let mut tree = ViewTree::new();
    tree.add_author_stylesheet(
        ".shell { display: flex; width: 320px; height: 120px; } .tile { width: 80px; height: 40px; }",
    );
    let shell = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
    tree.set_element_classes(shell, &["shell"]);
    let tile = tree.create_element_node(Some(shell), "div", None, None, ElementRoleFlags::NONE);
    tree.set_element_classes(tile, &["tile"]);

    let (_initial_scene, initial_relayout) = tree.build_paint_scene(640, 480);
    assert!(initial_relayout, "initial mount must run layout once");
    let (_steady_scene, steady_relayout) = tree.build_paint_scene(640, 480);
    assert!(
        !steady_relayout,
        "steady-state rebuild with unchanged layout must skip relayout"
    );
}

#[test]
fn prod_line_count_ignores_braces_in_strings_and_comments() {
    let sample = [
        "pub fn alpha() -> &'static str { \"{\" }",
        "#[cfg(test)]",
        "mod tests {",
        "    #[test]",
        "    fn t() {",
        "        let _s = \"}}}}\";",
        "        let _r = r#\"}}}\"#;",
        "        let _c = '}';",
        "        // }}",
        "        /* /* }} */ }} */",
        "    }",
        "}",
        "pub fn beta() -> u32 { 42 }",
    ]
    .join("\n");
    assert_eq!(prod_line_count(&sample), 2);
}

#[test]
fn prod_line_count_handles_unicode_escapes_and_cfg_all_test() {
    let sample = [
        "pub fn glyph() -> (char, char) { ('한', '\\u{7b}') }",
        "#[cfg(all(test, feature = \"x\"))]",
        "mod tests {",
        "    #[test]",
        "    fn t() { let _c = '\\u{7d}'; }",
        "}",
        "#[cfg(not(test))]",
        "pub fn kept() -> u32 { 7 }",
        "#[cfg(any(test, not(test)))]",
        "pub fn prod_fn() -> u32 { 9 }",
    ]
    .join("\n");
    assert_eq!(prod_line_count(&sample), 5);
}

#[test]
fn unsafe_and_export_ast_checks_reject_comments_and_count_unsafe_no_mangle() {
    assert!(!has_inner_unsafe_lint(
        "// #![forbid(unsafe_code)]\npub fn f() {}",
        "forbid"
    ));
    assert!(has_inner_unsafe_lint(
        "#![forbid(unsafe_code)]\npub fn f() {}",
        "forbid"
    ));
    assert!(has_inner_unsafe_lint(
        "#![deny(missing_docs, unsafe_code)]\npub fn f() {}",
        "deny"
    ));
    let sample = r#"
#[unsafe(no_mangle)]
pub extern "C" fn a() {}
#[unsafe(export_name = "b")]
pub extern "C" fn b_impl() {}
#[cfg_attr(all(), no_mangle)]
pub extern "C" fn c() {}
"#;
    let ast = syn::parse_file(sample).expect("parse sample");
    let mut counter = ExportAttrAstCounter { count: 0 };
    counter.visit_file(&ast);
    assert_eq!(counter.count, 3);
}
