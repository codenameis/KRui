//! Component call prop expression codegen, aligning event props across all 4 binding patterns.

use crate::expr_vars::{
    collect_free_idents_from_template_expr, emit_clone_lets, emit_template_expr, is_loop_var,
    InlineClosureHoister,
};
use crate::plain_impl_scan::ScannedStateFile;
use krui_compiler::{CompiledComponentProp, CompiledNode, TemplateExpr};
use proc_macro2::{Ident, Span, TokenStream as TokenStream2};
use quote::quote;

fn is_event_prop_name(name: &str) -> bool {
    name == "onclick" || name == "oninput" || name == "onchange" || name.starts_with("on_")
}

/// Emits the value token stream passed to a component builder's `.<prop>(...)` setter.
pub(crate) fn emit_component_prop_value(
    prop: &CompiledComponentProp,
    span: Span,
    loop_vars: &[String],
    hoister: Option<&mut InlineClosureHoister>,
    scanned_state: Option<(&ScannedStateFile, &[CompiledNode])>,
) -> Result<TokenStream2, syn::Error> {
    if let TemplateExpr::InlineClosure { source } = &prop.expr {
        return match hoister {
            Some(h) if loop_vars.is_empty() => h.hoist(source, span),
            _ => emit_template_expr(&prop.expr, span, loop_vars),
        };
    }
    if let TemplateExpr::Literal(_) = &prop.expr {
        return emit_template_expr(&prop.expr, span, loop_vars);
    }
    if is_event_prop_name(&prop.name) {
        return emit_event_prop_value(prop, span, loop_vars, scanned_state);
    }
    let raw = emit_template_expr(&prop.expr, span, loop_vars)?;
    Ok(quote! { (#raw).clone() })
}

fn emit_event_prop_value(
    prop: &CompiledComponentProp,
    span: Span,
    loop_vars: &[String],
    scanned_state: Option<(&ScannedStateFile, &[CompiledNode])>,
) -> Result<TokenStream2, syn::Error> {
    match &prop.expr {
        TemplateExpr::Path(segs)
            if segs.len() >= 2 && segs.first().is_some_and(|s| !is_loop_var(s, loop_vars)) =>
        {
            let split = segs.len() - 1;
            let receiver = &segs[..split];
            let method = &segs[split];
            emit_wrapped_method_callback(
                &prop.name,
                MethodCallParts {
                    receiver,
                    method,
                    args: &[],
                },
                span,
                loop_vars,
                scanned_state,
            )
        }
        TemplateExpr::Call {
            receiver,
            method,
            args,
        } => emit_wrapped_method_callback(
            &prop.name,
            MethodCallParts {
                receiver,
                method,
                args,
            },
            span,
            loop_vars,
            scanned_state,
        ),
        _ => {
            let raw = emit_template_expr(&prop.expr, span, loop_vars)?;
            Ok(quote! { (#raw).clone() })
        }
    }
}

struct MethodCallParts<'a> {
    receiver: &'a [String],
    method: &'a str,
    args: &'a [TemplateExpr],
}

fn emit_wrapped_method_callback(
    prop_name: &str,
    call: MethodCallParts<'_>,
    span: Span,
    loop_vars: &[String],
    scanned_state: Option<(&ScannedStateFile, &[CompiledNode])>,
) -> Result<TokenStream2, syn::Error> {
    let MethodCallParts {
        receiver,
        method,
        args,
    } = call;
    let mut method_id = syn::parse_str::<Ident>(method)
        .map_err(|e| syn::Error::new(span, format!("Invalid method name `{method}`: {e}")))?;
    method_id.set_span(span);

    let mut clone_idents = Vec::new();
    let recv_expr = TemplateExpr::Path(receiver.to_vec());
    collect_free_idents_from_template_expr(&recv_expr, span, &[], &mut clone_idents)?;
    for arg in args {
        collect_free_idents_from_template_expr(arg, span, &[], &mut clone_idents)?;
    }
    let clone_stmts = emit_clone_lets(&clone_idents);

    let recv_toks = emit_template_expr(&recv_expr, span, loop_vars)?;
    let mut arg_toks = Vec::with_capacity(args.len());
    for arg in args {
        arg_toks.push(emit_template_expr(arg, span, loop_vars)?);
    }

    let scanned_arity = scanned_state.and_then(|(file, roots)| match receiver {
        [root] => file.find_method_arity(root, method, roots),
        _ => None,
    });
    let takes_payload = match scanned_arity {
        Some(n) => n > args.len(),
        None => !matches!(
            prop_name,
            "onclick"
                | "on_click"
                | "on_cancel"
                | "on_dismiss"
                | "on_action"
                | "on_prev"
                | "on_next"
        ),
    };
    if takes_payload {
        Ok(quote! {{
            #clone_stmts
            ::krui::Callback::new(move |__krui_ev_arg| {
                let _ = (#recv_toks).__krui_template_callable().#method_id(#(#arg_toks,)* __krui_ev_arg);
            })
        }})
    } else {
        Ok(quote! {{
            #clone_stmts
            ::krui::Callback::new(move |()| {
                let _ = (#recv_toks).__krui_template_callable().#method_id(#(#arg_toks),*);
            })
        }})
    }
}
