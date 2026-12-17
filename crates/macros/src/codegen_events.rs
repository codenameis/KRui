//! Procedural macro code generation for element event, boolean state, and two-way bindings.

use crate::expr_vars::{
    collect_free_idents_from_template_expr, emit_binding_expr, emit_clone_lets, emit_template_expr,
    is_loop_var, try_parse_loop_var_field_path, InlineClosureHoister,
};
use crate::plain_impl_scan::ScannedStateFile;
use krui_compiler::{CompiledBoolAttr, CompiledNode, TemplateExpr};
use proc_macro2::{Ident, Span, TokenStream as TokenStream2};
use quote::{format_ident, quote};

/// Emits dynamic-only boolean bindings and event/two-way handlers (`Static` bool attrs live in `StaticNodeDesc`).
pub(crate) fn emit_dynamic_element_event_bindings(
    node: &CompiledNode,
    span: Span,
    loop_vars: &[String],
    mut hoister: Option<&mut InlineClosureHoister>,
    scanned_state: Option<(&ScannedStateFile, &[CompiledNode])>,
) -> Result<TokenStream2, syn::Error> {
    let bool_stmts = emit_dynamic_bool_attrs(node, span, loop_vars)?;
    let checked_resync =
        crate::codegen_controlled::emit_controlled_checked_resync(node, span, loop_vars)?;
    let bind_checked_stmt = emit_bind_checked_stmt(node, span, loop_vars)?;
    let (resync_decl, resync_ident) =
        match crate::codegen_controlled::emit_controlled_value_resync_helper(node, span, loop_vars)?
        {
            Some((decl, id)) => (decl, Some(id)),
            None => (quote! {}, None),
        };
    let input_stmt = emit_input_value_binding(
        node,
        span,
        loop_vars,
        hoister.as_deref_mut(),
        scanned_state,
        resync_ident.as_ref(),
    )?;
    let change_stmt = emit_change_value_binding(
        node,
        span,
        loop_vars,
        hoister.as_deref_mut(),
        scanned_state,
        resync_ident.as_ref(),
    )?;
    let keydown_stmt = emit_opt_binding(
        &node.on_keydown,
        span,
        format_ident!("set_on_keydown"),
        loop_vars,
        hoister.as_deref_mut(),
    )?;
    let canvas_stmt = emit_opt_binding(
        &node.canvas_draw,
        span,
        format_ident!("set_canvas_draw"),
        loop_vars,
        hoister.as_deref_mut(),
    )?;
    let lifecycle_stmt = emit_focus_and_pointer_event_bindings(node, span, loop_vars, hoister)?;
    Ok(quote! {
        #bool_stmts #checked_resync #bind_checked_stmt #lifecycle_stmt
        #resync_decl #input_stmt #change_stmt #keydown_stmt #canvas_stmt
    })
}

