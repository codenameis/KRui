//! Controlled one-way form element (`checked={...}`, `value={...}`) resynchronization codegen.
//!
//! Ensures user interactions on controlled `<input>`, `<textarea>`, and `<select>` elements never
//! leave the DOM widget state desynchronized when a controller rejects or defers (`is_pending`)
//! the update, without emitting redundant programmatic events.

use crate::expr_vars::{
    collect_free_idents_from_template_expr, emit_binding_expr, emit_clone_lets, emit_template_expr,
    is_loop_var, try_parse_loop_var_field_path, InlineClosureHoister,
};
use crate::plain_impl_scan::ScannedStateFile;
use krui_compiler::{
    CompiledBoolAttr, CompiledInputType, CompiledNode, CompiledTextPart, HtmlTag, TemplateExpr,
};
use proc_macro2::{Ident, Span, TokenStream as TokenStream2};
use quote::quote;

pub(crate) fn is_controlled_value_node(node: &CompiledNode) -> bool {
    matches!(
        node.tag,
        HtmlTag::Input | HtmlTag::Textarea | HtmlTag::Select
    ) && !matches!(
        node.input_type,
        CompiledInputType::Checkbox | CompiledInputType::Radio
    ) && node.bind_value.is_none()
        && node
            .text_parts
            .iter()
            .any(|p| matches!(p, CompiledTextPart::Dynamic { .. }))
}

