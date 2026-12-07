//! Procedural macro code generation for `<if>`/`<else-if>`/`<else>`, `<for>`/`<empty>`,
//! static/dynamic `class="..."` bindings, and interpolated text slots.

use crate::codegen::format_path_expr;
use crate::expr_vars::{
    collect_free_idents_from_node, collect_free_idents_from_template_expr, emit_clone_lets,
    emit_template_expr, try_parse_loop_var_field_path,
};
use crate::plain_impl_scan::ScannedStateFile;
use crate::static_codegen::emit_static_subblock_body;
use krui_compiler::{CompiledFor, CompiledIf, CompiledNode, CompiledTextPart, TemplateExpr};
use proc_macro2::{Ident, Span, TokenStream as TokenStream2};
use quote::{format_ident, quote};
use std::path::Path;

pub(crate) fn emit_if_at_anchor(
    cif: &CompiledIf,
    (source_base_dir, scanned_state): (Option<&Path>, Option<(&ScannedStateFile, &[CompiledNode])>),
    span: Span,
    (parent_path_expr, for_key_ident, sibling_idx): (&TokenStream2, Option<&Ident>, usize),
    loop_vars: &[String],
    anchor_target: Option<(TokenStream2, TokenStream2)>,
) -> Result<TokenStream2, syn::Error> {
    let mut cond_idents = Vec::new();
    let mut cond_arms = Vec::with_capacity(cif.branches.len());
    let mut branch_closures = Vec::with_capacity(cif.branches.len());

    for (idx, br) in cif.branches.iter().enumerate() {
        if let Some(cond_expr) = &br.condition {
            collect_free_idents_from_template_expr(cond_expr, span, loop_vars, &mut cond_idents)?;
            let cond_check = emit_borrowed_bool_expr(cond_expr, span, loop_vars)?;
            cond_arms.push(quote! {
                if #cond_check {
                    return Some(#idx);
                }
            });
        } else {
            cond_arms.push(quote! { return Some(#idx); });
        }
        branch_closures.push(emit_if_branch_closure(
            &br.children,
            (source_base_dir, scanned_state),
            span,
            (parent_path_expr, for_key_ident, sibling_idx, idx),
            loop_vars,
        )?);
    }

    let cond_clones = emit_clone_lets(&cond_idents);
    let branch_count = branch_closures.len();
    let mount_call = match anchor_target {
        Some((anc, parent_opt)) => {
            quote! { __tree.attach_if_to_anchor(#parent_opt, #anc, __branch_fn, __branches) }
        }
        None => quote! { __tree.mount_if(__parent, __branch_fn, __branches) },
    };
    Ok(quote! {{
        let __branch_fn = {
            #cond_clones
            move || -> Option<usize> {
                #[allow(unreachable_code)]
                {
                    #(#cond_arms)*
                    None
                }
            }
        };
        let mut __branches: ::std::vec::Vec<::krui::BranchMountFn> =
            ::std::vec::Vec::with_capacity(#branch_count);
        #( __branches.push(#branch_closures); )*
        #mount_call;
    }})
}

fn emit_if_branch_closure(
    children: &[CompiledNode],
    (source_base_dir, scanned_state): (Option<&Path>, Option<(&ScannedStateFile, &[CompiledNode])>),
    span: Span,
    (parent_path_expr, for_key_ident, sibling_idx, idx): (
        &TokenStream2,
        Option<&Ident>,
        usize,
        usize,
    ),
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    let br_path_ident = format_ident!("__if_br_path_{sibling_idx}_{idx}");
    let br_path_let = if cfg!(feature = "preview") {
        let br_suffix = format!("/branch[{idx}]");
        let br_path_expr = format_path_expr(
            parent_path_expr,
            for_key_ident,
            sibling_idx,
            "#if",
            None,
            &br_suffix,
        );
        quote! {
            #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
            let #br_path_ident = #br_path_expr;
            #[cfg(not(all(debug_assertions, not(target_arch = "wasm32"))))]
            let #br_path_ident = "";
            let _ = &#br_path_ident;
        }
    } else {
        quote! { let #br_path_ident = ""; let _ = &#br_path_ident; }
    };
    let mut br_idents = Vec::new();
    for ch in children {
        collect_free_idents_from_node(ch, span, loop_vars, &mut br_idents)?;
    }
    let br_clones = emit_clone_lets(&br_idents);
    let (sub_body, root_slots) = emit_static_subblock_body(
        children,
        (source_base_dir, scanned_state),
        span,
        &quote! { #br_path_ident },
        None,
        loop_vars,
    )?;
    Ok(quote! {{
        #br_clones
        #br_path_let
        ::std::rc::Rc::new(move |__tree: &mut ::krui::ViewTree, __parent: Option<::krui::NodeId>| {
            #sub_body
            ::std::vec![#(__slots[#root_slots]),*]
        }) as ::krui::BranchMountFn
    }})
}

fn emit_for_path_let(
    parent_path_expr: &TokenStream2,
    for_key_ident: Option<&Ident>,
    sibling_idx: usize,
    for_path_ident: &Ident,
) -> TokenStream2 {
    if cfg!(feature = "preview") {
        let expr = format_path_expr(
            parent_path_expr,
            for_key_ident,
            sibling_idx,
            "#for",
            None,
            "",
        );
        quote! {
            #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
            let #for_path_ident = #expr;
            #[cfg(not(all(debug_assertions, not(target_arch = "wasm32"))))]
            let #for_path_ident = "";
            let _ = &#for_path_ident;
        }
    } else {
        quote! { let #for_path_ident = ""; let _ = &#for_path_ident; }
    }
}

pub(crate) fn emit_for_at_anchor(
    cfor: &CompiledFor,
    (source_base_dir, scanned_state): (Option<&Path>, Option<(&ScannedStateFile, &[CompiledNode])>),
    span: Span,
    (parent_path_expr, for_key_ident, sibling_idx): (&TokenStream2, Option<&Ident>, usize),
    loop_vars: &[String],
    anchor_target: Option<(TokenStream2, TokenStream2)>,
) -> Result<TokenStream2, syn::Error> {
    let for_path_ident = format_ident!("__for_path_{sibling_idx}");
    let for_path_let = emit_for_path_let(
        parent_path_expr,
        for_key_ident,
        sibling_idx,
        &for_path_ident,
    );
    let item_for_key_ident = format_ident!("__for_item_key_{sibling_idx}");
    let item_ident = parse_for_item_ident(&cfor.item_var, span)?;
    let mut inner_vars = loop_vars.to_vec();
    inner_vars.push(cfor.item_var.clone());

    let list_tokens = emit_template_expr(&cfor.list, span, loop_vars)?;
    let key_tokens = emit_template_expr(&cfor.key, span, &inner_vars)?;
    let (list_clones, key_clones, key_idents) =
        collect_for_clone_lets(cfor, span, loop_vars, &inner_vars)?;
    let body_closure = emit_for_body_closure(
        cfor,
        (source_base_dir, scanned_state),
        span,
        (&for_path_ident, &item_ident, &item_for_key_ident),
        (&key_tokens, &key_idents),
        &inner_vars,
    )?;
    let empty_opt = emit_for_empty_branch(
        &cfor.empty_body,
        (source_base_dir, scanned_state),
        span,
        &for_path_ident,
        sibling_idx,
        loop_vars,
    )?;
    let key_closure = emit_for_key_closure(
        &key_clones,
        &cfor.key,
        &cfor.item_var,
        &item_ident,
        &key_tokens,
        span,
    )?;
    let mount_call = emit_for_mount_call(
        anchor_target,
        &list_clones,
        &list_tokens,
        &key_closure,
        &body_closure,
        &empty_opt,
    );
    Ok(quote! {{
        #for_path_let
        #mount_call;
    }})
}

fn emit_borrowed_bool_expr(
    expr: &TemplateExpr,
    span: Span,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    if let Some((lv, fields)) = try_parse_loop_var_field_path(expr, span, loop_vars)? {
        return Ok(quote! {
            #lv.try_with(|__v| {
                ::krui::KruiBoolCondition::eval_krui_bool(&(__v #( . #fields )*))
            })
            .unwrap_or(false)
        });
    }
    let tokens = emit_template_expr(expr, span, loop_vars)?;
    Ok(quote! { ::krui::KruiBoolCondition::eval_krui_bool(&(#tokens)) })
}

fn emit_for_mount_call(
    anchor_target: Option<(TokenStream2, TokenStream2)>,
    list_clones: &TokenStream2,
    list_tokens: &TokenStream2,
    key_closure: &TokenStream2,
    body_closure: &TokenStream2,
    empty_opt: &TokenStream2,
) -> TokenStream2 {
    let eq_closure = quote! {
        move |__a, __b| -> bool {
            #[allow(unused_imports)]
            use ::krui::KruiFallbackEq as _;
            ::krui::KruiEqProbe(__a, __b).krui_items_equal()
        }
    };
    let with_items = quote! {
        { #list_clones move |__cb| ::krui::with_krui_for_source(&(#list_tokens), __cb) }
    };
    match anchor_target {
        Some((anc, parent_opt)) => quote! {
            __tree.attach_for_sliced_to_anchor(
                #parent_opt,
                #anc,
                #with_items,
                #key_closure,
                #eq_closure,
                #body_closure,
                #empty_opt,
            )
        },
        None => quote! {
            __tree.mount_for_sliced(
                __parent,
                #with_items,
                #key_closure,
                #eq_closure,
                #body_closure,
                #empty_opt,
            )
        },
    }
}

fn emit_for_key_closure(
    key_clones: &TokenStream2,
    key_expr: &TemplateExpr,
    item_var: &str,
    item_ident: &Ident,
    key_tokens: &TokenStream2,
    span: Span,
) -> Result<TokenStream2, syn::Error> {
    if let TemplateExpr::Path(segments) = key_expr {
        if !segments.is_empty() && segments[0] == item_var {
            let mut rest = Vec::with_capacity(segments.len().saturating_sub(1));
            for seg in &segments[1..] {
                let mut id = syn::parse_str::<Ident>(seg).map_err(|err| {
                    syn::Error::new(
                        span,
                        format!("Invalid key path segment `{seg}` in `<for key>`: {err}"),
                    )
                })?;
                id.set_span(span);
                rest.push(id);
            }
            return Ok(quote! {{
                #key_clones
                move |#item_ident| -> ::krui::KruiForKey {
                    #[allow(unused_imports)]
                    use ::krui::KruiFallbackForKey as _;
                    ::krui::KruiForKeyProbe(&((#item_ident) #( . #rest )*)).to_krui_for_key()
                }
            }});
        }
    }
    Ok(quote! {{
        #key_clones
        move |#item_ident| -> ::krui::KruiForKey {
            #[allow(unused_variables)]
            let #item_ident = ::krui::KruiLoopItem((#item_ident).clone());
            #[allow(unused_imports)]
            use ::krui::KruiFallbackForKey as _;
            ::krui::KruiForKeyProbe(&(#key_tokens)).to_krui_for_key()
        }
    }})
}

fn collect_for_clone_lets(
    cfor: &CompiledFor,
    span: Span,
    loop_vars: &[String],
    inner_vars: &[String],
) -> Result<(TokenStream2, TokenStream2, Vec<Ident>), syn::Error> {
    let mut list_idents = Vec::new();
    collect_free_idents_from_template_expr(&cfor.list, span, loop_vars, &mut list_idents)?;
    let list_clones = emit_clone_lets(&list_idents);
    let mut key_idents = Vec::new();
    collect_free_idents_from_template_expr(&cfor.key, span, inner_vars, &mut key_idents)?;
    let key_clones = emit_clone_lets(&key_idents);
    Ok((list_clones, key_clones, key_idents))
}

fn parse_for_item_ident(item_var: &str, span: Span) -> Result<Ident, syn::Error> {
    let mut item_ident = syn::parse_str::<Ident>(item_var).map_err(|err| {
        syn::Error::new(
            span,
            format!("Invalid `<for each>` item variable `{item_var}`: {err}"),
        )
    })?;
    item_ident.set_span(span);
    Ok(item_ident)
}

fn emit_for_body_closure(
    cfor: &CompiledFor,
    (source_base_dir, scanned_state): (Option<&Path>, Option<(&ScannedStateFile, &[CompiledNode])>),
    span: Span,
    (for_path_ident, item_ident, item_for_key_ident): (&Ident, &Ident, &Ident),
    (key_tokens, key_idents): (&TokenStream2, &[Ident]),
    inner_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    let mut body_idents = Vec::new();
    for ch in &cfor.body {
        collect_free_idents_from_node(ch, span, inner_vars, &mut body_idents)?;
    }
    let key_only_clones = if cfg!(feature = "preview") {
        let key_only: Vec<Ident> = key_idents
            .iter()
            .filter(|kid| !body_idents.iter().any(|existing| existing == *kid))
            .cloned()
            .collect();
        let stmts: Vec<TokenStream2> = key_only
            .iter()
            .map(|id| {
                quote! {
                    #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
                    let #id = #id.clone();
                }
            })
            .collect();
        quote! { #(#stmts)* }
    } else {
        quote! {}
    };
    let body_clones = emit_clone_lets(&body_idents);
    let (sub_body, root_slots) = emit_static_subblock_body(
        &cfor.body,
        (source_base_dir, scanned_state),
        span,
        &quote! { #for_path_ident },
        Some(item_for_key_ident),
        inner_vars,
    )?;
    let item_key_let = if cfg!(feature = "preview") {
        quote! {
            #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
            let #item_for_key_ident = ::std::format!("{}", #key_tokens);
            #[cfg(not(all(debug_assertions, not(target_arch = "wasm32"))))]
            let #item_for_key_ident = "";
            let _ = &#item_for_key_ident;
        }
    } else {
        quote! { let #item_for_key_ident = ""; let _ = &#item_for_key_ident; }
    };
    Ok(quote! {{
        #body_clones
        #key_only_clones
        let #for_path_ident = #for_path_ident.clone();
        let _ = &#for_path_ident;
        move |__tree: &mut ::krui::ViewTree, __parent: Option<::krui::NodeId>, #item_ident| -> ::std::vec::Vec<::krui::NodeId> {
            let _ = &#item_ident;
            #item_key_let
            #sub_body
            ::std::vec![#(__slots[#root_slots]),*]
        }
    }})
}

fn emit_for_empty_branch(
    empty_body: &[CompiledNode],
    (source_base_dir, scanned_state): (Option<&Path>, Option<(&ScannedStateFile, &[CompiledNode])>),
    span: Span,
    for_path_ident: &Ident,
    sibling_idx: usize,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    if empty_body.is_empty() {
        return Ok(quote! { None });
    }
    let empty_path_ident = format_ident!("__for_empty_path_{sibling_idx}");
    let empty_path_let = if cfg!(feature = "preview") {
        quote! {
            #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
            let #empty_path_ident = ::std::format!("{}/empty", #for_path_ident);
            #[cfg(not(all(debug_assertions, not(target_arch = "wasm32"))))]
            let #empty_path_ident = "";
            let _ = &#empty_path_ident;
        }
    } else {
        quote! { let #empty_path_ident = ""; let _ = &#empty_path_ident; }
    };
    let mut empty_idents = Vec::new();
    for ch in empty_body {
        collect_free_idents_from_node(ch, span, loop_vars, &mut empty_idents)?;
    }
    let empty_clones = emit_clone_lets(&empty_idents);
    let (sub_body, root_slots) = emit_static_subblock_body(
        empty_body,
        (source_base_dir, scanned_state),
        span,
        &quote! { #empty_path_ident },
        None,
        loop_vars,
    )?;
    Ok(quote! {
        Some({
            #empty_clones
            #empty_path_let
            ::std::rc::Rc::new(move |__tree: &mut ::krui::ViewTree, __parent: Option<::krui::NodeId>| {
                #sub_body
                ::std::vec![#(__slots[#root_slots]),*]
            }) as ::krui::BranchMountFn
        })
    })
}

pub(crate) fn emit_class_binding(
    node: &CompiledNode,
    span: Span,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    let has_dyn = node
        .class_parts
        .iter()
        .any(|p| matches!(p, CompiledTextPart::Dynamic { .. }));
    if !has_dyn {
        if node.classes.is_empty() {
            return Ok(quote! {});
        }
        let cls = &node.classes;
        return Ok(quote! { __tree.set_element_classes(__node_id, &[#(#cls),*]); });
    }
    if node.class_parts.len() == 1 {
        if let CompiledTextPart::Dynamic { expr, .. } = &node.class_parts[0] {
            if let Some((lv, fields)) = try_parse_loop_var_field_path(expr, span, loop_vars)? {
                return Ok(quote! {
                    __tree.bind_dynamic_class(__node_id, move || {
                        #lv.try_with(|__v| ::std::format!("{}", &(__v #( . #fields )*)))
                            .unwrap_or_default()
                    });
                });
            }
        }
    }
    let mut idents = Vec::new();
    let mut segment_pushers = Vec::with_capacity(node.class_parts.len());
    for part in &node.class_parts {
        match part {
            CompiledTextPart::Static(s) => segment_pushers.push(quote! { __buf.push_str(#s); }),
            CompiledTextPart::Dynamic { expr, .. } => {
                let expr_toks = emit_template_expr(expr, span, loop_vars)?;
                collect_free_idents_from_template_expr(expr, span, loop_vars, &mut idents)?;
                segment_pushers.push(quote! {
                    let __raw = ::std::format!("{}", #expr_toks);
                    __buf.push_str(&__raw);
                });
            }
        }
    }
    let clones = emit_clone_lets(&idents);
    Ok(quote! {{
        #clones
        __tree.bind_dynamic_class(__node_id, move || {
            let mut __buf = ::std::string::String::new();
            #(#segment_pushers)*
            __buf
        });
    }})
}

pub(crate) fn emit_interpolated_slot(
    parts: &[CompiledTextPart],
    span: Span,
    static_method: Ident,
    dynamic_method: Ident,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    if parts.is_empty() {
        return Ok(quote! {});
    }
    if !parts
        .iter()
        .any(|p| matches!(p, CompiledTextPart::Dynamic { .. }))
    {
        let mut combined = String::new();
        for part in parts {
            if let CompiledTextPart::Static(s) = part {
                combined.push_str(s);
            }
        }
        return Ok(quote! { __tree.#static_method(__node_id, #combined); });
    }
    if parts.len() == 1 {
        if let CompiledTextPart::Dynamic { expr, .. } = &parts[0] {
            if let Some((lv, fields)) = try_parse_loop_var_field_path(expr, span, loop_vars)? {
                return Ok(quote! {
                    __tree.#dynamic_method(__node_id, move || {
                        #lv.try_with(|__v| {
                            let __raw = ::std::format!("{}", &(__v #( . #fields )*));
                            ::krui::sanitize_untrusted_text(&__raw)
                        })
                        .unwrap_or_default()
                    });
                });
            }
        }
    }
    let mut idents = Vec::new();
    let mut segment_pushers = Vec::with_capacity(parts.len());
    for part in parts {
        match part {
            CompiledTextPart::Static(s) => segment_pushers.push(quote! { __buf.push_str(#s); }),
            CompiledTextPart::Dynamic { expr, .. } => {
                let expr_toks = emit_template_expr(expr, span, loop_vars)?;
                collect_free_idents_from_template_expr(expr, span, loop_vars, &mut idents)?;
                segment_pushers.push(quote! {
                    let __raw = ::std::format!("{}", #expr_toks);
                    __buf.push_str(&::krui::sanitize_untrusted_text(&__raw));
                });
            }
        }
    }
    let clones = emit_clone_lets(&idents);
    Ok(quote! {{
        #clones
        __tree.#dynamic_method(__node_id, move || {
            let mut __buf = ::std::string::String::new();
            #(#segment_pushers)*
            __buf
        });
    }})
}