fn emit_dynamic_bool_attrs(
    node: &CompiledNode,
    span: Span,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    let dyn_only = |opt: &Option<CompiledBoolAttr>| -> Option<CompiledBoolAttr> {
        match opt {
            Some(d @ CompiledBoolAttr::Dynamic { .. }) => Some(d.clone()),
            _ => None,
        }
    };
    let disabled_stmt = emit_bool_attr_binding(
        &dyn_only(&node.disabled),
        span,
        format_ident!("set_disabled"),
        format_ident!("bind_disabled"),
        loop_vars,
    )?;
    let required_stmt = emit_bool_attr_binding(
        &dyn_only(&node.required),
        span,
        format_ident!("set_required"),
        format_ident!("bind_required"),
        loop_vars,
    )?;
    let checked_stmt = emit_bool_attr_binding(
        &dyn_only(&node.checked),
        span,
        format_ident!("set_checked"),
        format_ident!("bind_checked"),
        loop_vars,
    )?;
    Ok(quote! { #disabled_stmt #required_stmt #checked_stmt })
}

#[expect(
    dead_code,
    reason = "Shared module or feature-gated item unused in this target"
)]
pub(crate) fn emit_element_event_bindings(
    node: &CompiledNode,
    span: Span,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    let disabled_stmt = emit_bool_attr_binding(
        &node.disabled,
        span,
        format_ident!("set_disabled"),
        format_ident!("bind_disabled"),
        loop_vars,
    )?;
    let required_stmt = emit_bool_attr_binding(
        &node.required,
        span,
        format_ident!("set_required"),
        format_ident!("bind_required"),
        loop_vars,
    )?;
    let checked_stmt = emit_bool_attr_binding(
        &node.checked,
        span,
        format_ident!("set_checked"),
        format_ident!("bind_checked"),
        loop_vars,
    )?;
    let bind_checked_stmt = emit_bind_checked_stmt(node, span, loop_vars)?;
    let input_stmt = emit_input_value_binding(node, span, loop_vars, None, None, None)?;
    let change_stmt = emit_opt_binding(
        &node.on_change,
        span,
        format_ident!("set_on_change"),
        loop_vars,
        None,
    )?;
    let keydown_stmt = emit_opt_binding(
        &node.on_keydown,
        span,
        format_ident!("set_on_keydown"),
        loop_vars,
        None,
    )?;
    let canvas_stmt = emit_opt_binding(
        &node.canvas_draw,
        span,
        format_ident!("set_canvas_draw"),
        loop_vars,
        None,
    )?;
    let lifecycle_stmt = emit_focus_and_pointer_event_bindings(node, span, loop_vars, None)?;
    Ok(quote! {
        #disabled_stmt #required_stmt #checked_stmt #bind_checked_stmt #lifecycle_stmt
        #input_stmt #change_stmt #keydown_stmt #canvas_stmt
    })
}

fn emit_bool_attr_binding(
    opt_attr: &Option<CompiledBoolAttr>,
    span: Span,
    static_m: Ident,
    dyn_m: Ident,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    match opt_attr {
        None => Ok(quote! {}),
        Some(CompiledBoolAttr::Static(val)) => Ok(quote! { __tree.#static_m(__node_id, #val); }),
        Some(CompiledBoolAttr::Dynamic { expr, .. }) => {
            if let Some((lv, fields)) = try_parse_loop_var_field_path(expr, span, loop_vars)? {
                return Ok(quote! {
                    __tree.#dyn_m(__node_id, move || {
                        #lv.try_with(|__v| {
                            ::krui::KruiBoolCondition::eval_krui_bool(&(__v #( . #fields )*))
                        })
                        .unwrap_or(false)
                    });
                });
            }
            let expr_toks = emit_template_expr(expr, span, loop_vars)?;
            let mut idents = Vec::new();
            collect_free_idents_from_template_expr(expr, span, loop_vars, &mut idents)?;
            let clones = emit_clone_lets(&idents);
            Ok(quote! {
                {
                    #clones
                    __tree.#dyn_m(__node_id, move || ::krui::KruiBoolCondition::eval_krui_bool(&(#expr_toks)));
                }
            })
        }
    }
}

