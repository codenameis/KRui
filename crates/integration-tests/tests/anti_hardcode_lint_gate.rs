//! Static anti-hardcode hygiene gate enforcing zero theme Color::rgb overrides and zero dev paths.

#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use syn::ext::IdentExt;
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
    let dirs = [
        "crates/core/src",
        "crates/css-engine/src",
        "crates/ui/src",
        "crates/winit/src",
        "crates/web-dom/src",
        "crates/kms/src",
        "crates/engine-host/src",
        "crates/bevy/src",
        "crates/renderer/src",
        "crates/layout/src",
        "crates/a11y/src",
        "crates/signals/src",
        "crates/android-ffi/src",
        "crates/text/src",
        "crates/style/src",
        "crates/ui-types/src",
        "crates/assets/src",
        "crates/scene/src",
        "crates/host-api/src",
        "crates/native/src",
        "crates/charts/src",
        "crates/ui-macros/src",
        "src",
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

fn cold_permit_item_attrs(item: &Item) -> &[syn::Attribute] {
    match item {
        Item::Mod(m) => &m.attrs,
        Item::Fn(f) => &f.attrs,
        Item::Impl(i) => &i.attrs,
        Item::Const(c) => &c.attrs,
        Item::Static(s) => &s.attrs,
        Item::Trait(t) => &t.attrs,
        Item::Struct(s) => &s.attrs,
        Item::Enum(e) => &e.attrs,
        Item::Type(t) => &t.attrs,
        Item::Use(u) => &u.attrs,
        Item::Macro(m) => &m.attrs,
        _ => &[][..],
    }
}

fn stream_has_unraw_ident(stream: proc_macro2::TokenStream, targets: &[&str]) -> bool {
    stream.into_iter().any(|tt| match tt {
        proc_macro2::TokenTree::Ident(id) => targets.iter().any(|&t| id.unraw() == t),
        proc_macro2::TokenTree::Group(g) => stream_has_unraw_ident(g.stream(), targets),
        _ => false,
    })
}

fn has_export_attr(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().segments.iter().any(|s| {
            let id = s.ident.unraw();
            id == "export_name" || id == "no_mangle"
        }) || matches!(&a.meta, syn::Meta::List(ml) if stream_has_unraw_ident(ml.tokens.clone(), &["export_name", "no_mangle"]))
    })
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ColdPermitFileKind {
    #[default]
    Other,
    TextLib,
    ColdQueue,
}

struct ColdPermitMentionScan(bool);
impl<'ast> Visit<'ast> for ColdPermitMentionScan {
    fn visit_path_segment(&mut self, seg: &'ast syn::PathSegment) {
        self.0 |= seg.ident.unraw() == "ColdPermit";
        visit::visit_path_segment(self, seg);
    }
}

fn is_simple_type_named(ty: &syn::Type, krate: &str, name: &str) -> bool {
    let syn::Type::Path(tp) = ty else {
        return false;
    };
    if tp.qself.is_some() {
        return false;
    }
    match tp.path.segments.iter().collect::<Vec<_>>().as_slice() {
        [o] => o.ident.unraw() == name && matches!(o.arguments, syn::PathArguments::None),
        [k, o] => {
            k.ident.unraw() == krate
                && o.ident.unraw() == name
                && matches!(o.arguments, syn::PathArguments::None)
        }
        _ => false,
    }
}

fn inputs_are_view_tree_and_budget(
    inputs: &syn::punctuated::Punctuated<syn::FnArg, syn::Token![,]>,
) -> bool {
    inputs.len() == 2
        && matches!(inputs.first(), Some(syn::FnArg::Typed(a)) if matches!(a.ty.as_ref(), syn::Type::Reference(r) if r.mutability.is_some() && is_simple_type_named(&r.elem, "crate", "ViewTreeInner")))
        && matches!(inputs.get(1), Some(syn::FnArg::Typed(a)) if is_simple_type_named(&a.ty, "krui_host_api", "ColdBudget"))
}

#[derive(Default)]
struct ColdPermitScan {
    kind: ColdPermitFileKind,
    fn_depth: usize,
    mod_depth: usize,
    in_allowed_fn: bool,
    allowed_hits: usize,
    violations: Vec<String>,
}

impl ColdPermitScan {
    fn new(kind: ColdPermitFileKind) -> Self {
        Self {
            kind,
            ..Self::default()
        }
    }
    fn record_hit(&mut self, ctx: &str) {
        if self.in_allowed_fn {
            self.allowed_hits += 1;
        } else {
            self.violations.push(ctx.to_owned());
        }
    }
}

