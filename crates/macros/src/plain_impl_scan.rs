//! Static scanner for sibling `state.rs` plain `impl` blocks in `include_krui!`.
//!
//! Discovers every `pub fn(&self, ...)` on `#[state_holder]` structs so live hot-patch reloads
//! never fail with `UnknownMethod` when rebinding to previously unreferenced actions, and
//! rejects `.krui` template calls targeting `&mut self` methods at compile time.

use krui_compiler::{visit_nodes_template_exprs, CompiledDocument, CompiledNode, TemplateExpr};
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{format_ident, quote};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use syn::{FnArg, ImplItem, Item, Pat, Type, Visibility};

#[derive(Clone, Debug)]
pub(crate) struct ScannedMethod {
    pub(crate) name: String,
    pub(crate) arg_count: usize,
    pub(crate) is_mut_self: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ScannedHolder {
    pub(crate) name: String,
    pub(crate) pub_fields: Vec<String>,
    pub(crate) methods: Vec<ScannedMethod>,
}

#[derive(Clone, Debug)]
pub(crate) struct ScannedStateFile {
    pub(crate) path: PathBuf,
    pub(crate) holders: Vec<ScannedHolder>,
}

impl ScannedStateFile {
    /// Finds a matching [`ScannedHolder`] for a template root variable name such as `state`.
    pub(crate) fn match_holder_for_root<'a>(
        &'a self,
        root_ident: &str,
        roots: &[CompiledNode],
    ) -> Option<&'a ScannedHolder> {
        let accesses = collect_root_member_accesses(roots);
        let members = accesses.get(root_ident);
        let mut best: Option<(usize, &ScannedHolder)> = None;
        for holder in &self.holders {
            let mut score = 0usize;
            if let Some(mset) = members {
                for m in mset {
                    if holder.pub_fields.iter().any(|f| f == m)
                        || holder.methods.iter().any(|mtd| mtd.name == *m)
                    {
                        score += 1;
                    }
                }
            }
            if score > 0 && best.is_none_or(|(b, _)| score > b) {
                best = Some((score, holder));
            }
        }
        if let Some((_, holder)) = best {
            return Some(holder);
        }
        if self.holders.len() == 1 && root_ident == "state" && accesses.contains_key(root_ident) {
            return self.holders.first();
        }
        None
    }

    /// Finds the scanned non-mut parameter count for `(root_ident, method_name)` if uniquely matched.
    pub(crate) fn find_method_arity(
        &self,
        root_ident: &str,
        method_name: &str,
        roots: &[CompiledNode],
    ) -> Option<usize> {
        if let Some(holder) = self.match_holder_for_root(root_ident, roots) {
            return holder
                .methods
                .iter()
                .find(|m| !m.is_mut_self && m.name == method_name)
                .map(|m| m.arg_count);
        }
        None
    }
}

/// Scans a sibling `state.rs` or `<stem>_state.rs` next to `krui_path`, returning `Ok(None)` if absent.
pub(crate) fn scan_sibling_state_file(
    krui_path: &Path,
    span: Span,
) -> Result<Option<ScannedStateFile>, syn::Error> {
    let Some(dir) = krui_path.parent() else {
        return Ok(None);
    };
    let Some(state_path) = resolve_candidate_state_path(dir, krui_path) else {
        return Ok(None);
    };
    let src = std::fs::read_to_string(&state_path).map_err(|e| {
        syn::Error::new(
            span,
            format!(
                "Failed to read sibling state file `{}`: {e}",
                state_path.display()
            ),
        )
    })?;
    let ast = syn::parse_file(&src).map_err(|e| {
        syn::Error::new(
            span,
            format!(
                "Failed to parse sibling state file `{}`: {e}",
                state_path.display()
            ),
        )
    })?;
    let mut holders: Vec<ScannedHolder> = Vec::new();
    let mut impl_methods: HashMap<String, Vec<ScannedMethod>> = HashMap::new();
    collect_from_items(&ast.items, &mut holders, &mut impl_methods);
    if holders.is_empty() {
        for (name, methods) in impl_methods {
            holders.push(ScannedHolder {
                name,
                pub_fields: Vec::new(),
                methods,
            });
        }
    } else {
        for holder in &mut holders {
            if let Some(methods) = impl_methods.remove(&holder.name) {
                holder.methods = methods;
            }
        }
    }
    Ok(Some(ScannedStateFile {
        path: state_path,
        holders,
    }))
}

fn has_cfg_attr(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| a.path().is_ident("cfg"))
}

