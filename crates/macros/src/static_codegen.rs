//! D1 Static UI descriptor (`.rdata` slice) + flat dynamic binding codegen for `krui!`/`include_krui!`.

use crate::codegen::{
    emit_compile_warning_tokens, emit_preview_registry_stmt, emit_tracked_file_tokens,
    format_path_expr,
};
use crate::codegen_control_flow::{
    emit_class_binding, emit_for_at_anchor, emit_if_at_anchor, emit_interpolated_slot,
};
use crate::codegen_events::emit_dynamic_element_event_bindings;
use crate::codegen_rich_text::emit_rich_text_slot;
use crate::codegen_slots::{
    emit_dynamic_attr_bindings, emit_dynamic_inline_style_binding, emit_layout_slot_bindings,
    emit_paint_slot_bindings,
};
use crate::expr_vars::{collect_free_idents_from_node, emit_clone_lets, InlineClosureHoister};
use crate::media_codegen::emit_dynamic_media_slots;
use crate::plain_impl_scan::ScannedStateFile;
use crate::select_bindings::emit_select_children_binding;
mod node_desc;
use node_desc::{emit_static_node_desc, flatten_preorder, has_dyn_parts, FlatSlot};

use krui_compiler::{
    CompileWarningKind, CompiledComponentCall, CompiledDocument, CompiledNode, CompiledNodeKind,
    CompiledTextPart,
};
use proc_macro2::{Ident, Span, TokenStream as TokenStream2};
use quote::{format_ident, quote};
use std::path::Path;

struct FlatEmitCtx<'a> {
    source_base_dir: Option<&'a Path>,
    scanned_state: Option<(&'a ScannedStateFile, &'a [CompiledNode])>,
    span: Span,
    loop_vars: &'a [String],
    hoister: Option<&'a mut InlineClosureHoister>,
}

/// Lowers a [`CompiledDocument`] into static `.rdata` descriptors + flat slot attachments.
pub(crate) fn expand_compiled_doc_static(
    doc: &CompiledDocument,
    span: Span,
) -> Result<TokenStream2, syn::Error> {
    expand_compiled_doc_static_with_state(doc, span, None)
}

/// Lowers a [`CompiledDocument`] with optional sibling `state.rs` scan metadata.
pub(crate) fn expand_compiled_doc_static_with_state(
    doc: &CompiledDocument,
    span: Span,
    scanned_state: Option<&ScannedStateFile>,
) -> Result<TokenStream2, syn::Error> {
    let tracked_file_tokens = emit_tracked_file_tokens(doc, scanned_state);
    let warning_tokens: Vec<TokenStream2> = doc
        .warnings
        .iter()
        .filter(|w| w.kind == CompileWarningKind::LayoutPerformanceCliff && !w.suppressed)
        .enumerate()
        .map(|(idx, w)| emit_compile_warning_tokens(idx, w, span))
        .collect();
    let preview_registry_stmt = emit_preview_registry_stmt(&doc.roots, span, scanned_state)?;
    let font_stmts = emit_embedded_font_stmts(doc);
    let source_base_dir = doc.source_path.as_deref().and_then(Path::parent);
    let mut doc_free_idents = Vec::new();
    for root in &doc.roots {
        collect_free_idents_from_node(root, span, &[], &mut doc_free_idents)?;
    }
    let mut hoister = InlineClosureHoister::new(doc_free_idents);
    let mut emit_ctx = FlatEmitCtx {
        source_base_dir,
        scanned_state: scanned_state.map(|s| (s, doc.roots.as_slice())),
        span,
        loop_vars: &[],
        hoister: Some(&mut hoister),
    };
    let (node_descs, runtime_stmts, root_slots) =
        build_flat_block(&doc.roots, &mut emit_ctx, &quote!("root"), None)?;
    let hoisted_stmts = hoister.into_stmts();
    let doc_statics =
        emit_static_doc_statics(doc, &tracked_file_tokens, &warning_tokens, &node_descs);
    let mount_fragment = emit_repeatable_mount_fragment(
        &hoisted_stmts,
        &font_stmts,
        &preview_registry_stmt,
        &runtime_stmts,
        &root_slots,
    );
    Ok(quote! {{
        #doc_statics
        #mount_fragment
    }})
}