impl<'ast> Visit<'ast> for ColdPermitScan {
    fn visit_item(&mut self, item: &'ast Item) {
        if has_cfg_test(cold_permit_item_attrs(item)) {
            return;
        }
        match item {
            Item::Mod(m) => {
                self.mod_depth += 1;
                visit::visit_item_mod(self, m);
                self.mod_depth -= 1;
            }
            Item::Fn(f) => {
                let mut ms = ColdPermitMentionScan(false);
                ms.visit_signature(&f.sig);
                let allowed_here = self.kind == ColdPermitFileKind::ColdQueue
                    && self.fn_depth == 0
                    && self.mod_depth == 0
                    && f.sig.ident.unraw() == "apply_cold_budget"
                    && matches!(
                        f.vis,
                        syn::Visibility::Restricted(_) | syn::Visibility::Inherited
                    )
                    && f.sig.asyncness.is_none()
                    && f.sig.abi.is_none()
                    && !has_export_attr(&f.attrs)
                    && f.sig.generics.params.is_empty()
                    && f.sig.generics.where_clause.is_none()
                    && matches!(&f.sig.output, syn::ReturnType::Type(_, ty) if is_simple_type_named(ty, "krui_host_api", "ColdOutcome"))
                    && inputs_are_view_tree_and_budget(&f.sig.inputs)
                    && !ms.0;
                let prev = self.in_allowed_fn;
                self.in_allowed_fn = allowed_here;
                self.fn_depth += 1;
                visit::visit_item_fn(self, f);
                self.fn_depth -= 1;
                self.in_allowed_fn = prev;
            }
            Item::Type(t) => {
                let mut ms = ColdPermitMentionScan(false);
                ms.visit_type(&t.ty);
                if self.kind != ColdPermitFileKind::TextLib && ms.0 {
                    self.violations
                        .push("type alias references ColdPermit".to_owned());
                }
                visit::visit_item_type(self, t);
            }
            Item::Const(_) | Item::Static(_) => {
                let prev = self.in_allowed_fn;
                self.in_allowed_fn = false;
                visit::visit_item(self, item);
                self.in_allowed_fn = prev;
            }
            _ => visit::visit_item(self, item),
        }
    }
    fn visit_use_tree(&mut self, tree: &'ast syn::UseTree) {
        if self.kind != ColdPermitFileKind::TextLib
            && let syn::UseTree::Rename(r) = tree
            && r.ident.unraw() == "ColdPermit"
        {
            self.violations
                .push("use rename aliases ColdPermit".to_owned());
        }
        visit::visit_use_tree(self, tree);
    }
    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        if has_cfg_test(&f.attrs) {
            return;
        }
        if f.sig.ident.unraw() == "issue_for_cold_lane" {
            if self.kind == ColdPermitFileKind::TextLib && self.fn_depth == 0 {
                self.allowed_hits += 1;
            } else {
                self.violations
                    .push("unexpected fn issue_for_cold_lane".to_owned());
            }
        }
        let prev = self.in_allowed_fn;
        self.in_allowed_fn = false;
        self.fn_depth += 1;
        visit::visit_impl_item_fn(self, f);
        self.fn_depth -= 1;
        self.in_allowed_fn = prev;
    }
    fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
        if has_cfg_test(&f.attrs) {
            return;
        }
        if f.sig.ident.unraw() == "issue_for_cold_lane" {
            self.violations
                .push("trait fn issue_for_cold_lane".to_owned());
        }
        let prev = self.in_allowed_fn;
        self.in_allowed_fn = false;
        self.fn_depth += 1;
        visit::visit_trait_item_fn(self, f);
        self.fn_depth -= 1;
        self.in_allowed_fn = prev;
    }
    fn visit_expr_path(&mut self, ep: &'ast syn::ExprPath) {
        if ep
            .path
            .segments
            .last()
            .is_some_and(|s| s.ident.unraw() == "issue_for_cold_lane")
        {
            self.record_hit("expr path issue_for_cold_lane");
        }
        visit::visit_expr_path(self, ep);
    }
    fn visit_attribute(&mut self, attr: &'ast syn::Attribute) {
        if let syn::Meta::List(ml) = &attr.meta
            && stream_has_unraw_ident(ml.tokens.clone(), &["issue_for_cold_lane"])
        {
            self.violations
                .push("attribute mentions issue_for_cold_lane".to_owned());
        }
        visit::visit_attribute(self, attr);
    }
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if stream_has_unraw_ident(mac.tokens.clone(), &["issue_for_cold_lane"]) {
            self.violations
                .push("macro mentions issue_for_cold_lane".to_owned());
        }
        visit::visit_macro(self, mac);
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
    fn visit_impl_item_macro(&mut self, m: &'ast syn::ImplItemMacro) {
        if !has_cfg_test(&m.attrs) {
            visit::visit_impl_item_macro(self, m);
        }
    }
    fn visit_trait_item_macro(&mut self, m: &'ast syn::TraitItemMacro) {
        if !has_cfg_test(&m.attrs) {
            visit::visit_trait_item_macro(self, m);
        }
    }
}