fn resolve_candidate_state_path(dir: &Path, krui_path: &Path) -> Option<PathBuf> {
    let default_state = dir.join("state.rs");
    if default_state.is_file() {
        return Some(default_state);
    }
    let stem = krui_path.file_stem()?.to_str()?;
    if stem != "view" {
        let stem_state = dir.join(format!("{stem}_state.rs"));
        if stem_state.is_file() {
            return Some(stem_state);
        }
    }
    None
}

fn collect_from_items(
    items: &[Item],
    holders: &mut Vec<ScannedHolder>,
    impl_methods: &mut HashMap<String, Vec<ScannedMethod>>,
) {
    for item in items {
        match item {
            Item::Struct(st) if !has_cfg_attr(&st.attrs) && has_state_holder_attr(&st.attrs) => {
                holders.push(extract_holder_struct(st));
            }
            Item::Impl(imp) if imp.trait_.is_none() && !has_cfg_attr(&imp.attrs) => {
                collect_impl_methods(imp, impl_methods);
            }
            Item::Mod(m) if !has_cfg_attr(&m.attrs) => {
                if let Some((_, inner)) = &m.content {
                    collect_from_items(inner, holders, impl_methods);
                }
            }
            _ => {}
        }
    }
}

fn collect_impl_methods(
    imp: &syn::ItemImpl,
    impl_methods: &mut HashMap<String, Vec<ScannedMethod>>,
) {
    let Some(ty_name) = last_type_ident(&imp.self_ty) else {
        return;
    };
    let list = impl_methods.entry(ty_name).or_default();
    for impl_item in &imp.items {
        let ImplItem::Fn(m) = impl_item else {
            continue;
        };
        if has_cfg_attr(&m.attrs) {
            continue;
        }
        if let Some(scanned) = extract_scanned_method(m) {
            if !list.iter().any(|existing| existing.name == scanned.name) {
                list.push(scanned);
            }
        }
    }
}

fn has_state_holder_attr(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path()
            .segments
            .last()
            .is_some_and(|s| s.ident == "state_holder")
    })
}

fn last_type_ident(ty: &Type) -> Option<String> {
    match ty {
        Type::Path(tp) if tp.qself.is_none() => {
            tp.path.segments.last().map(|s| s.ident.to_string())
        }
        _ => None,
    }
}

fn extract_holder_struct(st: &syn::ItemStruct) -> ScannedHolder {
    let mut pub_fields = Vec::new();
    if let syn::Fields::Named(named) = &st.fields {
        for f in &named.named {
            if matches!(f.vis, Visibility::Public(_)) {
                if let Some(id) = &f.ident {
                    pub_fields.push(id.to_string());
                }
            }
        }
    }
    ScannedHolder {
        name: st.ident.to_string(),
        pub_fields,
        methods: Vec::new(),
    }
}

fn extract_scanned_method(method: &syn::ImplItemFn) -> Option<ScannedMethod> {
    if !matches!(method.vis, Visibility::Public(_)) {
        return None;
    }
    let name = method.sig.ident.to_string();
    if matches!(
        name.as_str(),
        "new" | "default" | "render" | "preview_registry"
    ) || name.starts_with("__krui")
        || !method.sig.generics.params.is_empty()
        || method.sig.asyncness.is_some()
        || method.sig.unsafety.is_some()
    {
        return None;
    }
    let FnArg::Receiver(recv) = method.sig.inputs.first()? else {
        return None;
    };
    recv.reference.as_ref()?;
    let mut arg_count = 0usize;
    for arg in method.sig.inputs.iter().skip(1) {
        let FnArg::Typed(pt) = arg else {
            return None;
        };
        if !matches!(&*pt.pat, Pat::Ident(_))
            || matches!(
                &*pt.ty,
                Type::Reference(_) | Type::ImplTrait(_) | Type::BareFn(_)
            )
        {
            return None;
        }
        arg_count += 1;
    }
    Some(ScannedMethod {
        name,
        arg_count,
        is_mut_self: recv.mutability.is_some(),
    })
}