fn build_untracked_bool_eval(
    expr: &TemplateExpr,
    span: Span,
    loop_vars: &[String],
) -> Result<(TokenStream2, TokenStream2), syn::Error> {
    if let Some((lv, fields)) = try_parse_loop_var_field_path(expr, span, loop_vars)? {
        let clones = quote! { let #lv = #lv.clone(); };
        let eval = quote! {
            ::krui::untracked(|| {
                #lv.try_with(|__v| {
                    ::krui::KruiBoolCondition::eval_krui_bool(&(__v #( . #fields )*))
                })
                .unwrap_or(false)
            })
        };
        return Ok((clones, eval));
    }
    let expr_toks = emit_template_expr(expr, span, loop_vars)?;
    let mut idents = Vec::new();
    collect_free_idents_from_template_expr(expr, span, loop_vars, &mut idents)?;
    let clones = emit_clone_lets(&idents);
    let eval = quote! {
        ::krui::untracked(|| ::krui::KruiBoolCondition::eval_krui_bool(&(#expr_toks)))
    };
    Ok((clones, eval))
}

/// Emits a guarded `set_on_checked_change` resync hook when `checked={...}` is controlled one-way.
pub(crate) fn emit_controlled_checked_resync(
    node: &CompiledNode,
    span: Span,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    if node.bind_checked.is_some() {
        return Ok(quote! {});
    }
    let Some(CompiledBoolAttr::Dynamic { expr, .. }) = &node.checked else {
        return Ok(quote! {});
    };
    let (clones, eval) = build_untracked_bool_eval(expr, span, loop_vars)?;
    Ok(quote! {{
        #clones
        let __tree_sync = __tree.clone();
        let __sync_guard = ::std::rc::Rc::new(::std::cell::Cell::new(false));
        __tree.set_on_checked_change(__node_id, move |__checked: bool| {
            if __sync_guard.get() {
                return;
            }
            let __expected = #eval;
            if __expected != __checked {
                __sync_guard.set(true);
                let mut __t = __tree_sync.clone();
                __t.set_checked(__node_id, __expected);
                __sync_guard.set(false);
            }
        });
    }})
}

fn build_untracked_text_eval(
    parts: &[CompiledTextPart],
    span: Span,
    loop_vars: &[String],
) -> Result<(TokenStream2, TokenStream2), syn::Error> {
    if let [CompiledTextPart::Dynamic { expr, .. }] = parts {
        if let Some((lv, fields)) = try_parse_loop_var_field_path(expr, span, loop_vars)? {
            let clones = quote! { let #lv = #lv.clone(); };
            let eval = quote! {
                ::krui::untracked(|| {
                    #lv.try_with(|__v| {
                        let __raw = ::std::format!("{}", &(__v #( . #fields )*));
                        ::krui::sanitize_untrusted_text(&__raw)
                    })
                    .unwrap_or_default()
                })
            };
            return Ok((clones, eval));
        }
    }
    let mut idents = Vec::new();
    let mut pushers = Vec::with_capacity(parts.len());
    for part in parts {
        match part {
            CompiledTextPart::Static(s) => pushers.push(quote! { __buf.push_str(#s); }),
            CompiledTextPart::Dynamic { expr, .. } => {
                let expr_toks = emit_template_expr(expr, span, loop_vars)?;
                collect_free_idents_from_template_expr(expr, span, loop_vars, &mut idents)?;
                pushers.push(quote! {
                    let __raw = ::std::format!("{}", #expr_toks);
                    __buf.push_str(&::krui::sanitize_untrusted_text(&__raw));
                });
            }
        }
    }
    let clones = emit_clone_lets(&idents);
    let eval = quote! {
        ::krui::untracked(|| {
            let mut __buf = ::std::string::String::new();
            #(#pushers)*
            __buf
        })
    };
    Ok((clones, eval))
}

/// Builds a shared `Rc<dyn Fn(String)>` resync helper for controlled one-way `value={...}` nodes.
pub(crate) fn emit_controlled_value_resync_helper(
    node: &CompiledNode,
    span: Span,
    loop_vars: &[String],
) -> Result<Option<(TokenStream2, TokenStream2)>, syn::Error> {
    if !is_controlled_value_node(node) {
        return Ok(None);
    }
    let (clones, eval) = build_untracked_text_eval(&node.text_parts, span, loop_vars)?;
    let helper_ident = quote! { __krui_ctrl_resync };
    let decl = quote! {
        let #helper_ident: ::std::rc::Rc<dyn ::std::ops::Fn(::std::string::String)> = {
            #clones
            let __tree_sync = __tree.clone();
            ::std::rc::Rc::new(move |__krui_raw_val: ::std::string::String| {
                let __expected = #eval;
                if __expected != __krui_raw_val {
                    let mut __t = __tree_sync.clone();
                    __t.set_static_text(__node_id, &__expected);
                }
            })
        };
    };
    Ok(Some((decl, helper_ident)))
}

fn emit_attached_value_handler(
    method: &Ident,
    handler_expr: TokenStream2,
    resync_ident: Option<&TokenStream2>,
) -> TokenStream2 {
    match resync_ident {
        None => quote! { __tree.#method(__node_id, #handler_expr); },
        Some(resync) => quote! {{
            let __krui_user_cb = ::krui::InputTarget::into_input_fn(#handler_expr);
            let __krui_resync = ::std::rc::Rc::clone(&#resync);
            __tree.#method(__node_id, move |__val: ::std::string::String| {
                __krui_user_cb(__val.clone());
                __krui_resync(__val);
            });
        }},
    }
}

pub(crate) struct ValueHandlerCtx<'a> {
    pub(crate) span: Span,
    pub(crate) loop_vars: &'a [String],
    pub(crate) hoister: Option<&'a mut InlineClosureHoister>,
    pub(crate) scanned_state: Option<(&'a ScannedStateFile, &'a [CompiledNode])>,
}

pub(crate) fn emit_value_handler_binding(
    opt_expr: &Option<TemplateExpr>,
    method: Ident,
    resync_ident: Option<&TokenStream2>,
    ctx: ValueHandlerCtx<'_>,
) -> Result<TokenStream2, syn::Error> {
    let ValueHandlerCtx {
        span,
        loop_vars,
        hoister,
        scanned_state,
    } = ctx;
    let Some(expr) = opt_expr else {
        return Ok(quote! {});
    };
    let handler_expr = match expr {
        TemplateExpr::InlineClosure { source } => match hoister {
            Some(h) if loop_vars.is_empty() => h.hoist(source, span)?,
            _ => emit_binding_expr(expr, span, loop_vars)?,
        },
        TemplateExpr::Path(segs)
            if segs.len() >= 2 && segs.first().is_some_and(|s| !is_loop_var(s, loop_vars)) =>
        {
            let split = segs.len() - 1;
            build_method_value_closure(
                &segs[..split],
                &segs[split],
                &[],
                span,
                loop_vars,
                scanned_state,
            )?
        }
        TemplateExpr::Call {
            receiver,
            method: m,
            args,
        } => build_method_value_closure(receiver, m, args, span, loop_vars, scanned_state)?,
        _ => {
            let e = emit_binding_expr(expr, span, loop_vars)?;
            quote! { (#e).clone() }
        }
    };
    Ok(emit_attached_value_handler(
        &method,
        handler_expr,
        resync_ident,
    ))
}

fn build_method_value_closure(
    receiver: &[String],
    method: &str,
    args: &[TemplateExpr],
    span: Span,
    loop_vars: &[String],
    scanned_state: Option<(&ScannedStateFile, &[CompiledNode])>,
) -> Result<TokenStream2, syn::Error> {
    let mut m_id = syn::parse_str::<Ident>(method)
        .map_err(|e| syn::Error::new(span, format!("Invalid method name `{method}`: {e}")))?;
    m_id.set_span(span);
    let recv_expr = TemplateExpr::Path(receiver.to_vec());
    let mut idents = Vec::new();
    collect_free_idents_from_template_expr(&recv_expr, span, &[], &mut idents)?;
    for arg in args {
        collect_free_idents_from_template_expr(arg, span, &[], &mut idents)?;
    }
    let clones = emit_clone_lets(&idents);
    let recv_toks = emit_template_expr(&recv_expr, span, loop_vars)?;
    let mut arg_toks = Vec::with_capacity(args.len());
    for arg in args {
        arg_toks.push(emit_template_expr(arg, span, loop_vars)?);
    }
    let scanned_arity = scanned_state.and_then(|(file, roots)| match receiver {
        [root] => file.find_method_arity(root, method, roots),
        _ => None,
    });
    if scanned_arity == Some(args.len()) {
        return Ok(quote! {{
            #clones
            move |_val: ::std::string::String| {
                let _ = (#recv_toks).__krui_template_callable().#m_id(#(#arg_toks),*);
            }
        }});
    }
    Ok(quote! {{
        #clones
        move |__krui_ev_val: ::std::string::String| {
            let _ = (#recv_toks).__krui_template_callable().#m_id(#(#arg_toks,)* __krui_ev_val);
        }
    }})
}