#[test]
fn cold_permit_constructor_restricted_to_cold_queue_ast() {
    for bypass in [
        "macro_rules! p { () => { krui_text::ColdPermit::issue_for_cold_lane() }; }",
        "fn bad() { dbg!(krui_text::ColdPermit::issue_for_cold_lane()); }",
        "pub(crate) fn mint() -> ColdPermit { ColdPermit::issue_for_cold_lane() }",
        "pub const P: ColdPermit = ColdPermit::issue_for_cold_lane();",
        "pub trait Leak { fn mint() -> ColdPermit { ColdPermit::issue_for_cold_lane() } }",
        "pub fn mint() -> ColdPermit { priv_mint() } fn priv_mint() -> ColdPermit { ColdPermit::issue_for_cold_lane() }",
        "impl Foo { pub fn mint() -> ColdPermit { ColdPermit::issue_for_cold_lane() } }",
        "type P = ColdPermit; pub(crate) fn apply_cold_budget() -> P { ColdPermit::issue_for_cold_lane() }",
        "pub(crate) fn apply_cold_budget() -> impl core::fmt::Debug { ColdPermit::issue_for_cold_lane() }",
        "pub(crate) fn apply_cold_budget(out: &mut Option<ColdPermit>) -> ColdOutcome { *out = Some(ColdPermit::issue_for_cold_lane()); ColdOutcome::default() }",
        "pub(crate) fn apply_cold_budget<F: FnOnce(ColdPermit)>(f: F) -> ColdOutcome { f(ColdPermit::issue_for_cold_lane()); ColdOutcome::default() }",
        "pub(crate) fn apply_cold_budget<F>(f: F) -> ColdOutcome where F: FnOnce(ColdPermit) { f(ColdPermit::issue_for_cold_lane()); ColdOutcome::default() }",
        "type P = ColdPermit; pub(crate) fn apply_cold_budget(out: &mut Option<P>) -> ColdOutcome { *out = Some(ColdPermit::issue_for_cold_lane()); ColdOutcome::default() }",
        "use krui_text::ColdPermit as P; pub(crate) fn apply_cold_budget(out: &mut Option<P>) -> ColdOutcome { *out = Some(ColdPermit::issue_for_cold_lane()); ColdOutcome::default() }",
        "fn bad() { let _ = krui_text::ColdPermit::r#issue_for_cold_lane(); }",
        "use krui_text::r#ColdPermit as P; pub(crate) fn apply_cold_budget(out: &mut Option<P>) -> ColdOutcome { *out = Some(ColdPermit::issue_for_cold_lane()); ColdOutcome::default() }",
        "impl S { mac!(krui_text::ColdPermit::issue_for_cold_lane()); }",
        "trait T { mac!(krui_text::ColdPermit::issue_for_cold_lane()); }",
        "#[my_attr(krui_text::ColdPermit::issue_for_cold_lane())] fn leak() {}",
        "mod inner { pub(crate) fn apply_cold_budget(inner: &mut ViewTreeInner, budget: ColdBudget) -> ColdOutcome { let _ = ColdPermit::issue_for_cold_lane(); ColdOutcome::default() } }",
        "#[unsafe(no_mangle)] pub(crate) fn apply_cold_budget(inner: &mut ViewTreeInner, budget: ColdBudget) -> ColdOutcome { let _ = ColdPermit::issue_for_cold_lane(); ColdOutcome::default() }",
        "pub(crate) async fn apply_cold_budget(inner: &mut ViewTreeInner, budget: ColdBudget) -> ColdOutcome { let _ = ColdPermit::issue_for_cold_lane(); ColdOutcome::default() }",
    ] {
        let ast = syn::parse_file(bypass).expect("parse synthetic bypass");
        let mut scan = ColdPermitScan::new(ColdPermitFileKind::ColdQueue);
        scan.visit_file(&ast);
        assert!(
            !scan.violations.is_empty(),
            "bypass must be rejected: {bypass}"
        );
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let mut files = Vec::new();
    for top in ["crates", "apps"] {
        if let Ok(entries) = fs::read_dir(root.join(top)) {
            for entry in entries.flatten() {
                let src = entry.path().join("src");
                if src.is_dir() {
                    collect_rs_files(&src, &mut files);
                }
            }
        }
    }
    collect_rs_files(&root.join("src"), &mut files);

    let mut hits = Vec::new();
    for path in files {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if !text.contains("issue_for_cold_lane") {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .expect("relative to workspace")
            .to_string_lossy()
            .replace('\\', "/");
        let kind = match rel.as_str() {
            "crates/text/src/lib.rs" => ColdPermitFileKind::TextLib,
            "crates/core/src/view_tree/cold_queue.rs" => ColdPermitFileKind::ColdQueue,
            _ => ColdPermitFileKind::Other,
        };
        let ast = syn::parse_file(&text).expect("parse source file");
        let mut scan = ColdPermitScan::new(kind);
        scan.visit_file(&ast);
        assert!(
            scan.violations.is_empty(),
            "forbidden ColdPermit::issue_for_cold_lane in {rel}: {:?}",
            scan.violations
        );
        if scan.allowed_hits > 0 {
            assert_eq!(
                scan.allowed_hits, 1,
                "expected exact 1 allowed site in {rel}, got {}",
                scan.allowed_hits
            );
            hits.push(rel);
        }
    }
    assert_eq!(hits.len(), 2, "expected exact 2 files, got {hits:?}");
}
