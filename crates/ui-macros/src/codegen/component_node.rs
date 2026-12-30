//! Event, text, and custom-component node emission helpers for `codegen`.

use super::emit_ctx::{CodegenCtx, EmitScope, GeneratedBlock};
use super::expr_gen::{emit_expr, emit_text_format, parse_html_event_spec};
use crate::htmlx_parse::{ComponentIr, EventBinding, TextPart};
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
    let ev_f = format_ident!("ev_{}_{}", target.id, target.eidx);
    let el_f = target.el_f;
    let state_ts = target.state_ts;
    let handler = format_ident!("{}", ev.handler);
    let stop = ev.stop_propagation;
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
            ::ui::__private::EventModifiers { stop_propagation: #stop },
            #ev_f,
        );
    });
    if spec.has_string_payload {
        let invalidate = if matches!(ev.kebab_name.as_str(), "input" | "change") {
            let fields = target.invalidate_on_input;
            quote! { #(#state_ts.#fields = ::std::option::Option::None;)* }
        } else {
            quote! {}
        };
        let call = if ev.passes_value {
            quote! { self.#handler(__val.clone()); }
        } else {
            quote! { self.#handler(); }
        };
        out.dispatch.push(quote! {
            if __event.target == #state_ts.#ev_f {
                if let ::ui::__private::EventKind::#payload_v(__val) = &__event.kind { __state.__ui_self_dirty = true; #invalidate #call return true; }
            }
        });
    } else {
        if ev.passes_value {
            return Err(syn::Error::new(
                target.span,
                format!(
                    "event `@{}` does not provide a `$value` payload",
                    ev.kebab_name
                ),
            ));
        }
        out.dispatch.push(quote! {
            if __event.target == #state_ts.#ev_f
                && ::std::matches!(&__event.kind, ::ui::__private::EventKind::#payload_v)
            {
                __state.__ui_self_dirty = true;
                self.#handler();
                return true;
            }
        });
    }
    Ok(())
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
            {
                let __next_txt = #fmt_ts;
                if #state_ts.#txt_f.as_deref() != ::std::option::Option::Some(__next_txt.as_str()) {
                    __tree.set_text(#state_ts.#el_f, &__next_txt);
                    #state_ts.#txt_f = ::std::option::Option::Some(__next_txt);
                }
            }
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
    let prop_calls: Vec<TokenStream> = comp
        .attrs
        .bound_attrs
        .iter()
        .filter(|(k, _)| k != "class")
        .map(|(k, e)| {
            let setter = format_ident!("__ui_set_prop_{}", kebab_to_snake(k));
            let val_ts = emit_expr(e, ctx.spec, scope.loop_vars);
            quote! { #setter(::ui::__private::__port_token(), &(#val_ts)) }
        })
        .collect();
    let mount_props = prop_calls.iter().map(|c| quote! { let _ = #cf.#c; });
    let rec_props: Vec<TokenStream> = prop_calls
        .iter()
        .map(|c| quote! { __prop_changed |= #state_ts.#cf.#c; })
        .collect();
    let parent_kebab = &ctx.spec.kebab_tag;
    let child_kebab = &comp.kebab_tag;
    out.mount.push(quote! {
        let __child_owner = __runtime.next_component_id();
        let mut #cf = <#child_ty as ::ui::__private::ComponentInstance<__Ctx>>::create(__ctx, __child_owner, __runtime);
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
    emit_component_classes(ctx, comp, &cls_target, &rec_props, out);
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
    for ev in &comp.attrs.events {
        let drainer = format_ident!("__ui_drain_emit_{}", kebab_to_snake(&ev.kebab_name));
        let handler = format_ident!("{}", ev.handler);
        let call = if ev.passes_value {
            quote! { self.#handler(__val); }
        } else {
            quote! { self.#handler(); }
        };
        out.drain_emits.push(quote! {
            let __emits: ::std::vec::Vec<_> = #state_ts.#cf.#drainer(::ui::__private::__port_token()).collect();
            for __val in __emits { __did = true; __state.__ui_self_dirty = true; #call }
        });
    }
    out.drain_emits.push(quote! {
        #state_ts.#cf.clear_pending_emits(&mut #state_ts.#cs);
    });
    out.unmount
        .push(quote! { #state_ts.#cf.unmount(#state_ts.#cs, __tree); });
    Ok(())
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

fn emit_dyn_class_collect(dyn_cls_exprs: &[TokenStream]) -> TokenStream {
    quote! {
        let mut __dyn_cls: ::std::vec::Vec<::std::string::String> = ::std::vec::Vec::new();
        #(
            if let ::std::option::Option::Some(__raw) = ::ui::__private::IntoHtmlAttr::to_html_attr(&(#dyn_cls_exprs)) {
                for __tok in __raw.split_whitespace() {
                    __dyn_cls.push(::std::string::String::from(__tok));
                }
            }
        )*
    }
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
    let dyn_collect = emit_dyn_class_collect(dyn_cls_exprs);
    out.fields
        .push(quote! { #cls_f: ::std::vec::Vec<::std::string::String> });
    out.field_inits.push(quote! { #cls_f });
    out.mount.push(quote! {
        let #cls_f: ::std::vec::Vec<::std::string::String> = {
            #dyn_collect
            let __init_cls = ::ui::__private::merge_class_lists(&[#(#static_cls),*], &[#(#toggles),*], &__dyn_cls);
            if !__init_cls.is_empty() {
                #cf.set_external_classes(&mut #cs, &__init_cls, __tree);
            }
            __init_cls.iter().map(|s| ::std::string::String::from(*s)).collect()
        };
    });
    let child_reconcile = emit_child_reconcile_call(state_ts, cf, cs, rec_props);
    // Sync child props BEFORE evaluating parent external classes so child root class merging is single-pass.
    out.reconcile.push(quote! {
        #child_reconcile
        {
            #dyn_collect
            let __next_cls = ::ui::__private::merge_class_lists(&[#(#static_cls),*], &[#(#toggles),*], &__dyn_cls);
            let __changed = __next_cls.len() != #state_ts.#cls_f.len()
                || __next_cls.iter().zip(#state_ts.#cls_f.iter()).any(|(a, b)| *a != b.as_str());
            if __changed {
                #state_ts.#cf.set_external_classes(&mut #state_ts.#cs, &__next_cls, __tree);
                #state_ts.#cls_f = __next_cls.iter().map(|s| ::std::string::String::from(*s)).collect();
            }
        }
    });
}
