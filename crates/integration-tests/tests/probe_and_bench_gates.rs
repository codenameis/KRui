#![cfg(test)]
//! Pure-Rust workspace architecture, safety, module-hygiene, and fast-path micro-budget gates.

use krui_core::{ElementRoleFlags, ViewTree};
use std::fs;
use std::path::{Path, PathBuf};
use syn::visit::{self, Visit};
use syn::Item;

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
}

struct BraceLexState {
    in_block_comment: usize,
    in_string: bool,
    in_char: bool,
    raw_hashes: Option<usize>,
}

impl BraceLexState {
    const fn new() -> Self {
        Self {
            in_block_comment: 0,
            in_string: false,
            in_char: false,
            raw_hashes: None,
        }
    }

    fn scan_line_braces(&mut self, line: &str) -> (usize, usize) {
        let b = line.as_bytes();
        let (mut i, mut opens, mut closes) = (0_usize, 0_usize, 0_usize);
        while i < b.len() {
            if self.consume_active_token(b, &mut i) {
                continue;
            }
            if b[i] == b'/' && b.get(i + 1) == Some(&b'/') {
                break;
            }
            if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
                self.in_block_comment = 1;
                i += 2;
            } else if let Some(h) = match_raw_string_start(b, i) {
                self.raw_hashes = Some(h);
                i += h + 2;
            } else if b[i] == b'"' {
                self.in_string = true;
                i += 1;
            } else if b[i] == b'\'' && is_char_literal_start(b, i) {
                self.in_char = true;
                i += 1;
            } else {
                opens += usize::from(b[i] == b'{');
                closes += usize::from(b[i] == b'}');
                i += 1;
            }
        }
        (opens, closes)
    }

    fn consume_active_token(&mut self, b: &[u8], i: &mut usize) -> bool {
        if self.in_block_comment > 0 {
            if b[*i] == b'/' && b.get(*i + 1) == Some(&b'*') {
                self.in_block_comment += 1;
                *i += 2;
            } else if b[*i] == b'*' && b.get(*i + 1) == Some(&b'/') {
                self.in_block_comment -= 1;
                *i += 2;
            } else {
                *i += 1;
            }
            return true;
        }
        if let Some(h) = self.raw_hashes {
            if b[*i] == b'"'
                && b.get(*i + 1..*i + 1 + h)
                    .is_some_and(|s| s.iter().all(|&x| x == b'#'))
            {
                self.raw_hashes = None;
                *i += 1 + h;
            } else {
                *i += 1;
            }
            return true;
        }
        if self.in_string || self.in_char {
            let term = if self.in_string { b'"' } else { b'\'' };
            if b[*i] == b'\\' {
                *i = (*i + 2).min(b.len());
            } else if b[*i] == term {
                self.in_string = false;
                self.in_char = false;
                *i += 1;
            } else {
                *i += 1;
            }
            return true;
        }
        false
    }
}

fn match_raw_string_start(b: &[u8], i: usize) -> Option<usize> {
    if b[i] != b'r' {
        return None;
    }
    let mut j = i + 1;
    while j < b.len() && b[j] == b'#' {
        j += 1;
    }
    (j < b.len() && b[j] == b'"').then_some(j - i - 1)
}

fn is_char_literal_start(b: &[u8], i: usize) -> bool {
    if i + 2 >= b.len() {
        return false;
    }
    b[i + 2] == b'\'' || (b[i + 1] == b'\\' && b.get(i + 3) == Some(&b'\''))
}

fn prod_line_count(src: &str) -> usize {
    let (mut count, mut depth) = (0_usize, 0_usize);
    let mut pending_cfg_test = false;
    let mut skip_brace_depth: Option<usize> = None;
    let mut lex = BraceLexState::new();
    for line in src.lines() {
        let trimmed = line.trim();
        let (opens, closes) = lex.scan_line_braces(line);
        let next_depth = depth.saturating_add(opens).saturating_sub(closes);
        if let Some(target_depth) = skip_brace_depth {
            depth = next_depth;
            if depth <= target_depth {
                skip_brace_depth = None;
            }
            continue;
        }
        if trimmed.starts_with("#[cfg(test)]") {
            if trimmed.contains("mod ") && opens > 0 {
                skip_brace_depth = (next_depth > depth).then_some(depth);
            } else {
                pending_cfg_test = true;
            }
            depth = next_depth;
            continue;
        }
        if pending_cfg_test {
            if trimmed.starts_with("#[") || trimmed.is_empty() {
                depth = next_depth;
                continue;
            }
            pending_cfg_test = false;
            if opens > 0 {
                skip_brace_depth = (next_depth > depth).then_some(depth);
                depth = next_depth;
                continue;
            }
        }
        depth = next_depth;
        count += 1;
    }
    count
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

fn check_android_ffi_unsafe_budget(root: &Path) {
    let lib_rs = root.join("crates/android-ffi/src/lib.rs");
    let content = fs::read_to_string(&lib_rs).expect("read android-ffi lib.rs");
    assert!(
        content.contains("deny(") && content.contains("unsafe_code"),
        "crates/android-ffi/src/lib.rs must deny(unsafe_code)"
    );
    let mut ffi_files = Vec::new();
    collect_rs_files(&root.join("crates/android-ffi/src"), &mut ffi_files);
    let mut no_mangle_count = 0usize;
    for path in ffi_files {
        let src = fs::read_to_string(&path).expect("read ffi source");
        let ast = syn::parse_file(&src).expect("parse ffi source");
        let mut counter = UnsafeAstCounter { count: 0 };
        counter.visit_file(&ast);
        assert_eq!(
            counter.count,
            0,
            "android-ffi must keep 0 `unsafe` blocks/fns/impls/traits, found {} in {}",
            counter.count,
            path.display()
        );
        no_mangle_count += src.matches("#[no_mangle]").count();
    }
    assert!(
        no_mangle_count <= 10,
        "android-ffi must expose <= 10 #[no_mangle] exports, found {no_mangle_count}"
    );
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

    check_android_ffi_unsafe_budget(&root);
    for path in root_files {
        if path.ends_with(Path::new("android-ffi/src/lib.rs")) {
            continue;
        }
        let src = fs::read_to_string(&path).expect("read crate/bin root");
        assert!(
            src.contains("#![forbid(unsafe_code)]"),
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
            if prod_lines > 450 {
                violations.push(format!(
                    "file exceeds 450 prod lines ({prod_lines}): {}",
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
