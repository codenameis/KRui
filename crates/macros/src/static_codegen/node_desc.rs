//! Pure `.rdata` `StaticNodeDesc` / `StaticAttrDesc` descriptor builders and text-part helpers.

use krui_compiler::{
    CompiledBoolAttr, CompiledButtonType, CompiledInputType, CompiledNode, CompiledNodeKind,
    CompiledTextPart, HtmlTag,
};
use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};

pub(super) struct FlatSlot<'a> {
    pub(super) slot: usize,
    pub(super) parent_slot: Option<usize>,
    pub(super) sibling_idx: usize,
    pub(super) node: &'a CompiledNode,
}

pub(super) fn flatten_preorder<'a>(
    node: &'a CompiledNode,
    parent_slot: Option<usize>,
    sibling_idx: usize,
    out: &mut Vec<FlatSlot<'a>>,
) {
    let slot = out.len();
    out.push(FlatSlot {
        slot,
        parent_slot,
        sibling_idx,
        node,
    });
    if matches!(node.kind, CompiledNodeKind::Element) {
        for (idx, child) in node.children.iter().enumerate() {
            flatten_preorder(child, Some(slot), idx, out);
        }
    }
}

pub(super) fn emit_static_node_desc(entry: &FlatSlot<'_>) -> TokenStream2 {
    let n = entry.node;
    let p_tok = match entry.parent_slot {
        Some(p) => quote!(::std::option::Option::Some(#p)),
        None => quote!(::std::option::Option::None),
    };
    if !matches!(n.kind, CompiledNodeKind::Element) {
        return quote! {
            ::krui::__private::core::static_ir::StaticNodeDesc {
                parent_slot: #p_tok,
                ..::krui::__private::core::static_ir::StaticNodeDesc::ANCHOR
            }
        };
    }
    let fields = collect_element_desc_fields(n, p_tok);
    quote! {
        ::krui::__private::core::static_ir::StaticNodeDesc {
            #(#fields,)*
            ..::krui::__private::core::static_ir::StaticNodeDesc::BLANK
        }
    }
}

fn push_element_flag_fields(f: &mut Vec<TokenStream2>, n: &CompiledNode) {
    if n.tag == HtmlTag::Button {
        f.push(quote!(is_button: true));
    }
    if n.tag == HtmlTag::Input {
        f.push(quote!(is_input: true));
    }
    if n.tag == HtmlTag::Canvas {
        f.push(quote!(is_canvas: true));
    }
    if n.is_secret_input {
        f.push(quote!(is_secret_input: true));
    }
    if n.is_synthetic_text_run {
        f.push(quote!(is_synthetic_text_run: true));
    }
    if n.animate_flip {
        f.push(quote!(animate_flip: true));
    }
    push_static_bool(f, "disabled", &n.disabled);
    push_static_bool(f, "required", &n.required);
    push_static_bool(f, "checked", &n.checked);
}

fn push_preview_source_fields(f: &mut Vec<TokenStream2>, n: &CompiledNode) {
    if !cfg!(feature = "preview") {
        return;
    }
    let (line, col, end_line, end_col) = (n.source_line, n.source_column, n.end_line, n.end_column);
    f.push(quote!(#[cfg(all(debug_assertions, not(target_arch = "wasm32")))] source_line: #line));
    f.push(quote!(#[cfg(all(debug_assertions, not(target_arch = "wasm32")))] source_column: #col));
    f.push(quote!(#[cfg(all(debug_assertions, not(target_arch = "wasm32")))] end_line: #end_line));
    f.push(quote!(#[cfg(all(debug_assertions, not(target_arch = "wasm32")))] end_column: #end_col));
    if let Some(sf) = n.source_file.as_deref() {
        f.push(quote!(#[cfg(all(debug_assertions, not(target_arch = "wasm32")))] source_file: ::std::option::Option::Some(#sf)));
    }
}

fn collect_element_desc_fields(n: &CompiledNode, parent_tok: TokenStream2) -> Vec<TokenStream2> {
    let tag_str = n.tag.as_str();
    let mut f = vec![quote!(parent_slot: #parent_tok), quote!(tag: #tag_str)];
    push_opt_str(&mut f, "custom_tag", n.custom_tag.as_deref());
    push_opt_str(&mut f, "id", n.id.as_deref());
    push_opt_str(&mut f, "aria_label", n.aria_label.as_deref());
    let static_aria = static_only_parts(&n.aria_label_parts);
    push_opt_str(&mut f, "static_aria_label_slot", static_aria.as_deref());
    push_element_flag_fields(&mut f, n);
    if !has_dyn_parts(&n.class_parts) && !n.classes.is_empty() {
        let cls = &n.classes;
        f.push(quote!(classes: &[#(#cls),*]));
    }
    if !n.static_attrs.is_empty() {
        let pairs = n.static_attrs.iter().map(|(k, v)| {
            quote!(::krui::__private::core::static_ir::StaticAttrDesc { name: #k, value: #v })
        });
        f.push(quote!(attrs: &[#(#pairs),*]));
    }
    if n.dynamic_inline_style_parts.is_empty() {
        push_opt_str(&mut f, "inline_style", n.static_inline_style.as_deref());
    }
    push_control_desc_fields(&mut f, n);
    let st = static_only_parts(&n.text_parts);
    push_opt_str(&mut f, "static_text", st.as_deref());
    let sph = static_only_parts(&n.placeholder_parts);
    push_opt_str(&mut f, "placeholder", sph.as_deref());
    let stl = static_only_parts(&n.title_parts);
    push_opt_str(&mut f, "title", stl.as_deref());
    let slh = static_only_parts(&n.link_href);
    push_opt_str(&mut f, "link_href", slh.as_deref());
    push_preview_source_fields(&mut f, n);
    f
}

fn push_control_desc_fields(f: &mut Vec<TokenStream2>, n: &CompiledNode) {
    push_opt_str(f, "label_for", n.label_for.as_deref());
    push_opt_str(f, "control_name", n.control_name.as_deref());
    match n.button_type {
        CompiledButtonType::Auto => {}
        CompiledButtonType::Button => {
            f.push(
                quote!(button_kind: ::krui::__private::core::static_ir::StaticButtonKind::Button),
            );
        }
        CompiledButtonType::Submit => {
            f.push(
                quote!(button_kind: ::krui::__private::core::static_ir::StaticButtonKind::Submit),
            );
        }
        CompiledButtonType::Reset => {
            f.push(
                quote!(button_kind: ::krui::__private::core::static_ir::StaticButtonKind::Reset),
            );
        }
    }
    if n.select_children.is_empty() && !n.select_options.is_empty() {
        let opts = n.select_options.iter().map(|opt| {
            let (v, l, sel) = (&opt.value, &opt.label, opt.selected);
            quote!(::krui::__private::core::static_ir::StaticSelectOptDesc { value: #v, label: #l, selected: #sel })
        });
        f.push(quote!(select_options: &[#(#opts),*]));
    }
    if n.tag == HtmlTag::Input {
        let ik = match n.input_type {
            CompiledInputType::Checkbox => {
                quote!(::krui::__private::core::static_ir::StaticInputKind::Checkbox)
            }
            CompiledInputType::Radio => {
                quote!(::krui::__private::core::static_ir::StaticInputKind::Radio)
            }
            CompiledInputType::Range => {
                let (min, max, step) = n.range_bounds.unwrap_or((0.0, 100.0, 1.0));
                quote!(::krui::__private::core::static_ir::StaticInputKind::Range(#min, #max, #step))
            }
            CompiledInputType::Password => {
                quote!(::krui::__private::core::static_ir::StaticInputKind::Password)
            }
            CompiledInputType::Number => {
                quote!(::krui::__private::core::static_ir::StaticInputKind::Number)
            }
            CompiledInputType::Email => {
                quote!(::krui::__private::core::static_ir::StaticInputKind::Email)
            }
            CompiledInputType::Search => {
                quote!(::krui::__private::core::static_ir::StaticInputKind::Search)
            }
            _ => quote!(::krui::__private::core::static_ir::StaticInputKind::Text),
        };
        f.push(quote!(input_kind: #ik));
    }
}

pub(super) fn has_dyn_parts(parts: &[CompiledTextPart]) -> bool {
    parts
        .iter()
        .any(|p| matches!(p, CompiledTextPart::Dynamic { .. }))
}

fn static_only_parts(parts: &[CompiledTextPart]) -> Option<String> {
    if parts.is_empty() || has_dyn_parts(parts) {
        return None;
    }
    let mut out = String::new();
    for p in parts {
        if let CompiledTextPart::Static(s) = p {
            out.push_str(s);
        }
    }
    Some(out)
}

fn push_opt_str(f: &mut Vec<TokenStream2>, field: &str, val: Option<&str>) {
    if let Some(s) = val {
        let ident = format_ident!("{field}");
        f.push(quote!(#ident: ::std::option::Option::Some(#s)));
    }
}

fn push_static_bool(f: &mut Vec<TokenStream2>, field: &str, opt: &Option<CompiledBoolAttr>) {
    if let Some(CompiledBoolAttr::Static(b)) = opt {
        let ident = format_ident!("{field}");
        f.push(quote!(#ident: ::std::option::Option::Some(#b)));
    }
}
