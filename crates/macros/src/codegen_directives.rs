//! Procedural macro code generation for `use:<action>` and `use:<action>={expr}` directives.

use crate::expr_vars::{
    collect_free_idents_from_template_expr, emit_clone_lets, emit_template_expr,
    InlineClosureHoister,
};
use krui_compiler::{CompiledNode, TemplateExpr};
use proc_macro2::{Ident, Span, TokenStream as TokenStream2};
use quote::quote;

/// Emits `__tree.attach_bare_directive` / `__tree.attach_directive` statements for all `use:*` directives on `node`.
pub(crate) fn emit_directive_bindings(
    node: &CompiledNode,
    span: Span,
    loop_vars: &[String],
    mut hoister: Option<&mut InlineClosureHoister>,
) -> Result<TokenStream2, syn::Error> {
    if node.directives.is_empty() {
        return Ok(quote! {});
    }
    let mut stmts = Vec::with_capacity(node.directives.len());
    for dir in &node.directives {
        let mut action_ident = syn::parse_str::<Ident>(&dir.name).map_err(|err| {
            syn::Error::new(
                span,
                format!("Invalid directive action identifier `{}`: {err}", dir.name),
            )
        })?;
        action_ident.set_span(span);

        match &dir.expr {
            None => {
                stmts.push(quote! {{
                    let __krui_dir_action = (#action_ident).clone();
                    __tree.attach_bare_directive(__node_id, __krui_dir_action);
                }});
            }
            Some(expr) => {
                let mut free_idents = Vec::new();
                collect_free_idents_from_template_expr(expr, span, loop_vars, &mut free_idents)?;
                let clones = emit_clone_lets(&free_idents);
                let opts_fn_toks = match expr {
                    TemplateExpr::InlineClosure { source } => {
                        let closure_toks = match hoister.as_deref_mut() {
                            Some(h) if loop_vars.is_empty() => h.hoist(source, span)?,
                            _ => emit_template_expr(expr, span, loop_vars)?,
                        };
                        quote! { move || { #closure_toks } }
                    }
                    _ => {
                        let raw = emit_template_expr(expr, span, loop_vars)?;
                        quote! {
                            move || {
                                let __krui_dir_arg = #raw;
                                (&::krui::__private::core::DirectiveArgProbe(&__krui_dir_arg))
                                    .eval_directive_arg()
                            }
                        }
                    }
                };
                stmts.push(quote! {{
                    #clones
                    use ::krui::__private::core::FallbackDirectiveArg as _;
                    let _ = || {
                        let __p = ::krui::__private::core::DirectiveArgProbe(&());
                        let _: () = (&__p).eval_directive_arg();
                    };
                    let __krui_dir_action = (#action_ident).clone();
                    __tree.attach_directive(
                        __node_id,
                        #opts_fn_toks,
                        __krui_dir_action,
                    );
                }});
            }
        }
    }
    Ok(quote! { #(#stmts)* })
}