fn emit_bind_checked_stmt(
    node: &CompiledNode,
    span: Span,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    let Some(bind_chk_expr) = &node.bind_checked else {
        return Ok(quote! {});
    };
    let bind_expr = emit_binding_expr(bind_chk_expr, span, loop_vars)?;
    let read_stmt = if node.checked.is_none() {
        quote! {
            let __bind_chk_read = (#bind_expr).clone();
            __tree.bind_checked(__node_id, move || {
                ::krui::KruiBoolCondition::eval_krui_bool(&__bind_chk_read)
            });
        }
    } else {
        quote! {}
    };
    Ok(quote! {{
        #read_stmt
        let __bind_chk = (#bind_expr).clone();
        __tree.set_on_checked_change(__node_id, move |__checked: bool| {
            __bind_chk.set(__checked);
        });
    }})
}

fn emit_input_value_binding(
    node: &CompiledNode,
    span: Span,
    loop_vars: &[String],
    hoister: Option<&mut InlineClosureHoister>,
    scanned_state: Option<(&ScannedStateFile, &[CompiledNode])>,
    resync_ident: Option<&TokenStream2>,
) -> Result<TokenStream2, syn::Error> {
    if let Some(bind_val_expr) = &node.bind_value {
        let bind_expr = emit_binding_expr(bind_val_expr, span, loop_vars)?;
        let read_stmt = if node.text_parts.is_empty() {
            quote! {
                let __bind_sig_read = (#bind_expr).clone();
                __tree.bind_dynamic_text(__node_id, move || {
                    let __raw = ::std::format!("{}", __bind_sig_read.get());
                    ::krui::sanitize_untrusted_text(&__raw)
                });
            }
        } else {
            quote! {}
        };
        Ok(quote! {{
            #read_stmt
            let __bind_sig = (#bind_expr).clone();
            __tree.set_on_input(__node_id, move |__val: ::std::string::String| {
                ::krui::KruiBindableSignal::set_from_krui_input(&__bind_sig, __val);
            });
        }})
    } else if node.on_input.is_some() {
        crate::codegen_controlled::emit_value_handler_binding(
            &node.on_input,
            format_ident!("set_on_input"),
            resync_ident,
            crate::codegen_controlled::ValueHandlerCtx {
                span,
                loop_vars,
                hoister,
                scanned_state,
            },
        )
    } else if let Some(resync) = resync_ident {
        Ok(quote! { __tree.set_on_input(__node_id, ::std::rc::Rc::clone(&#resync)); })
    } else {
        Ok(quote! {})
    }
}

fn emit_change_value_binding(
    node: &CompiledNode,
    span: Span,
    loop_vars: &[String],
    hoister: Option<&mut InlineClosureHoister>,
    scanned_state: Option<(&ScannedStateFile, &[CompiledNode])>,
    resync_ident: Option<&TokenStream2>,
) -> Result<TokenStream2, syn::Error> {
    if node.on_change.is_some() {
        crate::codegen_controlled::emit_value_handler_binding(
            &node.on_change,
            format_ident!("set_on_change"),
            resync_ident,
            crate::codegen_controlled::ValueHandlerCtx {
                span,
                loop_vars,
                hoister,
                scanned_state,
            },
        )
    } else if let Some(resync) = resync_ident {
        Ok(quote! { __tree.set_on_change(__node_id, ::std::rc::Rc::clone(&#resync)); })
    } else {
        Ok(quote! {})
    }
}

fn emit_focus_and_pointer_event_bindings(
    node: &CompiledNode,
    span: Span,
    loop_vars: &[String],
    mut hoister: Option<&mut InlineClosureHoister>,
) -> Result<TokenStream2, syn::Error> {
    let click_stmt = emit_action_binding(
        &node.on_click,
        span,
        ActionBindingTarget {
            path_method: format_ident!("bind_click"),
            closure_method: format_ident!("set_on_click"),
            is_unit_action: true,
        },
        loop_vars,
        hoister.as_deref_mut(),
    )?;
    let mut stmts = vec![click_stmt];
    for (expr, method_name, is_unit_action) in [
        (&node.on_focus, "set_on_focus", true),
        (&node.on_blur, "set_on_blur", true),
        (&node.on_pointer_down, "set_on_pointer_down", false),
        (&node.on_pointer_up, "set_on_pointer_up", false),
        (&node.on_pointer_move, "set_on_pointer_move", false),
        (&node.on_context_menu, "set_on_context_menu", false),
        (&node.on_wheel, "set_on_wheel", false),
        (&node.on_swipe, "set_on_swipe", false),
        (&node.on_pinch, "set_on_pinch", false),
        (&node.on_long_press, "set_on_long_press", false),
        (&node.on_scroll, "set_on_scroll", true),
        (&node.on_submit, "set_on_submit", true),
        (&node.on_reset, "set_on_reset", true),
    ] {
        let m = format_ident!("{method_name}");
        stmts.push(emit_action_binding(
            expr,
            span,
            ActionBindingTarget {
                path_method: m.clone(),
                closure_method: m,
                is_unit_action,
            },
            loop_vars,
            hoister.as_deref_mut(),
        )?);
    }
    Ok(quote! { #(#stmts)* })
}

struct ActionBindingTarget {
    path_method: Ident,
    closure_method: Ident,
    is_unit_action: bool,
}

fn emit_action_binding(
    opt_expr: &Option<TemplateExpr>,
    span: Span,
    target: ActionBindingTarget,
    loop_vars: &[String],
    hoister: Option<&mut InlineClosureHoister>,
) -> Result<TokenStream2, syn::Error> {
    let ActionBindingTarget {
        path_method,
        closure_method,
        is_unit_action,
    } = target;
    let Some(expr) = opt_expr else {
        return Ok(quote! {});
    };
    match expr {
        TemplateExpr::Path(segs)
            if segs.len() >= 2
                && segs.first().is_some_and(|s| !is_loop_var(s, loop_vars))
                && is_unit_action =>
        {
            let split = segs.len() - 1;
            let recv_expr = TemplateExpr::Path(segs[..split].to_vec());
            let method_str = &segs[split];
            let mut m_id = syn::parse_str::<Ident>(method_str).map_err(|e| {
                syn::Error::new(span, format!("Invalid method name `{method_str}`: {e}"))
            })?;
            m_id.set_span(span);
            let recv_toks = emit_template_expr(&recv_expr, span, loop_vars)?;
            let mut idents = Vec::new();
            collect_free_idents_from_template_expr(&recv_expr, span, &[], &mut idents)?;
            let clones = emit_clone_lets(&idents);
            Ok(quote! {{
                #clones
                __tree.#closure_method(__node_id, move || {
                    ::krui::ClickActionResult::invoke_click_result(
                        (#recv_toks).__krui_template_callable().#m_id()
                    );
                });
            }})
        }
        TemplateExpr::Path(segs) if segs.first().is_some_and(|s| !is_loop_var(s, loop_vars)) => {
            let expr_tokens = emit_template_expr(expr, span, loop_vars)?;
            Ok(quote! {
                __tree.#path_method(__node_id, (#expr_tokens).clone());
            })
        }
        TemplateExpr::InlineClosure { source } => {
            let expr_tokens = match hoister {
                Some(h) if loop_vars.is_empty() => h.hoist(source, span)?,
                _ => emit_template_expr(expr, span, loop_vars)?,
            };
            Ok(quote! {
                __tree.#path_method(__node_id, #expr_tokens);
            })
        }
        _ => {
            let expr_tokens = emit_template_expr(expr, span, loop_vars)?;
            let mut idents = Vec::new();
            collect_free_idents_from_template_expr(expr, span, &[], &mut idents)?;
            let clone_stmts = emit_clone_lets(&idents);
            Ok(quote! {
                {
                    #clone_stmts
                    __tree.#closure_method(__node_id, move || {
                        ::krui::ClickActionResult::invoke_click_result(#expr_tokens);
                    });
                }
            })
        }
    }
}

fn emit_opt_binding(
    opt_expr: &Option<TemplateExpr>,
    span: Span,
    method: Ident,
    loop_vars: &[String],
    hoister: Option<&mut InlineClosureHoister>,
) -> Result<TokenStream2, syn::Error> {
    match opt_expr {
        Some(TemplateExpr::InlineClosure { source }) => {
            let e = match hoister {
                Some(h) if loop_vars.is_empty() => h.hoist(source, span)?,
                _ => emit_binding_expr(
                    &TemplateExpr::InlineClosure {
                        source: source.clone(),
                    },
                    span,
                    loop_vars,
                )?,
            };
            Ok(quote! { __tree.#method(__node_id, #e); })
        }
        Some(s) => {
            let e = emit_binding_expr(s, span, loop_vars)?;
            Ok(quote! { __tree.#method(__node_id, (#e).clone()); })
        }
        None => Ok(quote! {}),
    }
}