/// Validates that no `.krui` template expression calls a `&mut self` method from `scanned`.
pub(crate) fn validate_no_mut_self_calls(
    doc: &CompiledDocument,
    scanned: &ScannedStateFile,
    span: Span,
) -> Result<(), syn::Error> {
    let accesses = collect_root_member_accesses(&doc.roots);
    for (root, members) in &accesses {
        let Some(holder) = scanned.match_holder_for_root(root, &doc.roots) else {
            continue;
        };
        for member in members {
            if holder
                .methods
                .iter()
                .any(|m| m.is_mut_self && m.name == *member)
            {
                return Err(syn::Error::new(
                    span,
                    format!(
                        "Method `{root}.{member}` takes `&mut self` and cannot be bound from a `.krui` template; change its receiver to `&self` in `{}`",
                        scanned.path.display()
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// Emits `MethodOverlayRegistry` wrapping for `root_ident` when it matches a [`ScannedHolder`].
pub(crate) fn emit_overlay_wrap_tokens(
    root_ident: &syn::Ident,
    probed_ident: &syn::Ident,
    holder: &ScannedHolder,
    span: Span,
) -> TokenStream2 {
    let non_mut: Vec<&ScannedMethod> = holder.methods.iter().filter(|m| !m.is_mut_self).collect();
    if non_mut.is_empty() {
        return quote! {};
    }
    let m_names: Vec<&str> = non_mut.iter().map(|m| m.name.as_str()).collect();
    let m_arities: Vec<usize> = non_mut.iter().map(|m| m.arg_count).collect();
    let (call_arms, validate_arms): (Vec<TokenStream2>, Vec<TokenStream2>) =
        non_mut.iter().map(|m| build_overlay_arms(m, span)).unzip();
    quote! {
        let #probed_ident = if let (
            ::std::option::Option::None,
            ::std::option::Option::Some(::krui::__private::ui_types::Value::Record(__base_rec)),
        ) = #probed_ident
        {
            let __ov_recv = (#root_ident).clone();
            let __ov_recv_val = __ov_recv.clone();
            use ::krui::__private::ui_types::RegistryFieldFallback as _;
            struct __KruiOverlayProbeMarker;
            let _ = ::krui::__private::ui_types::ScopeFieldProbe(&__KruiOverlayProbeMarker).probe_field();
            let __ov_actions = ::std::vec![#(
                ::krui::__private::ui_types::ActionMeta { name: #m_names.to_string(), arg_count: #m_arities }
            ),*];
            let __wrapped = ::krui::__private::ui_types::MethodOverlayRegistry::new(
                __base_rec,
                __ov_actions,
                move |__m_name: &str, __args: &[::krui::__private::ui_types::Value]| {
                    match __m_name { #(#call_arms)* _ => ::std::option::Option::None }
                },
                move |__m_name: &str, __args: &[::krui::__private::ui_types::Value]| {
                    match __m_name { #(#validate_arms)* _ => ::std::option::Option::None }
                },
            );
            (
                ::std::option::Option::None,
                ::std::option::Option::Some(::krui::__private::ui_types::Value::Record(::std::rc::Rc::new(__wrapped))),
            )
        } else {
            #probed_ident
        };
    }
}

fn build_overlay_arms(m: &ScannedMethod, span: Span) -> (TokenStream2, TokenStream2) {
    let m_name = &m.name;
    let m_ident = format_ident!("{m_name}", span = span);
    let arity = m.arg_count;
    let arg_vars: Vec<syn::Ident> = (0..arity).map(|i| format_ident!("__ov_a{i}")).collect();
    let parse_stmts: Vec<TokenStream2> = (0..arity)
        .map(|i| {
            let var = &arg_vars[i];
            quote! {
                let #var = ::krui::__private::ui_types::TryFromRegistryValue::try_from_registry_value(&__args[#i])
                    .ok_or_else(|| ::krui::__private::ui_types::CallError::TypeMismatch {
                        method: #m_name.to_string(),
                        arg_index: #i,
                        expected: "KruiValue",
                        actual: ::std::format!("{:?}", __args[#i]),
                    })?;
            }
        })
        .collect();
    let arity_check = quote! {
        if __args.len() != #arity {
            return ::std::option::Option::Some(::std::result::Result::Err(
                ::krui::__private::ui_types::CallError::ArityMismatch {
                    method: #m_name.to_string(),
                    expected: #arity,
                    actual: __args.len(),
                },
            ));
        }
    };
    let call_arm = quote! { #m_name => { #arity_check ::std::option::Option::Some((|| -> ::std::result::Result<::krui::__private::ui_types::Value, ::krui::__private::ui_types::CallError> {
        #(#parse_stmts)*
        let __res = __ov_recv.#m_ident(#(#arg_vars),*);
        let __val = (&::krui::__private::ui_types::ScopeFieldProbe(&__res)).probe_field().1.unwrap_or(::krui::__private::ui_types::Value::Unit);
        ::std::result::Result::Ok(__val)
    })()) } };
    let validate_arm = quote! { #m_name => { #arity_check ::std::option::Option::Some((|| -> ::std::result::Result<::krui::__private::ui_types::Value, ::krui::__private::ui_types::CallError> {
        #(#parse_stmts)*
        if false { let _ = __ov_recv_val.#m_ident(#(#arg_vars),*); }
        ::std::result::Result::Ok(::krui::__private::ui_types::Value::Unit)
    })()) } };
    (call_arm, validate_arm)
}

fn collect_root_member_accesses(roots: &[CompiledNode]) -> HashMap<String, HashSet<String>> {
    let mut map = HashMap::new();
    let _ =
        visit_nodes_template_exprs::<()>(roots, &[], &mut |expr, loop_vars, is_component_prop| {
            if !(is_component_prop && matches!(expr, TemplateExpr::InlineClosure { .. })) {
                scan_expr_accesses(expr, loop_vars, &mut map);
            }
            Ok(())
        });
    map
}

fn scan_expr_accesses(
    expr: &TemplateExpr,
    loop_vars: &[String],
    out: &mut HashMap<String, HashSet<String>>,
) {
    match expr {
        TemplateExpr::Path(segs) => {
            let Some(root) = segs.first() else {
                return;
            };
            if !loop_vars.iter().any(|v| v == root) {
                let entry = out.entry(root.clone()).or_default();
                if let Some(member) = segs.get(1) {
                    entry.insert(member.clone());
                }
            }
        }
        TemplateExpr::Call {
            receiver,
            method,
            args,
        } => {
            if let Some(root) = receiver
                .first()
                .filter(|r| !loop_vars.iter().any(|v| v == *r))
            {
                let entry = out.entry(root.clone()).or_default();
                if receiver.len() == 1 {
                    entry.insert(method.clone());
                } else if let Some(m) = receiver.get(1) {
                    entry.insert(m.clone());
                }
            }
            for arg in args {
                scan_expr_accesses(arg, loop_vars, out);
            }
        }
        TemplateExpr::Unary { expr, .. } => scan_expr_accesses(expr, loop_vars, out),
        TemplateExpr::Binary { left, right, .. } => {
            scan_expr_accesses(left, loop_vars, out);
            scan_expr_accesses(right, loop_vars, out);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_mut_self_calls_discovered_in_scanned_state_holder() {
        let ast = syn::parse_file(
            r#"
            #[state_holder]
            pub struct DemoState {
                pub flag: Signal<bool>,
            }
            impl DemoState {
                pub fn toggle(&self) {}
                pub fn bad_mut(&mut self) {}
            }
            "#,
        )
        .expect("parse state file");
        let mut holders = Vec::new();
        let mut methods = HashMap::new();
        collect_from_items(&ast.items, &mut holders, &mut methods);
        for h in &mut holders {
            if let Some(ms) = methods.remove(&h.name) {
                h.methods = ms;
            }
        }
        let scanned = ScannedStateFile {
            path: PathBuf::from("state.rs"),
            holders,
        };
        let doc =
            krui_compiler::compile_krui_source(r#"<button onclick={state.bad_mut}>Go</button>"#)
                .expect("compile template");
        let err = validate_no_mut_self_calls(&doc, &scanned, Span::call_site())
            .expect_err("&mut self template call must be rejected");
        assert!(err.to_string().contains("&mut self"));
    }

    #[test]
    fn skips_cfg_items_dedups_methods_and_propagates_parse_errors() {
        let ast = syn::parse_file(
            r#"
            #[state_holder]
            pub struct DemoState {}
            impl DemoState {
                pub fn act(&self) {}
                pub fn act(&self) {}
                #[cfg(test)]
                pub fn mut_only_in_tests(&mut self) {}
            }
            #[cfg(test)]
            impl DemoState {
                pub fn test_only(&mut self) {}
            }
            "#,
        )
        .expect("parse ast");
        let mut holders = Vec::new();
        let mut methods = HashMap::new();
        collect_from_items(&ast.items, &mut holders, &mut methods);
        assert_eq!(methods["DemoState"].len(), 1);
        assert_eq!(methods["DemoState"][0].name, "act");

        let tmp = std::env::temp_dir().join(format!("krui_scan_err_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("mkdir");
        std::fs::write(tmp.join("state.rs"), "pub struct Broken { ::: }").expect("write broken");
        let err = scan_sibling_state_file(&tmp.join("view.krui"), Span::call_site())
            .expect_err("broken state.rs must surface syn::Error");
        assert!(err
            .to_string()
            .contains("Failed to parse sibling state file"));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
