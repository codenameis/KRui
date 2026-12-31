//! Recursive `.htmlx` element and custom-component code generator.

use super::component_node::{
    HtmlEventTarget, emit_component_node, emit_html_event, emit_text_node,
};
use super::control_flow::{EachSpec, IfSpec, emit_each_node, emit_if_node};
use super::emit_ctx::{CodegenCtx, EmitScope, GeneratedBlock, RootCodegen};
use super::expr_gen::{emit_attr_or_var_value, emit_expr, emit_html_attr_opt, emit_text_format};
use crate::htmlx_parse::{ElementIr, TemplateNode};
use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};

struct ElemTarget<'a> {
    id: usize,
    el_f: &'a syn::Ident,
    state_ts: &'a TokenStream,
    loop_vars: &'a [String],
}

pub(super) fn emit_root_element(
    ctx: &mut CodegenCtx<'_>,
    root: &ElementIr,
    span: Span,
) -> syn::Result<RootCodegen> {
    let mut blk = GeneratedBlock::default();
    let root_id = ctx.alloc_id();
    let root_scope = EmitScope {
        parent_ts: quote! { __parent },
        state_ts: quote! { __state },
        loop_vars: &[],
        span,
    };
    emit_element_into(ctx, root, root_id, true, &root_scope, &mut blk)?;
    let node_field = format_ident!("el_{root_id}");
    let cls_field = format_ident!("cls_{root_id}");
    let sync_external_classes = build_root_sync_classes(ctx, root, &node_field, &cls_field);
    ctx.root_fields = blk.fields;
    let (bm, bd, bj, be, bc, br, bu, bf, bsl) = (
        blk.mount,
        blk.dispatch,
        blk.apply_job,
        blk.drain_emits,
        blk.clear_emits,
        blk.reconcile,
        blk.unmount,
        blk.flush_cmds,
        blk.slot_lookup,
    );
    Ok(RootCodegen {
        node_expr: quote! { __state.#node_field },
        field_inits: blk.field_inits,
        mount: quote! { #(#bm)* },
        dispatch: quote! { #(#bd)* },
        apply_job: quote! { #(#bj)* },
        drain_emits: quote! { #(#be)* },
        clear_emits: quote! { #(#bc)* },
        reconcile: quote! { #(#br)* },
        unmount: quote! { #(#bu)* },
        flush_cmds: quote! { #(#bf)* },
        sync_external_classes,
        slot_lookup: quote! { #(#bsl)* },
    })
}

fn build_root_sync_classes(
    ctx: &CodegenCtx<'_>,
    root: &ElementIr,
    node_field: &syn::Ident,
    cls_field: &syn::Ident,
) -> TokenStream {
    let static_classes: Vec<&str> = root
        .attrs
        .static_classes
        .iter()
        .map(String::as_str)
        .collect();
    let dyn_cls_exprs: Vec<TokenStream> = root
        .attrs
        .bound_attrs
        .iter()
        .filter(|(k, _)| k == "class")
        .map(|(_, e)| emit_expr(e, ctx.spec, &[]))
        .collect();
    let toggles: Vec<TokenStream> = root
        .attrs
        .class_toggles
        .iter()
        .map(|(c, e)| {
            let cond = emit_expr(e, ctx.spec, &[]);
            quote! { (#c, #cond) }
        })
        .collect();
    quote! {
        let mut __ui_ext: ::std::vec::Vec<::std::string::String> = __state.external_classes.clone();
        #(
            if let ::std::option::Option::Some(__raw) = ::ui::__private::IntoHtmlAttr::to_html_attr(&(#dyn_cls_exprs)) {
                for __tok in __raw.split_whitespace() {
                    __ui_ext.push(::std::string::String::from(__tok));
                }
            }
        )*
        let __merged = ::ui::__private::merge_class_lists(&[#(#static_classes),*], &[#(#toggles),*], &__ui_ext);
        __tree.set_classes(__state.#node_field, &__merged);
        __state.#cls_field = __merged.iter().map(|s| ::std::string::String::from(*s)).collect();
    }
}

fn emit_element_into(
    ctx: &mut CodegenCtx<'_>,
    el: &ElementIr,
    id: usize,
    is_root: bool,
    scope: &EmitScope<'_>,
    out: &mut GeneratedBlock,
) -> syn::Result<()> {
    let el_f = format_ident!("el_{id}");
    let is_viewport = el.tag == "viewport";
    let tag = if is_viewport { "div" } else { el.tag.as_str() };
    let scope_tag = &ctx.spec.kebab_tag;
    let parent_ts = &scope.parent_ts;
    let state_ts = &scope.state_ts;
    let root_attr_stmt = if is_root {
        quote! { __tree.set_attr(#el_f, "data-c-root", #scope_tag); }
    } else {
        quote! {}
    };
    let viewport_attr_stmt = if is_viewport {
        quote! { __tree.set_attr(#el_f, "data-krui-viewport", "true"); }
    } else {
        quote! {}
    };
    out.fields
        .push(quote! { #el_f: ::ui::__private::BridgeNodeId });
    out.field_inits.push(quote! { #el_f });
    out.root_collect
        .push(quote! { __ui_out.push(#state_ts.#el_f); });
    out.mount.push(quote! {
        let #el_f = __tree.create_element(#parent_ts, #tag);
        __tree.set_attr(#el_f, "data-c", #scope_tag);
        #root_attr_stmt
        #viewport_attr_stmt
    });
    for (name, val) in &el.attrs.static_attrs {
        if name == "disabled" {
            out.mount.push(quote! {
                __tree.set_disabled(#el_f, true);
                __tree.set_attr(#el_f, "disabled", "");
            });
        } else {
            out.mount
                .push(quote! { __tree.set_attr(#el_f, #name, #val); });
        }
    }
    let target = ElemTarget {
        id,
        el_f: &el_f,
        state_ts,
        loop_vars: scope.loop_vars,
    };
    emit_element_classes(ctx, el, &target, is_root, out);
    emit_element_text(ctx, el, &target, out);
    let mut invalidate_on_input = emit_element_attrs_and_vars(ctx, el, &target, scope.span, out)?;
    emit_element_two_way_binds(el, &target, &mut invalidate_on_input, out);
    let mut seen_events = ::std::collections::HashSet::new();
    for (eidx, ev) in el.attrs.events.iter().enumerate() {
        if !seen_events.insert(ev.kebab_name.as_str()) {
            return Err(syn::Error::new(
                scope.span,
                format!(
                    "duplicate event binding `@{}` on the same element",
                    ev.kebab_name
                ),
            ));
        }
        let ev_target = HtmlEventTarget {
            id,
            eidx,
            el_f: &el_f,
            state_ts,
            span: scope.span,
            invalidate_on_input: &invalidate_on_input,
        };
        emit_html_event(ev, &ev_target, out)?;
    }
    let child_scope = EmitScope {
        parent_ts: quote! { ::std::option::Option::Some(#el_f) },
        state_ts: state_ts.clone(),
        loop_vars: scope.loop_vars,
        span: scope.span,
    };
    let child_blk = emit_node_list(ctx, &el.children, &child_scope)?;
    out.extend_children(child_blk);
    if let Some(ref_name) = &el.attrs.node_ref {
        let ref_ident = format_ident!("{ref_name}");
        out.mount.push(quote! { self.#ref_ident.__bind(#el_f); });
        out.unmount
            .push(quote! { self.#ref_ident.__unbind(#state_ts.#el_f); });
    }
    out.unmount
        .push(quote! { __tree.unmount(#state_ts.#el_f); });
    Ok(())
}

fn emit_element_classes(
    ctx: &CodegenCtx<'_>,
    el: &ElementIr,
    t: &ElemTarget<'_>,
    is_root: bool,
    out: &mut GeneratedBlock,
) {
    let static_classes: Vec<&str> = el.attrs.static_classes.iter().map(String::as_str).collect();
    let dyn_cls_exprs: Vec<TokenStream> = el
        .attrs
        .bound_attrs
        .iter()
        .filter(|(k, _)| k == "class")
        .map(|(_, e)| emit_expr(e, ctx.spec, t.loop_vars))
        .collect();
    let (id, el_f, state_ts, loop_vars) = (t.id, t.el_f, t.state_ts, t.loop_vars);
    if !is_root && el.attrs.class_toggles.is_empty() && dyn_cls_exprs.is_empty() {
        if !static_classes.is_empty() {
            out.mount
                .push(quote! { __tree.set_classes(#el_f, &[#(#static_classes),*]); });
        }
        return;
    }
    let cls_f = format_ident!("cls_{id}");
    out.fields
        .push(quote! { #cls_f: ::std::vec::Vec<::std::string::String> });
    out.field_inits
        .push(quote! { #cls_f: ::std::vec::Vec::new() });
    let toggles: Vec<TokenStream> = el
        .attrs
        .class_toggles
        .iter()
        .map(|(c, e)| {
            let cond = emit_expr(e, ctx.spec, loop_vars);
            quote! { (#c, #cond) }
        })
        .collect();
    let dyn_collect = quote! {
        let mut __ui_dyn_cls: ::std::vec::Vec<::std::string::String> = ::std::vec::Vec::new();
        #(
            if let ::std::option::Option::Some(__raw) = ::ui::__private::IntoHtmlAttr::to_html_attr(&(#dyn_cls_exprs)) {
                for __tok in __raw.split_whitespace() {
                    __ui_dyn_cls.push(::std::string::String::from(__tok));
                }
            }
        )*
    };
    let ext_merge = if is_root {
        quote! {
            let mut __ui_ext: ::std::vec::Vec<::std::string::String> = #state_ts.external_classes.clone();
            __ui_ext.extend(__ui_dyn_cls);
        }
    } else {
        quote! { let __ui_ext: ::std::vec::Vec<::std::string::String> = __ui_dyn_cls; }
    };
    out.reconcile.push(quote! {
        {
            #dyn_collect
            #ext_merge
            let __next_cls = ::ui::__private::merge_class_lists(&[#(#static_classes),*], &[#(#toggles),*], &__ui_ext);
            let __changed = __next_cls.len() != #state_ts.#cls_f.len()
                || __next_cls.iter().zip(#state_ts.#cls_f.iter()).any(|(a, b)| *a != b.as_str());
            if __changed {
                __tree.set_classes(#state_ts.#el_f, &__next_cls);
                #state_ts.#cls_f = __next_cls.iter().map(|s| ::std::string::String::from(*s)).collect();
            }
        }
    });
}

fn emit_element_text(
    ctx: &CodegenCtx<'_>,
    el: &ElementIr,
    t: &ElemTarget<'_>,
    out: &mut GeneratedBlock,
) {
    let Some(parts) = &el.inline_text else { return };
    let (fmt_ts, is_dyn) = emit_text_format(parts, ctx.spec, t.loop_vars);
    let (id, el_f, state_ts) = (t.id, t.el_f, t.state_ts);
    if !is_dyn {
        out.mount.push(quote! { __tree.set_text(#el_f, #fmt_ts); });
        return;
    }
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
}

fn emit_element_attrs_and_vars(
    ctx: &CodegenCtx<'_>,
    el: &ElementIr,
    t: &ElemTarget<'_>,
    span: Span,
    out: &mut GeneratedBlock,
) -> syn::Result<Vec<syn::Ident>> {
    let mut invalidate_on_input = Vec::new();
    let (id, el_f, state_ts, loop_vars) = (t.id, t.el_f, t.state_ts, t.loop_vars);
    let mut canvas_draw_expr = None;
    let mut canvas_mode_expr = None;
    let mut viewport_tex_expr = None;
    let mut viewport_size_expr = None;
    for (aidx, (name, expr)) in el.attrs.bound_attrs.iter().enumerate() {
        if name == "class" {
            continue;
        }
        if el.tag == "canvas" && name == "draw" {
            canvas_draw_expr = Some(expr);
            continue;
        }
        if el.tag == "canvas" && name == "redraw-mode" {
            canvas_mode_expr = Some(expr);
            continue;
        }
        if el.tag == "viewport" && name == "texture" {
            viewport_tex_expr = Some(expr);
            continue;
        }
        if el.tag == "viewport" && name == "viewport-size" {
            viewport_size_expr = Some(expr);
            continue;
        }
        if name == "disabled" {
            let dis_f = format_ident!("dis_{id}_{aidx}");
            let cond = emit_expr(expr, ctx.spec, loop_vars);
            out.fields
                .push(quote! { #dis_f: ::std::option::Option<bool> });
            out.field_inits
                .push(quote! { #dis_f: ::std::option::Option::None });
            out.reconcile.push(quote! {
                {
                    let __next_dis = #cond;
                    if #state_ts.#dis_f != ::std::option::Option::Some(__next_dis) {
                        __tree.set_disabled(#state_ts.#el_f, __next_dis);
                        if __next_dis { __tree.set_attr(#state_ts.#el_f, "disabled", ""); }
                        else { __tree.remove_attr(#state_ts.#el_f, "disabled"); }
                        #state_ts.#dis_f = ::std::option::Option::Some(__next_dis);
                    }
                }
            });
        } else {
            let attr_f = format_ident!("attr_{id}_{aidx}");
            if matches!(name.as_str(), "value" | "checked") {
                invalidate_on_input.push(attr_f.clone());
            }
            let val_ts = emit_html_attr_opt(expr, ctx.spec, loop_vars);
            out.fields.push(
                quote! { #attr_f: ::std::option::Option<::std::option::Option<::std::string::String>> },
            );
            out.field_inits
                .push(quote! { #attr_f: ::std::option::Option::None });
            out.reconcile.push(quote! {
                {
                    let __next_val = #val_ts;
                    if #state_ts.#attr_f.as_ref() != ::std::option::Option::Some(&__next_val) {
                        match &__next_val {
                            ::std::option::Option::Some(__s) => __tree.set_attr(#state_ts.#el_f, #name, __s),
                            ::std::option::Option::None => __tree.remove_attr(#state_ts.#el_f, #name),
                        }
                        #state_ts.#attr_f = ::std::option::Option::Some(__next_val);
                    }
                }
            });
        }
    }
    emit_canvas_and_viewport_bindings(
        ctx,
        t,
        MediaBindExprs {
            canvas_draw: canvas_draw_expr,
            canvas_mode: canvas_mode_expr,
            vp_tex: viewport_tex_expr,
            vp_size: viewport_size_expr,
        },
        span,
        out,
    )?;
    for (vidx, (var_name, expr)) in el.attrs.css_vars.iter().enumerate() {
        let var_f = format_ident!("var_{id}_{vidx}");
        let val_ts = emit_attr_or_var_value(expr, ctx.spec, loop_vars);
        out.fields
            .push(quote! { #var_f: ::std::option::Option<::std::string::String> });
        out.field_inits
            .push(quote! { #var_f: ::std::option::Option::None });
        out.reconcile.push(quote! {
            {
                let __next_var = #val_ts;
                if #state_ts.#var_f.as_deref() != ::std::option::Option::Some(__next_var.as_str()) {
                    __tree.set_css_var(#state_ts.#el_f, #var_name, &__next_var);
                    #state_ts.#var_f = ::std::option::Option::Some(__next_var);
                }
            }
        });
    }
    Ok(invalidate_on_input)
}

fn emit_element_two_way_binds(
    el: &ElementIr,
    t: &ElemTarget<'_>,
    invalidate_on_input: &mut Vec<syn::Ident>,
    out: &mut GeneratedBlock,
) {
    let (id, el_f, state_ts) = (t.id, t.el_f, t.state_ts);
    for (bidx, bind) in el.attrs.two_way_binds.iter().enumerate() {
        let idents: Vec<syn::Ident> = bind.path.iter().map(|p| format_ident!("{p}")).collect();
        let bind_f = format_ident!("bind_{id}_{bidx}");
        let ev_f = format_ident!("bind_ev_{id}_{bidx}");
        invalidate_on_input.push(bind_f.clone());
        out.fields.extend([
            quote! { #bind_f: ::std::option::Option<::std::option::Option<::std::string::String>> },
            quote! { #ev_f: ::ui::__private::EventTargetId },
        ]);
        out.field_inits.extend([
            quote! { #bind_f: ::std::option::Option::None },
            quote! { #ev_f },
        ]);
        out.mount.push(quote! {
            let #ev_f = __runtime.next_event_target_id();
            __tree.set_event_listener(
                #el_f,
                ::ui::__private::UiDomEventKind::Input,
                ::ui::__private::EventModifiers::default(),
                #ev_f,
            );
        });
        match bind.kind {
            crate::htmlx_parse::TwoWayBindKind::Value => {
                out.reconcile.push(quote! {
                    {
                        let __next_val = ::std::option::Option::Some(::std::string::String::from(
                            ::ui::__private::__bind_value_str(&self.#(#idents).*),
                        ));
                        if #state_ts.#bind_f.as_ref() != ::std::option::Option::Some(&__next_val) {
                            if let ::std::option::Option::Some(__s) = &__next_val {
                                __tree.set_attr(#state_ts.#el_f, "value", __s);
                            }
                            #state_ts.#bind_f = ::std::option::Option::Some(__next_val);
                        }
                    }
                });
                out.dispatch.push(quote! {
                    if __event.target == #state_ts.#ev_f {
                        if let ::ui::__private::EventKind::Input(__val) = &__event.kind {
                            #state_ts.#bind_f = ::std::option::Option::None;
                            ::ui::__private::__assign_bind_value(&mut self.#(#idents).*, __val.clone());
                            __state.__ui_self_dirty = true;
                            return true;
                        }
                    }
                });
            }
            crate::htmlx_parse::TwoWayBindKind::Checked => {
                out.reconcile.push(quote! {
                    {
                        let __checked_b = ::ui::__private::__bind_checked_bool(&self.#(#idents).*);
                        let __next_val = __checked_b.then(|| ::std::string::String::new());
                        if #state_ts.#bind_f.as_ref() != ::std::option::Option::Some(&__next_val) {
                            match &__next_val {
                                ::std::option::Option::Some(__s) => __tree.set_attr(#state_ts.#el_f, "checked", __s),
                                ::std::option::Option::None => __tree.remove_attr(#state_ts.#el_f, "checked"),
                            }
                            #state_ts.#bind_f = ::std::option::Option::Some(__next_val);
                        }
                    }
                });
                out.dispatch.push(quote! {
                    if __event.target == #state_ts.#ev_f {
                        if let ::ui::__private::EventKind::Input(__val) = &__event.kind {
                            #state_ts.#bind_f = ::std::option::Option::None;
                            ::ui::__private::__assign_bind_checked(&mut self.#(#idents).*, __val.as_str());
                            __state.__ui_self_dirty = true;
                            return true;
                        }
                    }
                });
            }
        }
    }
}

struct MediaBindExprs<'a> {
    canvas_draw: Option<&'a crate::expr_parse::Expr>,
    canvas_mode: Option<&'a crate::expr_parse::Expr>,
    vp_tex: Option<&'a crate::expr_parse::Expr>,
    vp_size: Option<&'a crate::expr_parse::Expr>,
}

fn emit_canvas_and_viewport_bindings(
    ctx: &CodegenCtx<'_>,
    t: &ElemTarget<'_>,
    exprs: MediaBindExprs<'_>,
    span: Span,
    out: &mut GeneratedBlock,
) -> syn::Result<()> {
    let MediaBindExprs {
        canvas_draw,
        canvas_mode,
        vp_tex,
        vp_size,
    } = exprs;
    let (id, el_f, state_ts, loop_vars) = (t.id, t.el_f, t.state_ts, t.loop_vars);
    if canvas_mode.is_some() && canvas_draw.is_none() {
        return Err(syn::Error::new(
            span,
            "`<canvas :redraw-mode=...>` requires a `:draw` binding",
        ));
    }
    if let Some(draw_expr) = canvas_draw {
        let draw_f = format_ident!("cv_draw_{id}");
        let mode_f = format_ident!("cv_mode_{id}");
        let draw_ts = emit_expr(draw_expr, ctx.spec, loop_vars);
        let mode_ts = match canvas_mode {
            Some(m) => emit_expr(m, ctx.spec, loop_vars),
            None => quote! { ::ui::__private::CanvasRedrawMode::Reactive },
        };
        out.fields
            .push(quote! { #draw_f: ::std::option::Option<::ui::__private::CanvasDraw> });
        out.field_inits
            .push(quote! { #draw_f: ::std::option::Option::None });
        out.fields
            .push(quote! { #mode_f: ::std::option::Option<::ui::__private::CanvasRedrawMode> });
        out.field_inits
            .push(quote! { #mode_f: ::std::option::Option::None });
        out.reconcile.push(quote! {
            {
                let __next_draw: ::ui::__private::CanvasDraw = (#draw_ts).clone();
                let __next_mode: ::ui::__private::CanvasRedrawMode = (#mode_ts).clone();
                if #state_ts.#draw_f.as_ref() != ::std::option::Option::Some(&__next_draw)
                    || #state_ts.#mode_f.as_ref() != ::std::option::Option::Some(&__next_mode)
                {
                    __tree.bind_canvas(#state_ts.#el_f, __next_mode.clone(), __next_draw.clone());
                    #state_ts.#draw_f = ::std::option::Option::Some(__next_draw);
                    #state_ts.#mode_f = ::std::option::Option::Some(__next_mode);
                }
            }
        });
    }
    if vp_size.is_some() && vp_tex.is_none() {
        return Err(syn::Error::new(
            span,
            "`<viewport :viewport-size=...>` requires a `:texture` binding",
        ));
    }
    if let Some(tex_expr) = vp_tex {
        let vp_f = format_ident!("vp_tex_{id}");
        let tex_ts = emit_expr(tex_expr, ctx.spec, loop_vars);
        let size_ts = match vp_size {
            Some(s) => emit_expr(s, ctx.spec, loop_vars),
            None => quote! { (1_u32, 1_u32) },
        };
        out.fields.push(
            quote! { #vp_f: ::std::option::Option<(::ui::__private::ExternalTextureId, u32, u32)> },
        );
        out.field_inits
            .push(quote! { #vp_f: ::std::option::Option::None });
        out.reconcile.push(quote! {
            {
                let __next_tex: ::ui::__private::ExternalTextureId = #tex_ts;
                let (__next_w, __next_h): (u32, u32) = #size_ts;
                let __next_key = (__next_tex, __next_w, __next_h);
                if #state_ts.#vp_f != ::std::option::Option::Some(__next_key) {
                    __tree.bind_external_texture(#state_ts.#el_f, __next_tex, __next_w, __next_h);
                    #state_ts.#vp_f = ::std::option::Option::Some(__next_key);
                }
            }
        });
    }
    Ok(())
}

pub(super) fn emit_node_list(
    ctx: &mut CodegenCtx<'_>,
    nodes: &[TemplateNode],
    scope: &EmitScope<'_>,
) -> syn::Result<GeneratedBlock> {
    let mut out = GeneratedBlock::default();
    for node in nodes {
        match node {
            TemplateNode::Element(el) => {
                let id = ctx.alloc_id();
                emit_element_into(ctx, el, id, false, scope, &mut out)?;
            }
            TemplateNode::Component(comp) => {
                emit_component_node(ctx, comp, scope, emit_node_list, &mut out)?
            }
            TemplateNode::Slot { name } => {
                let id = ctx.alloc_id();
                let sp_f = format_ident!("slot_parent_{id}");
                let sa_f = format_ident!("slot_anchor_{id}");
                let parent_ts = &scope.parent_ts;
                let state_ts = &scope.state_ts;
                let slot_key = name.as_deref().unwrap_or("");
                out.fields.extend([
                    quote! { #sp_f: ::std::option::Option<::ui::__private::BridgeNodeId> },
                    quote! { #sa_f: ::ui::__private::BridgeNodeId },
                ]);
                out.field_inits.extend([quote! { #sp_f }, quote! { #sa_f }]);
                out.mount.push(quote! {
                    let #sp_f = #parent_ts;
                    let #sa_f = __tree.create_anchor(#sp_f);
                });
                out.root_collect
                    .push(quote! { __ui_out.push(#state_ts.#sa_f); });
                out.unmount
                    .push(quote! { __tree.unmount(#state_ts.#sa_f); });
                out.slot_lookup.push(quote! {
                    if __slot_name == #slot_key {
                        return #state_ts.#sp_f.map(|parent| ::ui::__private::SlotAnchor {
                            parent,
                            anchor: #state_ts.#sa_f,
                        });
                    }
                });
            }
            TemplateNode::If {
                cond,
                then_children,
                else_children,
                has_else,
            } => {
                emit_if_node(
                    ctx,
                    IfSpec {
                        cond,
                        then_children,
                        else_children,
                        has_else: *has_else,
                    },
                    scope,
                    emit_node_list,
                    &mut out,
                )?;
            }
            TemplateNode::Each {
                item_var,
                list_expr,
                key_expr,
                children,
            } => {
                emit_each_node(
                    ctx,
                    EachSpec {
                        item_var,
                        list_expr,
                        key_expr,
                        children,
                    },
                    scope,
                    emit_node_list,
                    &mut out,
                )?;
            }
            TemplateNode::Text(parts) => emit_text_node(ctx, parts, scope, &mut out),
        }
    }
    Ok(out)
}
