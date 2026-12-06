//! Dev-preview mounting helpers for `custom_tag` and static/dynamic HTML attributes.

use crate::eval::{eval_interpolated_parts, eval_template_expr, eval_truthy};
use crate::select_slots::eval_with_temp_item;
use crate::{media_slots, PreviewSavedNodes, StructuralPathKey};
use krui_compiler::{
    CompiledComponentCall, CompiledFor, CompiledIf, CompiledNode, CompiledTextPart, TemplateExpr,
};
use krui_core::{BranchMountFn, NodeId, RegistryRef, Value, ViewTree};
use std::cell::RefCell;
use std::rc::Rc;

fn is_boolean_html_attr(name: &str) -> bool {
    matches!(
        name,
        "open" | "readonly" | "hidden" | "autofocus" | "multiple" | "novalidate" | "inert"
    )
}

pub(crate) fn bind_custom_tag_and_attrs(
    tree: &mut ViewTree,
    node_id: NodeId,
    node: &CompiledNode,
    registry: &RegistryRef,
) {
    if let Some(ref ct) = node.custom_tag {
        tree.set_custom_tag(node_id, ct);
    }
    for (k, v) in &node.static_attrs {
        tree.set_node_attr(node_id, k, v);
    }
    for binding in &node.dynamic_attrs {
        let name = binding.name.clone();
        let parts = binding.parts.clone();
        let reg = registry.clone();
        let has_dyn = parts
            .iter()
            .any(|p| matches!(p, CompiledTextPart::Dynamic { .. }));
        if !has_dyn {
            let val = eval_interpolated_parts(&parts, reg.as_ref(), false);
            if !(is_boolean_html_attr(&name) && val.trim().eq_ignore_ascii_case("false")) {
                tree.set_node_attr(node_id, &name, val);
            }
            continue;
        }
        tree.bind_dynamic_attr(node_id, name.clone(), move || {
            let val = eval_interpolated_parts(&parts, reg.as_ref(), false);
            if is_boolean_html_attr(&name) && val.trim().eq_ignore_ascii_case("false") {
                None
            } else {
                Some(val)
            }
        });
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
pub(crate) fn mount_element_node(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    node: &CompiledNode,
    registry: &RegistryRef,
    parent_path: &str,
    for_key: Option<&str>,
    sibling_index: usize,
    saved: Option<&Rc<RefCell<PreviewSavedNodes>>>,
) -> NodeId {
    let (node_id, path_str) = crate::spawn_and_bind_element_node(
        tree,
        parent,
        node,
        registry,
        parent_path,
        for_key,
        sibling_index,
        saved,
    );
    if node.is_synthetic_text_run {
        tree.mark_synthetic_text_run(node_id);
    }
    if node.animate_flip {
        tree.set_node_animate_flip(node_id, true);
    }
    for (ch_idx, child) in node.children.iter().enumerate() {
        crate::mount_node_with_ctx(
            tree,
            Some(node_id),
            child,
            registry,
            &path_str,
            None,
            ch_idx,
            saved,
        );
    }
    node_id
}

#[expect(
    clippy::too_many_arguments,
    reason = "Matches mount_element_node signature for component placeholder mounting"
)]
pub(crate) fn mount_component_call_node(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    node: &CompiledNode,
    call: &CompiledComponentCall,
    registry: &RegistryRef,
    parent_path: &str,
    for_key: Option<&str>,
    sibling_index: usize,
    saved: Option<&Rc<RefCell<PreviewSavedNodes>>>,
) -> NodeId {
    let path_str = StructuralPathKey {
        parent_path,
        tag: &call.name,
        element_id: node.id.as_deref(),
        for_key,
        sibling_index,
    }
    .to_path_string();
    let node_id = tree.create_element_node(
        parent,
        "div",
        node.id.clone(),
        node.aria_label.clone(),
        false,
        false,
        false,
        false,
    );
    tree.set_custom_tag(node_id, &call.name);
    tree.set_node_preview_path_key(node_id, path_str.clone());
    tree.set_node_source_span_full(
        node_id,
        node.source_file.as_deref(),
        node.source_line,
        node.source_column,
        node.end_line,
        node.end_column,
    );
    for (ch_idx, child) in call.children.iter().enumerate() {
        crate::mount_node_with_ctx(
            tree,
            Some(node_id),
            child,
            registry,
            &path_str,
            None,
            ch_idx,
            saved,
        );
    }
    node_id
}

