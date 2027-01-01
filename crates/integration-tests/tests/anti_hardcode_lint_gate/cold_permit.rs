//! Capability-boundary AST gate restricting `ColdPermit::issue_for_cold_lane` to `cold_queue.rs`.

use crate::{collect_rs_files, has_cfg_test};
use std::fs;
use std::path::Path;
use syn::Item;
use syn::ext::IdentExt;
use syn::visit::{self, Visit};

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
