//! Event, text, and custom-component node emission helpers for `codegen`.

use super::control_flow::{collect_where_bounds, push_branch_struct};
use super::emit_ctx::{CodegenCtx, EmitListFn, EmitScope, GeneratedBlock};
use super::expr_gen::{EventPayloadKind, emit_expr, emit_text_format, parse_html_event_spec};
use crate::htmlx_parse::{ComponentIr, EventArg, EventBinding, TemplateNode, TextPart};
use crate::struct_analyze::kebab_to_pascal;
use crate::struct_analyze::kebab_to_snake;
use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};

pub(super) struct HtmlEventTarget<'a> {
    pub(super) id: usize,
    pub(super) eidx: usize,
    pub(super) el_f: &'a syn::Ident,
    pub(super) state_ts: &'a TokenStream,
    pub(super) span: Span,
    pub(super) invalidate_on_input: &'a [syn::Ident],
    pub(super) spec: &'a crate::struct_analyze::ComponentSpec,
}

struct CompClassTarget<'a> {
    id: usize,
    cf: &'a syn::Ident,
    cs: &'a syn::Ident,
    scope: &'a EmitScope<'a>,
}

pub(super) fn emit_html_event(
    ev: &EventBinding,
    target: &HtmlEventTarget<'_>,
    out: &mut GeneratedBlock,
) -> syn::Result<()> {
    let spec = parse_html_event_spec(&ev.kebab_name, target.span)?;
    if ev.stop_propagation && !spec.allows_stop {
        return Err(syn::Error::new(
            target.span,
            format!("`.stop` modifier is not supported on `@{}`", ev.kebab_name),
        ));
    }
    if ev.prevent_default && !spec.allows_prevent {
        return Err(syn::Error::new(
            target.span,
            format!(
                "`.prevent` modifier is not supported on `@{}`; supported on `@wheel` and `@contextmenu`",
                ev.kebab_name
            ),
        ));
    }
    let ev_f = format_ident!("ev_{}_{}", target.id, target.eidx);
    let el_f = target.el_f;
    let handler = super::parse_ident(&ev.handler, target.span)?;
    let stop = ev.stop_propagation;
    let prevent = ev.prevent_default;
    let kind_v = &spec.event_kind_variant;
    let payload_v = &spec.payload_variant;
    out.fields
        .push(quote! { #ev_f: ::ui::__private::EventTargetId });
    out.field_inits.push(quote! { #ev_f });
    out.mount
        .push(quote! { let #ev_f = __runtime.next_event_target_id(); });
    out.mount.push(quote! {
        __tree.set_event_listener(
            #el_f,
            ::ui::__private::UiDomEventKind::#kind_v,
            ::ui::__private::EventModifiers { stop_propagation: #stop, prevent_default: #prevent },
            #ev_f,
        );
    });
    out.dispatch.push(emit_html_event_dispatch(
        ev, &spec, target, &ev_f, &handler, payload_v,
    )?);
    Ok(())
}

fn emit_html_event_dispatch(
    ev: &EventBinding,
    spec: &super::expr_gen::HtmlEventSpec,
    target: &HtmlEventTarget<'_>,
    ev_f: &syn::Ident,
    handler: &syn::Ident,
    payload_v: &syn::Ident,
) -> syn::Result<TokenStream> {
    let state_ts = target.state_ts;
    let is_input_ev = matches!(ev.kebab_name.as_str(), "input" | "change");
    let invalidate = if is_input_ev {
        let fields = target.invalidate_on_input;
        quote! { #(#state_ts.#fields = ::std::option::Option::None;)* }
    } else {
        quote! {}
    };
    let call = match (&ev.arg, spec.payload_kind) {
        (EventArg::Expr(arg_expr), _) => {
            let arg_ts = emit_expr(arg_expr, target.spec, &[]);
            quote! {
                let __arg = #arg_ts;
                self.#handler(__arg);
            }
        }
        (EventArg::Auto, EventPayloadKind::None) => {
            return Ok(quote! {
                if __event.target == #state_ts.#ev_f
                    && ::std::matches!(&__event.kind, ::ui::__private::EventKind::#payload_v)
                {
                    __state.__ui_self_dirty = true;
                    self.#handler();
                    return true;
                }
            });
        }
        (EventArg::Auto, EventPayloadKind::StringValue | EventPayloadKind::Key) => {
            quote! { ::ui::__private::dispatch_event_handler(self, __val.clone(), Self::#handler); }
        }
        (EventArg::Auto, EventPayloadKind::Pointer | EventPayloadKind::Wheel) => {
            quote! { ::ui::__private::dispatch_event_handler(self, *__val, Self::#handler); }
        }
    };
    if spec.payload_kind == EventPayloadKind::None {
        return Ok(quote! {
            if __event.target == #state_ts.#ev_f
                && ::std::matches!(&__event.kind, ::ui::__private::EventKind::#payload_v)
            {
                __state.__ui_self_dirty = true;
                #call
                return true;
            }
        });
    }
    Ok(quote! {
        if __event.target == #state_ts.#ev_f {
            if let ::ui::__private::EventKind::#payload_v(__val) = &__event.kind {
                __state.__ui_self_dirty = true;
                #invalidate
                #call
                return true;
            }
        }
    })
}

pub(super) fn emit_text_node(
    ctx: &mut CodegenCtx<'_>,
    parts: &[TextPart],
    scope: &EmitScope<'_>,
    out: &mut GeneratedBlock,
) {
    let id = ctx.alloc_id();
    let el_f = format_ident!("el_{id}");
    let (fmt_ts, is_dyn) = emit_text_format(parts, ctx.spec, scope.loop_vars);
    let parent_ts = &scope.parent_ts;
    let state_ts = &scope.state_ts;
    out.fields
        .push(quote! { #el_f: ::ui::__private::BridgeNodeId });
    out.field_inits.push(quote! { #el_f });
    out.root_collect
        .push(quote! { __ui_out.push(#state_ts.#el_f); });
    out.mount
        .push(quote! { let #el_f = __tree.create_element(#parent_ts, "span"); });
    if is_dyn {
        let txt_f = format_ident!("txt_{id}");
        out.fields
            .push(quote! { #txt_f: ::std::option::Option<::std::string::String> });
        out.field_inits
            .push(quote! { #txt_f: ::std::option::Option::None });
        out.reconcile.push(quote! {
            ::ui::__private::sync_text(__tree, #state_ts.#el_f, &mut #state_ts.#txt_f, #fmt_ts);
        });
    } else {
        out.mount.push(quote! { __tree.set_text(#el_f, #fmt_ts); });
    }
    out.unmount
        .push(quote! { __tree.unmount(#state_ts.#el_f); });
}

pub(super) fn emit_component_node(
    ctx: &mut CodegenCtx<'_>,
    comp: &ComponentIr,
    scope: &EmitScope<'_>,
    emit_list: EmitListFn,
    out: &mut GeneratedBlock,
) -> syn::Result<()> {
    let mut seen_events = ::std::collections::HashSet::new();
    for ev in &comp.attrs.events {
        if !seen_events.insert(ev.kebab_name.as_str()) {
            return Err(syn::Error::new(
                scope.span,
                format!(
                    "duplicate event binding `@{}` on the same element",
                    ev.kebab_name
                ),
            ));
        }
    }
    let id = ctx.alloc_id();
    let cf = format_ident!("comp_{id}");
    let cs = format_ident!("comp_state_{id}");
    let child_ty = format_ident!("{}", kebab_to_pascal(&comp.kebab_tag));
    let parent_ts = &scope.parent_ts;
    let state_ts = &scope.state_ts;
    out.fields.extend([
        quote! { #cf: #child_ty },
        quote! { #cs: <#child_ty as ::ui::__private::ComponentInstance<__Ctx>>::MountState },
    ]);
    out.field_inits.extend([quote! { #cf }, quote! { #cs }]);
    out.root_collect.push(quote! {
        __ui_out.push(<#child_ty as ::ui::__private::ComponentInstance<__Ctx>>::root_node(&#state_ts.#cs));
    });
    let prop_tokens = build_component_prop_tokens(ctx, comp, scope, &cf, state_ts)?;
    let static_prop_calls = &prop_tokens.static_prop_calls;
    let mount_props = &prop_tokens.mount_props;
    let rec_props = &prop_tokens.rec_props;
    let two_way_syncs = &prop_tokens.two_way_syncs;
    let parent_kebab = &ctx.spec.kebab_tag;
    let child_kebab = &comp.kebab_tag;
    out.mount.push(quote! {
        let __child_owner = __runtime.next_component_id();
        let mut #cf = <#child_ty as ::ui::__private::ComponentInstance<__Ctx>>::create(__ctx, __child_owner, __runtime);
        #(#static_prop_calls)*
        #(#mount_props)*
        let mut #cs = #cf.mount(__child_owner, __tree, #parent_ts, __ctx, __runtime);
        let __child_root = <#child_ty as ::ui::__private::ComponentInstance<__Ctx>>::root_node(&#cs);
        __tree.set_attr(__child_root, "data-host-c", #parent_kebab);
        __tree.set_attr(__child_root, "data-tag", #child_kebab);
    });
    let cls_target = CompClassTarget {
        id,
        cf: &cf,
        cs: &cs,
        scope,
    };
    emit_component_classes(ctx, comp, &cls_target, rec_props, out);
    emit_component_lifecycle_and_drains(ctx, comp, &cls_target, two_way_syncs, out)?;
    let mut slot_unmounts = Vec::new();
    let slot_target = SlotFillHost {
        comp_id: id,
        cf: &cf,
        cs: &cs,
        scope,
        emit_list,
    };
    for (sidx, slot) in comp.slots.iter().enumerate() {
        emit_single_slot_fill(ctx, &slot_target, sidx, slot, out, &mut slot_unmounts)?;
    }
    out.unmount.extend(slot_unmounts);
    out.unmount
        .push(quote! { #state_ts.#cf.unmount(#state_ts.#cs, __tree); });
    Ok(())
}

struct ComponentPropTokens {
    static_prop_calls: Vec<TokenStream>,
    mount_props: Vec<TokenStream>,
    rec_props: Vec<TokenStream>,
    two_way_syncs: Vec<TokenStream>,
}

fn build_component_prop_tokens(
    ctx: &CodegenCtx<'_>,
    comp: &ComponentIr,
    scope: &EmitScope<'_>,
    cf: &syn::Ident,
    state_ts: &TokenStream,
) -> syn::Result<ComponentPropTokens> {
    let static_prop_calls: Vec<TokenStream> = comp
        .attrs
        .static_attrs
        .iter()
        .filter(|(k, _)| k != "class")
        .map(|(k, val)| {
            let slot_fn =
                super::parse_ident(&format!("__ui_prop_slot_{}", kebab_to_snake(k)), scope.span)?;
            Ok(quote! {
                let _ = ::ui::__private::Prop::__update_from_static_str(
                    #cf.#slot_fn(::ui::__private::__port_token()),
                    #val,
                );
            })
        })
        .collect::<syn::Result<Vec<_>>>()?;
    let prop_calls: Vec<TokenStream> = comp
        .attrs
        .bound_attrs
        .iter()
        .filter(|(k, _)| k != "class")
        .map(|(k, e)| {
            let setter =
                super::parse_ident(&format!("__ui_set_prop_{}", kebab_to_snake(k)), scope.span)?;
            let val_ts = emit_expr(e, ctx.spec, scope.loop_vars);
            Ok(quote! { #setter(::ui::__private::__port_token(), &(#val_ts)) })
        })
        .collect::<syn::Result<Vec<_>>>()?;
    let mount_props = prop_calls
        .iter()
        .map(|c| quote! { let _ = #cf.#c; })
        .collect();
    let rec_props = prop_calls
        .iter()
        .map(|c| quote! { __prop_changed |= #state_ts.#cf.#c; })
        .collect();
    let two_way_syncs: Vec<TokenStream> = comp
        .attrs
        .bound_attrs
        .iter()
        .filter(|(k, _)| k != "class")
        .filter_map(|(k, expr)| {
            writable_local_path_parts(ctx.spec, expr, scope.loop_vars).map(|parts| (k, parts))
        })
        .map(|(k, parts)| {
            let sync_fn =
                super::parse_ident(&format!("__ui_sync_prop_{}", kebab_to_snake(k)), scope.span)?;
            let idents: Vec<syn::Ident> = parts
                .iter()
                .map(|p| super::parse_ident(p, scope.span))
                .collect::<syn::Result<Vec<_>>>()?;
            Ok(quote! {
                if #state_ts.#cf.#sync_fn(::ui::__private::__port_token(), &mut self.#(#idents).*) {
                    __did = true;
                    __state.__ui_self_dirty = true;
                }
            })
        })
        .collect::<syn::Result<Vec<_>>>()?;
    Ok(ComponentPropTokens {
        static_prop_calls,
        mount_props,
        rec_props,
        two_way_syncs,
    })
}

fn emit_component_lifecycle_and_drains(
    ctx: &CodegenCtx<'_>,
    comp: &ComponentIr,
    target: &CompClassTarget<'_>,
    two_way_syncs: &[TokenStream],
    out: &mut GeneratedBlock,
) -> syn::Result<()> {
    let (scope, cf, cs) = (target.scope, target.cf, target.cs);
    let state_ts = &scope.state_ts;
    out.dispatch.push(quote! {
        if #state_ts.#cf.dispatch_event(&mut #state_ts.#cs, __event, __ctx, __runtime) { __state.__ui_child_dirty = true; return true; }
    });
    out.apply_job.push(quote! {
        if let ::std::option::Option::Some(__jr) = __pending.take() {
            __pending = #state_ts.#cf.apply_completed_job(&mut #state_ts.#cs, __jr);
            if __pending.is_none() { __state.__ui_child_dirty = true; }
        }
    });
    out.drain_emits.push(quote! {
        if #state_ts.#cf.drain_child_emits(&mut #state_ts.#cs) { __did = true; __state.__ui_child_dirty = true; }
    });
    out.clear_emits.push(quote! {
        #state_ts.#cf.clear_pending_emits(&mut #state_ts.#cs);
    });
    out.flush_cmds.push(quote! {
        ::ui::__private::ComponentInstance::flush_node_commands(&mut #state_ts.#cf, &mut #state_ts.#cs, __tree);
    });
    for ev in &comp.attrs.events {
        let drainer = super::parse_ident(
            &format!("__ui_drain_emit_{}", kebab_to_snake(&ev.kebab_name)),
            scope.span,
        )?;
        let handler = super::parse_ident(&ev.handler, scope.span)?;
        let call = match &ev.arg {
            EventArg::Auto => {
                quote! { ::ui::__private::dispatch_event_handler(self, __val, Self::#handler); }
            }
            EventArg::Expr(arg_expr) => {
                let arg_ts = emit_expr(arg_expr, ctx.spec, &[]);
                quote! { let _ = __val; let __arg = #arg_ts; self.#handler(__arg); }
            }
        };
        out.drain_emits.push(quote! {
            let __emits: ::std::vec::Vec<_> = #state_ts.#cf.#drainer(::ui::__private::__port_token()).collect();
            for __val in __emits { __did = true; __state.__ui_self_dirty = true; #call }
        });
    }
    // Run implicit two-way sync AFTER explicit handlers drain their linked emits so explicit
    // handlers (e.g. tri-state toggles or input validators) own the transition without inversion.
    out.drain_emits.push(quote! {
        #(#two_way_syncs)*
        #state_ts.#cf.clear_pending_emits(&mut #state_ts.#cs);
    });
    Ok(())
}

pub(super) fn writable_local_path_parts<'a>(
    spec: &crate::struct_analyze::ComponentSpec,
    expr: &'a crate::htmlx_parse::Expr,
    loop_vars: &[String],
) -> Option<&'a [String]> {
    let crate::htmlx_parse::Expr::Path(parts) = expr else {
        return None;
    };
    let root = parts.first()?;
    if loop_vars.iter().any(|v| v == root) {
        return None;
    }
    let field = spec.find_field(root)?;
    matches!(field.role, crate::struct_analyze::FieldRole::Local).then_some(parts.as_slice())
}

struct SlotFillHost<'a> {
    comp_id: usize,
    cf: &'a syn::Ident,
    cs: &'a syn::Ident,
    scope: &'a EmitScope<'a>,
    emit_list: EmitListFn,
}

struct SlotFillIds {
    slot_struct: syn::Ident,
    slot_var: syn::Ident,
    target_f: syn::Ident,
    sstate_f: syn::Ident,
    slot_method: syn::Ident,
}

fn emit_single_slot_fill(
    ctx: &mut CodegenCtx<'_>,
    host: &SlotFillHost<'_>,
    sidx: usize,
    slot: &(Option<String>, Vec<TemplateNode>),
    out: &mut GeneratedBlock,
    slot_unmounts: &mut Vec<TokenStream>,
) -> syn::Result<()> {
    let (slot_name, slot_nodes) = slot;
    let comp_id = host.comp_id;
    let state_ts = &host.scope.state_ts;
    let ids = SlotFillIds {
        slot_struct: format_ident!("UiSlotState{}{}_{}", ctx.spec.ident, comp_id, sidx),
        slot_var: format_ident!("__ui_slot_{comp_id}_{sidx}"),
        target_f: format_ident!("slot_target_{comp_id}_{sidx}"),
        sstate_f: format_ident!("slot_state_{comp_id}_{sidx}"),
        slot_method: match slot_name.as_deref() {
            None => format_ident!("__ui_slot_default"),
            Some(n) => format_ident!("__ui_slot_named_{}", kebab_to_snake(n)),
        },
    };
    let slot_var = &ids.slot_var;
    let sstate_f = &ids.sstate_f;
    let slot_scope = EmitScope {
        parent_ts: quote! { ::std::option::Option::Some(__ui_slot_p) },
        state_ts: quote! { #slot_var },
        loop_vars: host.scope.loop_vars,
        span: host.scope.span,
    };
    let slot_blk = (host.emit_list)(ctx, slot_nodes, &slot_scope)?;
    let bounds = collect_where_bounds(&[slot_nodes]);
    push_branch_struct(ctx, &ids.slot_struct, &bounds, &slot_blk.fields);
    let slot_struct = &ids.slot_struct;
    let target_f = &ids.target_f;
    out.fields.extend([
        quote! { #target_f: ::std::option::Option<::ui::__private::SlotAnchor> },
        quote! { #sstate_f: ::std::option::Option<::std::boxed::Box<#slot_struct<__Ctx>>> },
    ]);
    out.field_inits.extend([
        quote! { #target_f: ::std::option::Option::None },
        quote! { #sstate_f: ::std::option::Option::None },
    ]);
    out.reconcile
        .push(emit_slot_reconcile(host, &ids, &slot_blk));
    forward_slot_block(state_ts, slot_var, sstate_f, &slot_blk, out, slot_unmounts);
    Ok(())
}

fn emit_slot_reconcile(
    host: &SlotFillHost<'_>,
    ids: &SlotFillIds,
    slot_blk: &GeneratedBlock,
) -> TokenStream {
    let state_ts = &host.scope.state_ts;
    let (cf, cs) = (host.cf, host.cs);
    let (slot_struct, slot_var, target_f, sstate_f, slot_method) = (
        &ids.slot_struct,
        &ids.slot_var,
        &ids.target_f,
        &ids.sstate_f,
        &ids.slot_method,
    );
    let (sm, sfi, sr, src, su) = (
        &slot_blk.mount,
        &slot_blk.field_inits,
        &slot_blk.reconcile,
        &slot_blk.root_collect,
        &slot_blk.unmount,
    );
    quote! {
        {
            let __next_anchor = #state_ts.#cf.#slot_method::<__Ctx>(
                ::ui::__private::__port_token(),
                &#state_ts.#cs,
            );
            if __next_anchor != #state_ts.#target_f {
                if let ::std::option::Option::Some(#slot_var) = #state_ts.#sstate_f.take() {
                    let #slot_var = *#slot_var;
                    #(#su)*
                }
                #state_ts.#target_f = __next_anchor;
                if let ::std::option::Option::Some(__anc) = __next_anchor {
                    let __ui_slot_p = __anc.parent;
                    let #slot_var = { #(#sm)* #slot_struct { #(#sfi,)* _ctx: ::std::marker::PhantomData } };
                    let mut __ui_roots: ::std::vec::Vec<::ui::__private::BridgeNodeId> = ::std::vec::Vec::new();
                    {
                        let __ui_out = &mut __ui_roots;
                        #(#src)*
                    }
                    __tree.place_nodes_before_anchor(::std::option::Option::Some(__anc.parent), __anc.anchor, &__ui_roots);
                    #state_ts.#sstate_f = ::std::option::Option::Some(::std::boxed::Box::new(#slot_var));
                }
            }
            if let ::std::option::Option::Some(#slot_var) = #state_ts.#sstate_f.as_deref_mut() {
                #(#sr)*
            }
        }
    }
}

fn forward_slot_block(
    state_ts: &TokenStream,
    slot_var: &syn::Ident,
    sstate_f: &syn::Ident,
    slot_blk: &GeneratedBlock,
    out: &mut GeneratedBlock,
    slot_unmounts: &mut Vec<TokenStream>,
) {
    let (sd, sj, se, sc, sf, ssl, su) = (
        &slot_blk.dispatch,
        &slot_blk.apply_job,
        &slot_blk.drain_emits,
        &slot_blk.clear_emits,
        &slot_blk.flush_cmds,
        &slot_blk.slot_lookup,
        &slot_blk.unmount,
    );
    out.dispatch.push(quote! {
        if let ::std::option::Option::Some(#slot_var) = #state_ts.#sstate_f.as_deref_mut() { #(#sd)* }
    });
    out.apply_job.push(quote! {
        if let ::std::option::Option::Some(#slot_var) = #state_ts.#sstate_f.as_deref_mut() { #(#sj)* }
    });
    out.drain_emits.push(quote! {
        if let ::std::option::Option::Some(#slot_var) = #state_ts.#sstate_f.as_deref_mut() { #(#se)* }
    });
    out.clear_emits.push(quote! {
        if let ::std::option::Option::Some(#slot_var) = #state_ts.#sstate_f.as_deref_mut() { #(#sc)* }
    });
    if !sf.is_empty() {
        out.flush_cmds.push(quote! {
            if let ::std::option::Option::Some(#slot_var) = #state_ts.#sstate_f.as_deref_mut() { #(#sf)* }
        });
    }
    if !ssl.is_empty() {
        out.slot_lookup.push(quote! {
            if let ::std::option::Option::Some(#slot_var) = #state_ts.#sstate_f.as_deref() { #(#ssl)* }
        });
    }
    slot_unmounts.push(quote! {
        if let ::std::option::Option::Some(#slot_var) = #state_ts.#sstate_f {
            let #slot_var = *#slot_var;
            #(#su)*
        }
    });
}

fn emit_child_reconcile_call(
    state_ts: &TokenStream,
    cf: &syn::Ident,
    cs: &syn::Ident,
    rec_props: &[TokenStream],
) -> TokenStream {
    if rec_props.is_empty() {
        quote! {
            if #state_ts.#cf.needs_reconcile(&#state_ts.#cs) {
                #state_ts.#cf.reconcile(&mut #state_ts.#cs, __tree, __ctx, __runtime);
            }
        }
    } else {
        quote! {
            {
                let mut __prop_changed = false;
                #(#rec_props)*
                if __prop_changed {
                    #state_ts.#cf.mark_self_dirty(&mut #state_ts.#cs);
                }
                if __prop_changed || #state_ts.#cf.needs_reconcile(&#state_ts.#cs) {
                    #state_ts.#cf.reconcile(&mut #state_ts.#cs, __tree, __ctx, __runtime);
                }
            }
        }
    }
}

fn emit_component_classes(
    ctx: &CodegenCtx<'_>,
    comp: &ComponentIr,
    target: &CompClassTarget<'_>,
    rec_props: &[TokenStream],
    out: &mut GeneratedBlock,
) {
    let static_cls: Vec<&str> = comp
        .attrs
        .static_attrs
        .iter()
        .filter(|(n, _)| n == "class")
        .flat_map(|(_, v)| v.split_whitespace())
        .collect();
    let (cf, cs, state_ts) = (target.cf, target.cs, &target.scope.state_ts);
    let dyn_cls_exprs: Vec<TokenStream> = comp
        .attrs
        .bound_attrs
        .iter()
        .filter(|(k, _)| k == "class")
        .map(|(_, e)| emit_expr(e, ctx.spec, target.scope.loop_vars))
        .collect();
    if static_cls.is_empty() && comp.attrs.class_toggles.is_empty() && dyn_cls_exprs.is_empty() {
        out.reconcile
            .push(emit_child_reconcile_call(state_ts, cf, cs, rec_props));
        return;
    }
    let toggles: Vec<TokenStream> = comp
        .attrs
        .class_toggles
        .iter()
        .map(|(c, e)| {
            let cond = emit_expr(e, ctx.spec, target.scope.loop_vars);
            quote! { (#c, #cond) }
        })
        .collect();
    push_component_class_sync(
        target,
        &static_cls,
        &toggles,
        &dyn_cls_exprs,
        rec_props,
        out,
    );
}

fn emit_dyn_class_collect(dyn_cls_exprs: &[TokenStream]) -> (TokenStream, TokenStream) {
    if dyn_cls_exprs.is_empty() {
        return (quote! {}, quote! { &[] });
    }
    let collect = quote! {
        let mut __dyn_cls: ::std::vec::Vec<::std::string::String> = ::std::vec::Vec::new();
        #(
            ::ui::__private::push_dyn_classes(
                &mut __dyn_cls,
                ::ui::__private::IntoHtmlAttr::to_html_attr(&(#dyn_cls_exprs)),
            );
        )*
    };
    (collect, quote! { &__dyn_cls })
}

fn push_component_class_sync(
    target: &CompClassTarget<'_>,
    static_cls: &[&str],
    toggles: &[TokenStream],
    dyn_cls_exprs: &[TokenStream],
    rec_props: &[TokenStream],
    out: &mut GeneratedBlock,
) {
    let (cf, cs, state_ts) = (target.cf, target.cs, &target.scope.state_ts);
    let cls_f = format_ident!("comp_cls_{}", target.id);
    let (dyn_collect, ext_slice) = emit_dyn_class_collect(dyn_cls_exprs);
    out.fields
        .push(quote! { #cls_f: ::std::vec::Vec<::std::string::String> });
    out.field_inits.push(quote! { #cls_f });
    out.mount.push(quote! {
        let #cls_f: ::std::vec::Vec<::std::string::String> = {
            #dyn_collect
            ::ui::__private::mount_component_classes(
                &[#(#static_cls),*],
                &[#(#toggles),*],
                #ext_slice,
                &mut |__init_cls| {
                    #cf.set_external_classes(&mut #cs, __init_cls, __tree);
                },
            )
        };
    });
    let child_reconcile = emit_child_reconcile_call(state_ts, cf, cs, rec_props);
    // Sync child props BEFORE evaluating parent external classes so child root class merging is single-pass.
    out.reconcile.push(quote! {
        #child_reconcile
        {
            #dyn_collect
            ::ui::__private::sync_classes_with(
                &mut #state_ts.#cls_f,
                &[#(#static_cls),*],
                &[#(#toggles),*],
                #ext_slice,
                &mut |__next_cls| {
                    #state_ts.#cf.set_external_classes(&mut #state_ts.#cs, __next_cls, __tree);
                },
            );
        }
    });
}
