//! Control-flow (`<template if>` / `<template else>` / `<template each>`) code generation.

mod each_gen;
pub(super) use each_gen::{EachSpec, emit_each_node};

use super::emit_ctx::{CodegenCtx, EmitListFn, EmitScope, GeneratedBlock};
use super::expr_gen::{collect_child_tags, emit_expr};
use crate::expr_parse::Expr;
use crate::htmlx_parse::TemplateNode;
use crate::struct_analyze::kebab_to_pascal;
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use std::collections::BTreeSet;

pub(super) struct IfSpec<'a> {
    pub(super) cond: &'a Expr,
    pub(super) then_children: &'a [TemplateNode],
    pub(super) else_children: &'a [TemplateNode],
    pub(super) has_else: bool,
}

struct IfBranchIds {
    anchor_f: syn::Ident,
    branch_f: syn::Ident,
    parent_f: syn::Ident,
    branch_var: syn::Ident,
    enum_id: syn::Ident,
    then_id: syn::Ident,
    else_id: syn::Ident,
    has_else: bool,
}

pub(super) fn emit_if_node(
    ctx: &mut CodegenCtx<'_>,
    ir: IfSpec<'_>,
    scope: &EmitScope<'_>,
    emit_list: EmitListFn,
    out: &mut GeneratedBlock,
) -> syn::Result<()> {
    let id = ctx.alloc_id();
    let branch_var = format_ident!("__ui_b_{id}");
    let ids = IfBranchIds {
        anchor_f: format_ident!("anchor_{id}"),
        branch_f: format_ident!("branch_{id}"),
        parent_f: format_ident!("parent_{id}"),
        branch_var: branch_var.clone(),
        enum_id: format_ident!("UiIfState{}{}", ctx.spec.ident, id),
        then_id: format_ident!("UiIfThen{}{}", ctx.spec.ident, id),
        else_id: format_ident!("UiIfElse{}{}", ctx.spec.ident, id),
        has_else: ir.has_else,
    };
    let branch_scope = EmitScope {
        parent_ts: quote! { __ui_p },
        state_ts: quote! { #branch_var },
        loop_vars: scope.loop_vars,
        span: scope.span,
    };
    let then_blk = emit_list(ctx, ir.then_children, &branch_scope)?;
    let else_blk = emit_list(ctx, ir.else_children, &branch_scope)?;
    let bounds = collect_where_bounds(&[ir.then_children, ir.else_children]);
    register_if_types(ctx, &ids, &bounds, &then_blk.fields, &else_blk.fields);

    let (anchor_f, branch_f, parent_f, _enum_id) =
        (&ids.anchor_f, &ids.branch_f, &ids.parent_f, &ids.enum_id);
    let parent_ts = &scope.parent_ts;
    let state_ts = &scope.state_ts;
    push_if_fields(&ids, scope, &then_blk, &else_blk, out);
    out.mount.push(quote! {
        let #parent_f = #parent_ts;
        let #anchor_f = __tree.create_anchor(#parent_f);
    });
    let cond_ts = emit_expr(ir.cond, ctx.spec, scope.loop_vars);
    out.reconcile.push(emit_if_reconcile(
        &ids, state_ts, &cond_ts, &then_blk, &else_blk,
    ));
    out.dispatch.push(emit_if_dispatch(
        &ids,
        state_ts,
        &then_blk.dispatch,
        &else_blk.dispatch,
    ));
    out.apply_job.push(emit_if_dispatch(
        &ids,
        state_ts,
        &then_blk.apply_job,
        &else_blk.apply_job,
    ));
    out.drain_emits.push(emit_if_dispatch(
        &ids,
        state_ts,
        &then_blk.drain_emits,
        &else_blk.drain_emits,
    ));
    out.clear_emits.push(emit_if_dispatch(
        &ids,
        state_ts,
        &then_blk.clear_emits,
        &else_blk.clear_emits,
    ));
    out.flush_cmds.push(emit_if_dispatch(
        &ids,
        state_ts,
        &then_blk.flush_cmds,
        &else_blk.flush_cmds,
    ));
    if !then_blk.slot_lookup.is_empty() || !else_blk.slot_lookup.is_empty() {
        let (enum_id, branch_f, branch_var) = (&ids.enum_id, &ids.branch_f, &ids.branch_var);
        let (tsl, esl) = (&then_blk.slot_lookup, &else_blk.slot_lookup);
        let else_arm = if ids.has_else {
            quote! { #enum_id::Else(#branch_var) => { #(#esl)* } }
        } else {
            quote! {}
        };
        out.slot_lookup.push(quote! {
            match &#state_ts.#branch_f {
                #enum_id::Empty => {}
                #enum_id::Then(#branch_var) => { #(#tsl)* }
                #else_arm
            }
        });
    }
    let full_unmount = emit_if_teardown(
        &ids,
        quote! { #state_ts.#branch_f },
        &then_blk.unmount,
        &else_blk.unmount,
    );
    out.unmount
        .push(quote! { #full_unmount __tree.unmount(#state_ts.#anchor_f); });
    Ok(())
}

fn push_if_fields(
    ids: &IfBranchIds,
    scope: &EmitScope<'_>,
    then_blk: &GeneratedBlock,
    else_blk: &GeneratedBlock,
    out: &mut GeneratedBlock,
) {
    let (anchor_f, branch_f, parent_f, enum_id, branch_var) = (
        &ids.anchor_f,
        &ids.branch_f,
        &ids.parent_f,
        &ids.enum_id,
        &ids.branch_var,
    );
    let state_ts = &scope.state_ts;
    out.fields.extend([
        quote! { #anchor_f: ::ui::__private::BridgeNodeId },
        quote! { #parent_f: ::std::option::Option<::ui::__private::BridgeNodeId> },
        quote! { #branch_f: #enum_id<__Ctx> },
    ]);
    out.field_inits.extend([
        quote! { #anchor_f },
        quote! { #parent_f },
        quote! { #branch_f: #enum_id::Empty },
    ]);
    let (trc, erc) = (&then_blk.root_collect, &else_blk.root_collect);
    let else_rc_arm = if ids.has_else {
        quote! { #enum_id::Else(#branch_var) => { #(#erc)* } }
    } else {
        quote! {}
    };
    out.root_collect.push(quote! {
        match &#state_ts.#branch_f {
            #enum_id::Empty => {}
            #enum_id::Then(#branch_var) => { #(#trc)* }
            #else_rc_arm
        }
        __ui_out.push(#state_ts.#anchor_f);
    });
}

fn register_if_types(
    ctx: &mut CodegenCtx<'_>,
    ids: &IfBranchIds,
    bounds: &[TokenStream],
    then_fields: &[TokenStream],
    else_fields: &[TokenStream],
) {
    push_branch_struct(ctx, &ids.then_id, bounds, then_fields);
    if ids.has_else {
        push_branch_struct(ctx, &ids.else_id, bounds, else_fields);
    }
    let bound_clause = if bounds.is_empty() {
        quote! {}
    } else {
        quote! { where #(#bounds,)* }
    };
    let else_var = if ids.has_else {
        let else_id = &ids.else_id;
        quote! { Else(::std::boxed::Box<#else_id<__Ctx>>), }
    } else {
        quote! {}
    };
    let (enum_id, then_id) = (&ids.enum_id, &ids.then_id);
    ctx.extra_defs.push(quote! {
        #[doc(hidden)]
        pub enum #enum_id<__Ctx> #bound_clause {
            Empty,
            Then(::std::boxed::Box<#then_id<__Ctx>>),
            #else_var
        }
    });
}

pub(super) fn collect_where_bounds(lists: &[&[TemplateNode]]) -> Vec<TokenStream> {
    let mut tags = BTreeSet::new();
    for list in lists {
        collect_child_tags(list, &mut tags);
    }
    tags.into_iter()
        .map(|kebab| {
            let ty = format_ident!("{}", kebab_to_pascal(&kebab));
            quote! { #ty: ::ui::__private::ComponentInstance<__Ctx> }
        })
        .collect()
}

pub(super) fn push_branch_struct(
    ctx: &mut CodegenCtx<'_>,
    ident: &syn::Ident,
    where_bounds: &[TokenStream],
    fields: &[TokenStream],
) {
    let bound_clause = if where_bounds.is_empty() {
        quote! {}
    } else {
        quote! { where #(#where_bounds,)* }
    };
    ctx.extra_defs.push(quote! {
        #[doc(hidden)]
        pub struct #ident<__Ctx> #bound_clause {
            #(#fields,)*
            _ctx: ::std::marker::PhantomData<fn(&__Ctx)>,
        }
    });
}

fn emit_if_teardown(
    ids: &IfBranchIds,
    target: TokenStream,
    then_unmount: &[TokenStream],
    else_unmount: &[TokenStream],
) -> TokenStream {
    let (enum_id, branch_var) = (&ids.enum_id, &ids.branch_var);
    if ids.has_else {
        quote! {
            match #target {
                #enum_id::Empty => {}
                #enum_id::Then(#branch_var) => { let #branch_var = *#branch_var; #(#then_unmount)* }
                #enum_id::Else(#branch_var) => { let #branch_var = *#branch_var; #(#else_unmount)* }
            }
        }
    } else {
        quote! {
            if let #enum_id::Then(#branch_var) = #target { let #branch_var = *#branch_var; #(#then_unmount)* }
        }
    }
}

fn emit_if_dispatch(
    ids: &IfBranchIds,
    state_ts: &TokenStream,
    then_stmts: &[TokenStream],
    else_stmts: &[TokenStream],
) -> TokenStream {
    let (enum_id, branch_f, branch_var) = (&ids.enum_id, &ids.branch_f, &ids.branch_var);
    let e_arm = if ids.has_else {
        quote! { #enum_id::Else(#branch_var) => { #(#else_stmts)* } }
    } else {
        quote! {}
    };
    quote! {
        match &mut #state_ts.#branch_f {
            #enum_id::Empty => {}
            #enum_id::Then(#branch_var) => { #(#then_stmts)* }
            #e_arm
        }
    }
}

fn emit_if_swap_branch(
    ids: &IfBranchIds,
    state_ts: &TokenStream,
    old_teardown: &TokenStream,
    branch_struct: &syn::Ident,
    variant: &syn::Ident,
    blk: &GeneratedBlock,
) -> TokenStream {
    let (enum_id, branch_f, parent_f, anchor_f, branch_var) = (
        &ids.enum_id,
        &ids.branch_f,
        &ids.parent_f,
        &ids.anchor_f,
        &ids.branch_var,
    );
    let (bm, bfi, br, brc) = (
        &blk.mount,
        &blk.field_inits,
        &blk.reconcile,
        &blk.root_collect,
    );
    quote! {
        let __ui_old = ::std::mem::replace(&mut #state_ts.#branch_f, #enum_id::Empty);
        #old_teardown
        let mut #branch_var = { let __ui_p = #state_ts.#parent_f; #(#bm)* #branch_struct { #(#bfi,)* _ctx: ::std::marker::PhantomData } };
        let mut __ui_roots: ::std::vec::Vec<::ui::__private::BridgeNodeId> = ::std::vec::Vec::new();
        {
            let __ui_out = &mut __ui_roots;
            #(#brc)*
        }
        __tree.place_nodes_before_anchor(#state_ts.#parent_f, #state_ts.#anchor_f, &__ui_roots);
        #(#br)*
        #state_ts.#branch_f = #enum_id::#variant(::std::boxed::Box::new(#branch_var));
    }
}

fn emit_if_reconcile(
    ids: &IfBranchIds,
    state_ts: &TokenStream,
    cond_ts: &TokenStream,
    then_blk: &GeneratedBlock,
    else_blk: &GeneratedBlock,
) -> TokenStream {
    let (enum_id, branch_f, parent_f, anchor_f, branch_var) = (
        &ids.enum_id,
        &ids.branch_f,
        &ids.parent_f,
        &ids.anchor_f,
        &ids.branch_var,
    );
    let old_teardown = emit_if_teardown(
        ids,
        quote! { __ui_old },
        &then_blk.unmount,
        &else_blk.unmount,
    );
    let then_variant = format_ident!("Then");
    let else_variant = format_ident!("Else");
    let tr = &then_blk.reconcile;
    let er = &else_blk.reconcile;
    let then_swap = emit_if_swap_branch(
        ids,
        state_ts,
        &old_teardown,
        &ids.then_id,
        &then_variant,
        then_blk,
    );
    let false_arm = if ids.has_else {
        let else_swap = emit_if_swap_branch(
            ids,
            state_ts,
            &old_teardown,
            &ids.else_id,
            &else_variant,
            else_blk,
        );
        quote! {
            (false, #enum_id::Else(#branch_var)) => { #(#er)* }
            (false, _) => { #else_swap }
        }
    } else {
        quote! {
            (false, #enum_id::Empty) => {}
            (false, _) => {
                let __ui_old = ::std::mem::replace(&mut #state_ts.#branch_f, #enum_id::Empty);
                #old_teardown
                __tree.place_nodes_before_anchor(#state_ts.#parent_f, #state_ts.#anchor_f, &[]);
            }
        }
    };
    quote! {
        let __ui_cond = #cond_ts;
        match (__ui_cond, &mut #state_ts.#branch_f) {
            (true, #enum_id::Then(#branch_var)) => { #(#tr)* }
            (true, _) => { #then_swap }
            #false_arm
        }
    }
}