pub(crate) fn mount_if_node(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    cif: &CompiledIf,
    registry: &RegistryRef,
    if_path: &str,
    saved: Option<&Rc<RefCell<PreviewSavedNodes>>>,
) -> NodeId {
    let conditions: Vec<Option<TemplateExpr>> =
        cif.branches.iter().map(|b| b.condition.clone()).collect();
    let reg_for_cond = registry.clone();
    let branch_selector = move || -> Option<usize> {
        for (idx, cond_opt) in conditions.iter().enumerate() {
            match cond_opt {
                Some(expr) => {
                    if eval_truthy(&eval_template_expr(expr, reg_for_cond.as_ref())) {
                        return Some(idx);
                    }
                }
                None => return Some(idx),
            }
        }
        None
    };
    let doc_base = media_slots::current_preview_doc_base_dir();
    let mut branch_mounters: Vec<BranchMountFn> = Vec::with_capacity(cif.branches.len());
    for (br_idx, br) in cif.branches.iter().enumerate() {
        let children = krui_compiler::ir::clone_compiled_nodes_stack_safe(&br.children);
        let reg_br = registry.clone();
        let br_path = format!("{if_path}/branch[{br_idx}]");
        let saved_br = saved.cloned();
        let br_base = doc_base.clone();
        branch_mounters.push(Rc::new(
            move |tree: &mut ViewTree, parent: Option<NodeId>| {
                media_slots::with_preview_doc_base_dir(br_base.as_deref(), || {
                    let mut ids = Vec::with_capacity(children.len());
                    for (ch_idx, ch) in children.iter().enumerate() {
                        ids.push(crate::mount_node_with_ctx(
                            tree,
                            parent,
                            ch,
                            &reg_br,
                            &br_path,
                            None,
                            ch_idx,
                            saved_br.as_ref(),
                        ));
                    }
                    ids
                })
            },
        ));
    }
    tree.mount_if(parent, branch_selector, branch_mounters)
}

pub(crate) fn mount_for_node(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    cfor: &CompiledFor,
    registry: &RegistryRef,
    for_path: &str,
    saved: Option<&Rc<RefCell<PreviewSavedNodes>>>,
) -> NodeId {
    let list_expr = cfor.list.clone();
    let reg_list = registry.clone();
    let items_fn = move || -> Vec<Value> {
        match eval_template_expr(&list_expr, reg_list.as_ref()) {
            Value::List(items) => items,
            _ => Vec::new(),
        }
    };
    let key_expr = cfor.key.clone();
    let item_var_key = cfor.item_var.clone();
    let reg_key = registry.clone();
    let key_fn = move |item_val: &Value| -> String {
        eval_with_temp_item(&key_expr, reg_key.as_ref(), &item_var_key, item_val).to_string()
    };
    let doc_base = media_slots::current_preview_doc_base_dir();
    let item_mounter = build_for_item_mounter(cfor, registry, for_path, saved, doc_base.clone());
    let empty_mounter =
        build_for_empty_mounter(&cfor.empty_body, registry, for_path, saved, doc_base);
    tree.mount_for(parent, items_fn, key_fn, item_mounter, empty_mounter)
}

type ForItemMountFn =
    Box<dyn Fn(&mut ViewTree, Option<NodeId>, krui_signals::Signal<Value>) -> Vec<NodeId>>;

fn build_for_item_mounter(
    cfor: &CompiledFor,
    registry: &RegistryRef,
    for_path: &str,
    saved: Option<&Rc<RefCell<PreviewSavedNodes>>>,
    item_base: Option<std::path::PathBuf>,
) -> ForItemMountFn {
    let body_nodes = krui_compiler::ir::clone_compiled_nodes_stack_safe(&cfor.body);
    let item_var_body = cfor.item_var.clone();
    let key_expr_body = cfor.key.clone();
    let reg_body = registry.clone();
    let for_path_body = for_path.to_string();
    let saved_body = saved.cloned();
    Box::new(
        move |tree: &mut ViewTree,
              parent: Option<NodeId>,
              item_sig: krui_signals::Signal<Value>| {
            media_slots::with_preview_doc_base_dir(item_base.as_deref(), || {
                let item_reg: RegistryRef = std::rc::Rc::new(crate::ForItemScopeRegistry::new(
                    reg_body.clone(),
                    item_var_body.clone(),
                    item_sig,
                ));
                let k_str = eval_template_expr(&key_expr_body, item_reg.as_ref()).to_string();
                let mut ids = Vec::with_capacity(body_nodes.len());
                for (ch_idx, ch) in body_nodes.iter().enumerate() {
                    ids.push(crate::mount_node_with_ctx(
                        tree,
                        parent,
                        ch,
                        &item_reg,
                        &for_path_body,
                        Some(&k_str),
                        ch_idx,
                        saved_body.as_ref(),
                    ));
                }
                ids
            })
        },
    )
}

fn build_for_empty_mounter(
    empty_body: &[CompiledNode],
    registry: &RegistryRef,
    for_path: &str,
    saved: Option<&Rc<RefCell<PreviewSavedNodes>>>,
    doc_base: Option<std::path::PathBuf>,
) -> Option<BranchMountFn> {
    if empty_body.is_empty() {
        return None;
    }
    let empty_children = krui_compiler::ir::clone_compiled_nodes_stack_safe(empty_body);
    let reg_empty = registry.clone();
    let empty_path = format!("{for_path}/empty");
    let saved_empty = saved.cloned();
    Some(Rc::new(
        move |tree: &mut ViewTree, parent: Option<NodeId>| {
            media_slots::with_preview_doc_base_dir(doc_base.as_deref(), || {
                let mut ids = Vec::with_capacity(empty_children.len());
                for (ch_idx, ch) in empty_children.iter().enumerate() {
                    ids.push(crate::mount_node_with_ctx(
                        tree,
                        parent,
                        ch,
                        &reg_empty,
                        &empty_path,
                        None,
                        ch_idx,
                        saved_empty.as_ref(),
                    ));
                }
                ids
            })
        },
    ))
}