fn emit_static_doc_statics(
    doc: &CompiledDocument,
    tracked_file_tokens: &[TokenStream2],
    warning_tokens: &[TokenStream2],
    node_descs: &[TokenStream2],
) -> TokenStream2 {
    let unstyled = doc.unstyled;
    let sheets = &doc.stylesheets;
    let compact_sheets: Vec<String> = doc
        .stylesheets
        .iter()
        .map(|s| krui_compiler::compact_css_for_release(s))
        .collect();
    quote! {
        #(#tracked_file_tokens)* #(#warning_tokens)*
        #[cfg(debug_assertions)]
        static __KRUI_SHEETS: &[&str] = &[#(#sheets),*];
        #[cfg(not(debug_assertions))]
        static __KRUI_SHEETS: &[&str] = &[#(#compact_sheets),*];
        static __KRUI_NODES: &[::krui::__private::core::static_ir::StaticNodeDesc] = &[
            #(#node_descs),*
        ];
        static __KRUI_DOC: ::krui::__private::core::static_ir::StaticDocumentDesc =
            ::krui::__private::core::static_ir::StaticDocumentDesc {
                unstyled: #unstyled,
                stylesheets: __KRUI_SHEETS,
                nodes: __KRUI_NODES,
            };
    }
}

fn emit_repeatable_mount_fragment(
    hoisted_stmts: &[TokenStream2],
    font_stmts: &[TokenStream2],
    preview_registry_stmt: &TokenStream2,
    runtime_stmts: &[TokenStream2],
    root_slots: &[usize],
) -> TokenStream2 {
    quote! {
        #(#hoisted_stmts)*
        ::krui::ViewFragment::repeatable(
            move |__tree: &mut ::krui::ViewTree, __parent: ::std::option::Option<::krui::NodeId>| -> ::std::vec::Vec<::krui::NodeId> {
                let __is_top_mount = __parent.is_none()
                    && !::krui::__private::ui_types::component::in_component_mount();
                if __is_top_mount {
                    __tree.begin_mount_batch();
                    #(#font_stmts)*
                    #preview_registry_stmt
                }
                let __slots = ::krui::__private::core::static_ir::mount_static_document(
                    __tree,
                    __parent,
                    &__KRUI_DOC,
                    __is_top_mount,
                );
                #(#runtime_stmts)*
                if __is_top_mount {
                    __tree.end_mount_batch();
                }
                ::std::vec![#(__slots[#root_slots]),*]
            },
        )
    }
}

/// Emits D1 static descriptor mounting + flat dynamic attachments for a sub-block (`<if>`/`<for>`).
pub(crate) fn emit_static_subblock_body(
    nodes: &[CompiledNode],
    (source_base_dir, scanned_state): (Option<&Path>, Option<(&ScannedStateFile, &[CompiledNode])>),
    span: Span,
    parent_path_expr: &TokenStream2,
    for_key_ident: Option<&Ident>,
    loop_vars: &[String],
) -> Result<(TokenStream2, Vec<usize>), syn::Error> {
    let mut emit_ctx = FlatEmitCtx {
        source_base_dir,
        scanned_state,
        span,
        loop_vars,
        hoister: None,
    };
    let (node_descs, runtime_stmts, root_slots) =
        build_flat_block(nodes, &mut emit_ctx, parent_path_expr, for_key_ident)?;
    let body = quote! {
        static __KRUI_SUB_NODES: &[::krui::__private::core::static_ir::StaticNodeDesc] = &[
            #(#node_descs),*
        ];
        let __slots = ::krui::__private::core::static_ir::mount_static_nodes(
            __tree,
            __parent,
            __KRUI_SUB_NODES,
        );
        #(#runtime_stmts)*
    };
    Ok((body, root_slots))
}

fn emit_embedded_font_stmts(doc: &CompiledDocument) -> Vec<TokenStream2> {
    doc.embedded_font_files
        .iter()
        .map(|(key, path)| {
            let p = path.to_string_lossy().into_owned();
            quote! {
                __tree.register_embedded_font(
                    #key,
                    ::std::sync::Arc::from(include_bytes!(#p).as_slice()),
                );
            }
        })
        .collect()
}

type FlatBlockOutput = (Vec<TokenStream2>, Vec<TokenStream2>, Vec<usize>);

fn build_flat_block(
    roots: &[CompiledNode],
    ctx: &mut FlatEmitCtx<'_>,
    root_path_expr: &TokenStream2,
    for_key_ident: Option<&Ident>,
) -> Result<FlatBlockOutput, syn::Error> {
    let mut flat = Vec::new();
    for (idx, root) in roots.iter().enumerate() {
        flatten_preorder(root, None, idx, &mut flat);
    }
    let root_slots: Vec<usize> = flat
        .iter()
        .filter(|e| e.parent_slot.is_none())
        .map(|e| e.slot)
        .collect();
    let descs = flat.iter().map(emit_static_node_desc).collect();
    let mut runtime = Vec::new();
    for entry in &flat {
        emit_slot_runtime_stmts(entry, ctx, root_path_expr, for_key_ident, &mut runtime)?;
    }
    Ok((descs, runtime, root_slots))
}

fn emit_slot_runtime_stmts(
    entry: &FlatSlot<'_>,
    ctx: &mut FlatEmitCtx<'_>,
    root_path_expr: &TokenStream2,
    for_key_ident: Option<&Ident>,
    out: &mut Vec<TokenStream2>,
) -> Result<(), syn::Error> {
    let parent_path_expr = match entry.parent_slot {
        Some(p) => {
            let pid = format_ident!("__krui_slot_path_{p}");
            quote!(#pid)
        }
        None => root_path_expr.clone(),
    };
    let fk = if entry.parent_slot.is_none() {
        for_key_ident
    } else {
        None
    };
    let parent_node_expr = match entry.parent_slot {
        Some(p) => quote!(::std::option::Option::Some(__slots[#p])),
        None => quote!(__parent),
    };
    let slot_idx = entry.slot;
    match &entry.node.kind {
        CompiledNodeKind::If(cif) => {
            let anchor_tok = quote!(__slots[#slot_idx]);
            out.push(emit_if_at_anchor(
                cif,
                (ctx.source_base_dir, ctx.scanned_state),
                ctx.span,
                (&parent_path_expr, fk, entry.sibling_idx),
                ctx.loop_vars,
                Some((anchor_tok, parent_node_expr)),
            )?);
            return Ok(());
        }
        CompiledNodeKind::For(cfor) => {
            let anchor_tok = quote!(__slots[#slot_idx]);
            out.push(emit_for_at_anchor(
                cfor,
                (ctx.source_base_dir, ctx.scanned_state),
                ctx.span,
                (&parent_path_expr, fk, entry.sibling_idx),
                ctx.loop_vars,
                Some((anchor_tok, parent_node_expr)),
            )?);
            return Ok(());
        }
        CompiledNodeKind::ComponentCall(call) => {
            out.push(emit_component_call_at_anchor(
                call,
                ctx,
                (&parent_path_expr, slot_idx),
                parent_node_expr,
            )?);
            return Ok(());
        }
        CompiledNodeKind::Element => {}
    }
    emit_element_dynamic_stmts(entry, ctx, &parent_path_expr, fk, out)
}

fn emit_component_call_at_anchor(
    call: &CompiledComponentCall,
    ctx: &mut FlatEmitCtx<'_>,
    (parent_path_expr, slot_idx): (&TokenStream2, usize),
    parent_node_expr: TokenStream2,
) -> Result<TokenStream2, syn::Error> {
    let span = ctx.span;
    let loop_vars = ctx.loop_vars;
    let comp_ident = syn::parse_str::<Ident>(&call.name).map_err(|e| {
        syn::Error::new(
            span,
            format!("Invalid component identifier `{}`: {e}", call.name),
        )
    })?;
    let mut prop_setters = Vec::with_capacity(call.props.len());
    for prop in &call.props {
        let p_ident = syn::parse_str::<Ident>(&prop.name).map_err(|e| {
            syn::Error::new(
                span,
                format!("Invalid prop identifier `{}`: {e}", prop.name),
            )
        })?;
        let val_toks = crate::codegen_component_props::emit_component_prop_value(
            prop,
            span,
            loop_vars,
            ctx.hoister.as_deref_mut(),
            ctx.scanned_state,
        )?;
        prop_setters.push(quote! { let __builder = __builder.#p_ident(#val_toks); });
    }
    let children_setter = if call.children.is_empty() {
        quote! {}
    } else {
        let mut child_idents = Vec::new();
        for ch in &call.children {
            collect_free_idents_from_node(ch, span, loop_vars, &mut child_idents)?;
        }
        let child_clones = emit_clone_lets(&child_idents);
        let (sub_body, root_slots) = emit_static_subblock_body(
            &call.children,
            (ctx.source_base_dir, ctx.scanned_state),
            span,
            parent_path_expr,
            None,
            loop_vars,
        )?;
        quote! {
            let __children_frag = {
                #child_clones
                ::krui::ViewFragment::new(move |__tree: &mut ::krui::ViewTree, __parent: ::std::option::Option<::krui::NodeId>| {
                    #sub_body
                    ::std::vec![#(__slots[#root_slots]),*]
                })
            };
            let __builder = __builder.children(__children_frag);
        }
    };
    let anchor_tok = quote!(__slots[#slot_idx]);
    Ok(quote! {{
        let __builder = #comp_ident::__krui_props_builder();
        #(#prop_setters)*
        #children_setter
        let __one_shot_builder = ::std::cell::RefCell::new(::std::option::Option::Some(__builder));
        let __branch_fn = || -> ::std::option::Option<usize> { ::std::option::Option::Some(0) };
        let __mount_cb: ::krui::BranchMountFn = ::std::rc::Rc::new(
            move |__tree: &mut ::krui::ViewTree, __p: ::std::option::Option<::krui::NodeId>| {
                let ::std::option::Option::Some(__b) = __one_shot_builder.borrow_mut().take() else {
                    return ::std::vec::Vec::new();
                };
                let __frag = <#comp_ident as ::krui::KruiComponent>::render_with_props(__b.build_props());
                ::krui::__private::ui_types::component::with_component_mount(|| {
                    ::krui::ViewFragment::mount(__frag, __tree, __p)
                })
            },
        );
        __tree.attach_if_to_anchor(#parent_node_expr, #anchor_tok, __branch_fn, ::std::vec![__mount_cb]);
    }})
}

fn push_preview_slot_path_stmt(
    entry: &FlatSlot<'_>,
    parent_path_expr: &TokenStream2,
    fk: Option<&Ident>,
    out: &mut Vec<TokenStream2>,
) {
    if !cfg!(feature = "preview") {
        return;
    }
    let n = entry.node;
    let slot_idx = entry.slot;
    let p_ident = format_ident!("__krui_slot_path_{slot_idx}");
    let p_expr = format_path_expr(
        parent_path_expr,
        fk,
        entry.sibling_idx,
        n.tag.as_str(),
        n.id.as_deref(),
        "",
    );
    out.push(quote! {
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        let #p_ident = {
            let __p = #p_expr;
            __tree.set_node_preview_path_key(__slots[#slot_idx], __p.clone());
            __p
        };
        #[cfg(not(all(debug_assertions, not(target_arch = "wasm32"))))]
        let #p_ident = "";
        let _ = &#p_ident;
    });
}

fn emit_element_text_interp_bindings(
    n: &CompiledNode,
    span: Span,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    let dyn_text = emit_dyn_interp(
        n.text_parts.as_slice(),
        span,
        "set_static_text",
        "bind_dynamic_text",
        loop_vars,
    )?;
    let dyn_ph = emit_dyn_interp(
        n.placeholder_parts.as_slice(),
        span,
        "set_placeholder",
        "bind_dynamic_placeholder",
        loop_vars,
    )?;
    let dyn_aria = emit_dyn_interp(
        n.aria_label_parts.as_slice(),
        span,
        "set_aria_label",
        "bind_dynamic_aria_label",
        loop_vars,
    )?;
    let dyn_title = emit_dyn_interp(
        n.title_parts.as_slice(),
        span,
        "set_title",
        "bind_dynamic_title",
        loop_vars,
    )?;
    Ok(quote! { #dyn_text #dyn_ph #dyn_aria #dyn_title })
}

fn emit_element_dynamic_stmts(
    entry: &FlatSlot<'_>,
    ctx: &mut FlatEmitCtx<'_>,
    parent_path_expr: &TokenStream2,
    fk: Option<&Ident>,
    out: &mut Vec<TokenStream2>,
) -> Result<(), syn::Error> {
    let source_base_dir = ctx.source_base_dir;
    let span = ctx.span;
    let loop_vars = ctx.loop_vars;
    let n = entry.node;
    let slot_idx = entry.slot;
    push_preview_slot_path_stmt(entry, parent_path_expr, fk, out);
    let dyn_attrs = emit_dynamic_attr_bindings(n, span, loop_vars)?;
    let dyn_style = emit_dynamic_inline_style_binding(n, span, loop_vars)?;
    let paint = emit_paint_slot_bindings(n, span, loop_vars)?;
    let layout = emit_layout_slot_bindings(n, span, loop_vars)?;
    let dyn_select = emit_select_children_binding(n, span, loop_vars)?;
    let rich = emit_rich_text_slot(n, span, loop_vars)?;
    let text_interp = emit_element_text_interp_bindings(n, span, loop_vars)?;
    let dyn_class = if has_dyn_parts(&n.class_parts) {
        emit_class_binding(n, span, loop_vars)?
    } else {
        quote! {}
    };
    let media = emit_dynamic_media_slots(n, source_base_dir, span, loop_vars)?;
    let events = emit_dynamic_element_event_bindings(
        n,
        span,
        loop_vars,
        ctx.hoister.as_deref_mut(),
        ctx.scanned_state,
    )?;
    let directives = crate::codegen_directives::emit_directive_bindings(
        n,
        span,
        loop_vars,
        ctx.hoister.as_deref_mut(),
    )?;
    let all_tokens = quote! {
        #(#dyn_attrs)* #dyn_style #dyn_select #rich
        #text_interp #dyn_class #media
        #(#paint)* #(#layout)* #events #directives
    };
    if !all_tokens.is_empty() {
        out.push(quote! {{
            let __node_id = __slots[#slot_idx];
            #all_tokens
        }});
    }
    Ok(())
}

fn emit_dyn_interp(
    parts: &[CompiledTextPart],
    span: Span,
    static_m: &str,
    dyn_m: &str,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    if !has_dyn_parts(parts) {
        return Ok(quote! {});
    }
    emit_interpolated_slot(
        parts,
        span,
        format_ident!("{static_m}"),
        format_ident!("{dyn_m}"),
        loop_vars,
    )
}
