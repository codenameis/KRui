//! Keyed `<template each>` list code generation for `ui-macros`.

use super::{collect_where_bounds, push_branch_struct};
use crate::codegen::emit_ctx::{CodegenCtx, EmitListFn, EmitScope, GeneratedBlock};
use crate::codegen::expr_gen::emit_expr;
use crate::expr_parse::Expr;
use crate::htmlx_parse::TemplateNode;
use proc_macro2::TokenStream;
use quote::{format_ident, quote};

pub(in crate::codegen) struct EachSpec<'a> {
    pub(in crate::codegen) item_var: &'a str,
    pub(in crate::codegen) list_expr: &'a Expr,
    pub(in crate::codegen) key_expr: &'a Expr,
    pub(in crate::codegen) children: &'a [TemplateNode],
}

struct EachReconcileTarget<'a> {
    state_ts: &'a TokenStream,
    each_f: &'a syn::Ident,
    item_struct: &'a syn::Ident,
    loop_ident: &'a syn::Ident,
    list_ts: &'a TokenStream,
    key_ts: &'a TokenStream,
}

pub(in crate::codegen) fn emit_each_node(
    ctx: &mut CodegenCtx<'_>,
    ir: EachSpec<'_>,
    scope: &EmitScope<'_>,
    emit_list: EmitListFn,
    out: &mut GeneratedBlock,
) -> syn::Result<()> {
    let id = ctx.alloc_id();
    let anchor_f = format_ident!("anchor_{id}");
    let each_f = format_ident!("each_{id}");
    let item_struct = format_ident!("UiEachState{}{}", ctx.spec.ident, id);
    let loop_ident = format_ident!("{}", ir.item_var);

    let mut inner_vars = scope.loop_vars.to_vec();
    inner_vars.push(ir.item_var.to_string());
    let inner_scope = EmitScope {
        parent_ts: quote! { __ui_p },
        state_ts: quote! { __ui_entry_state },
        loop_vars: &inner_vars,
        span: scope.span,
    };
    let body = emit_list(ctx, ir.children, &inner_scope)?;
    let bounds = collect_where_bounds(&[ir.children]);
    push_branch_struct(ctx, &item_struct, &bounds, &body.fields);

    let parent_ts = &scope.parent_ts;
    let state_ts = &scope.state_ts;
    out.fields.extend([
        quote! { #anchor_f: ::ui::__private::BridgeNodeId },
        quote! { #each_f: ::ui::__private::KeyedListState<::ui::__private::AnyListKey, #item_struct<__Ctx>> },
    ]);
    out.field_inits
        .extend([quote! { #anchor_f }, quote! { #each_f }]);
    let brc = &body.root_collect;
    out.root_collect.push(quote! {
        for __ui_entry in #state_ts.#each_f.entries() {
            let __ui_entry_state = &__ui_entry.state;
            #(#brc)*
        }
        __ui_out.push(#state_ts.#anchor_f);
    });
    out.mount.push(quote! {
        let #anchor_f = __tree.create_anchor(#parent_ts);
        let #each_f = ::ui::__private::KeyedListState::new(#parent_ts, #anchor_f);
    });

    let list_ts = emit_expr(ir.list_expr, ctx.spec, scope.loop_vars);
    let key_ts = emit_expr(ir.key_expr, ctx.spec, &inner_vars);
    let rec_target = EachReconcileTarget {
        state_ts,
        each_f: &each_f,
        item_struct: &item_struct,
        loop_ident: &loop_ident,
        list_ts: &list_ts,
        key_ts: &key_ts,
    };
    out.reconcile.push(emit_each_reconcile(&rec_target, &body));
    let (bd, bj, be, bc, bf, bu) = (
        body.dispatch,
        body.apply_job,
        body.drain_emits,
        body.clear_emits,
        body.flush_cmds,
        body.unmount,
    );
    out.dispatch.push(quote! {
        for __ui_entry in #state_ts.#each_f.entries_mut() { let __ui_entry_state = &mut __ui_entry.state; #(#bd)* }
    });
    out.apply_job.push(quote! {
        for __ui_entry in #state_ts.#each_f.entries_mut() { let __ui_entry_state = &mut __ui_entry.state; #(#bj)* }
    });
    out.drain_emits.push(quote! {
        for __ui_entry in #state_ts.#each_f.entries_mut() { let __ui_entry_state = &mut __ui_entry.state; #(#be)* }
    });
    out.clear_emits.push(quote! {
        for __ui_entry in #state_ts.#each_f.entries_mut() { let __ui_entry_state = &mut __ui_entry.state; #(#bc)* }
    });
    if !bf.is_empty() {
        out.flush_cmds.push(quote! {
            for __ui_entry in #state_ts.#each_f.entries_mut() { let __ui_entry_state = &mut __ui_entry.state; #(#bf)* }
        });
    }
    out.unmount.push(quote! {
        #state_ts.#each_f.unmount_all(__tree, |__tree, __ui_entry_state| { #(#bu)* });
    });
    Ok(())
}

fn emit_each_reconcile(target: &EachReconcileTarget<'_>, body: &GeneratedBlock) -> TokenStream {
    let (state_ts, each_f, item_struct, loop_ident, list_ts, key_ts) = (
        target.state_ts,
        target.each_f,
        target.item_struct,
        target.loop_ident,
        target.list_ts,
        target.key_ts,
    );
    let (bm, bfi, br, brc, bu) = (
        &body.mount,
        &body.field_inits,
        &body.reconcile,
        &body.root_collect,
        &body.unmount,
    );
    quote! {
        let __ui_items = (#list_ts)
            .iter()
            .map(|#loop_ident| (::ui::__private::AnyListKey::new((#key_ts).clone()), #loop_ident))
            .collect::<::std::vec::Vec<_>>();
        #state_ts.#each_f.reconcile(
            __tree,
            __ui_items,
            ::ui::__private::KeyedListOps {
                mount: &mut |__tree, __ui_p, __ui_item_ref| {
                    let #loop_ident = *__ui_item_ref;
                    let _ = &#loop_ident;
                    let __ui_entry_state = { #(#bm)* #item_struct { #(#bfi,)* _ctx: ::std::marker::PhantomData } };
                    __ui_entry_state
                },
                update: &mut |__tree, __ui_entry_state, __ui_item_ref| { let #loop_ident = *__ui_item_ref; #(#br)* },
                roots_of: &mut |__ui_entry_state, __ui_out| { #(#brc)* },
                unmount: &mut |__tree, __ui_entry_state| { #(#bu)* },
            },
        );
    }
}
