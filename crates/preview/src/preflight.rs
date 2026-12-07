//! Whole-document preflight validation for `krui-preview` before tearing down an active `ViewTree`.

use crate::eval::{try_eval_bool, validate_template_expr, EvalError};
use crate::preflight_slots::{validate_event_and_binding_slots, validate_paint_and_layout_slots};
use krui_compiler::{
    CompileError, CompiledComponentCall, CompiledDocument, CompiledDynamicSelectOption,
    CompiledFor, CompiledIf, CompiledNode, CompiledNodeKind, CompiledSelectChild, CompiledTextPart,
    TemplateExpr,
};
use krui_core::{CallError, DynSignal, Registry, Value};

/// Validates all nodes, branches (including inactive `<else-if>`/`<else>` and `<for>`/`<empty>` branches),
/// and binding slots (`text`, `placeholder`, `aria-label`, `class`, `paint`, `layout`, `disabled`,
/// `onclick`, `bind:value`, `oninput`, `onchange`, `onkeydown`, `ondraw`) in `doc` against `registry`
/// before mutating or tearing down an existing `ViewTree`.
pub fn validate_compiled_document_against_registry(
    doc: &CompiledDocument,
    registry: &dyn Registry,
) -> Result<(), CompileError> {
    for root in &doc.roots {
        validate_node(root, registry, &[], doc.source_path.as_deref())?;
    }
    Ok(())
}

pub(crate) fn expr_uses_untyped_var(expr: &TemplateExpr, untyped_vars: &[&str]) -> bool {
    if untyped_vars.is_empty() {
        return false;
    }
    match expr {
        TemplateExpr::Path(segs) => segs
            .first()
            .is_some_and(|h| untyped_vars.contains(&h.as_str())),
        TemplateExpr::EnumVariant(_) | TemplateExpr::Literal(_) => false,
        TemplateExpr::Unary { expr: inner, .. } => expr_uses_untyped_var(inner, untyped_vars),
        TemplateExpr::Binary { left, right, .. } => {
            expr_uses_untyped_var(left, untyped_vars) || expr_uses_untyped_var(right, untyped_vars)
        }
        TemplateExpr::Call { receiver, args, .. } => {
            receiver
                .first()
                .is_some_and(|h| untyped_vars.contains(&h.as_str()))
                || args.iter().any(|a| expr_uses_untyped_var(a, untyped_vars))
        }
        TemplateExpr::InlineClosure { .. } => false,
    }
}

fn validate_outer_subexprs_when_untyped(
    expr: &TemplateExpr,
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
) -> Result<(), CompileError> {
    if !expr_uses_untyped_var(expr, untyped_vars) {
        let _ =
            validate_template_expr(expr, registry).map_err(|e| to_compile_err(e, source_path))?;
        return Ok(());
    }
    match expr {
        TemplateExpr::Unary { expr: inner, .. } => {
            validate_outer_subexprs_when_untyped(inner, registry, untyped_vars, source_path)
        }
        TemplateExpr::Binary { left, right, .. } => {
            validate_outer_subexprs_when_untyped(left, registry, untyped_vars, source_path)?;
            validate_outer_subexprs_when_untyped(right, registry, untyped_vars, source_path)
        }
        TemplateExpr::Call { args, .. } => {
            for a in args {
                validate_outer_subexprs_when_untyped(a, registry, untyped_vars, source_path)?;
            }
            Ok(())
        }
        TemplateExpr::Path(_)
        | TemplateExpr::EnumVariant(_)
        | TemplateExpr::Literal(_)
        | TemplateExpr::InlineClosure { .. } => Ok(()),
    }
}

pub(crate) fn validate_any_expr(
    expr: &TemplateExpr,
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
) -> Result<Option<Value>, CompileError> {
    if expr_uses_untyped_var(expr, untyped_vars) {
        validate_outer_subexprs_when_untyped(expr, registry, untyped_vars, source_path)?;
        Ok(None)
    } else {
        validate_template_expr(expr, registry)
            .map(Some)
            .map_err(|e| to_compile_err(e, source_path))
    }
}

pub(crate) fn to_compile_err(
    err: EvalError,
    source_path: Option<&std::path::Path>,
) -> CompileError {
    let mut ce = CompileError::new(1, 1, err.to_string());
    if let Some(p) = source_path {
        ce = ce.with_file(p.to_path_buf());
    }
    ce
}

fn validate_node(
    node: &CompiledNode,
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
) -> Result<(), CompileError> {
    match &node.kind {
        CompiledNodeKind::If(cif) => validate_if_node(cif, registry, untyped_vars, source_path),
        CompiledNodeKind::For(cfor) => validate_for_node(cfor, registry, untyped_vars, source_path),
        CompiledNodeKind::ComponentCall(call) => {
            validate_component_call_node(call, registry, untyped_vars, source_path)
        }
        CompiledNodeKind::Element => {
            validate_element_node(node, registry, untyped_vars, source_path)
        }
    }
}

fn is_component_event_prop(name: &str) -> bool {
    name == "onclick" || name == "oninput" || name == "onchange" || name.starts_with("on_")
}

fn validate_component_call_node(
    call: &CompiledComponentCall,
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
) -> Result<(), CompileError> {
    for prop in &call.props {
        if matches!(prop.expr, TemplateExpr::InlineClosure { .. }) {
            continue;
        }
        if is_component_event_prop(&prop.name) {
            validate_component_event_prop(
                &prop.name,
                &prop.expr,
                registry,
                untyped_vars,
                source_path,
            )?;
        } else {
            let _ = validate_any_expr(&prop.expr, registry, untyped_vars, source_path)?;
        }
    }
    for child in &call.children {
        validate_node(child, registry, untyped_vars, source_path)?;
    }
    Ok(())
}

fn validate_component_event_prop(
    prop_name: &str,
    expr: &TemplateExpr,
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
) -> Result<(), CompileError> {
    if expr_uses_untyped_var(expr, untyped_vars) {
        return validate_outer_subexprs_when_untyped(expr, registry, untyped_vars, source_path);
    }
    match expr {
        TemplateExpr::Path(segs) if segs.len() >= 2 => {
            if validate_template_expr(expr, registry).is_ok() {
                return Ok(());
            }
            let joined = segs.join(".");
            crate::preflight_slots::probe_method_event_call(
                registry,
                &joined,
                &[],
                matches!(prop_name, "onclick" | "on_click"),
            )
            .map_err(|e| to_compile_err(e, source_path))
        }
        TemplateExpr::Call {
            receiver,
            method,
            args,
        } => {
            let mut eval_args = Vec::with_capacity(args.len());
            for a in args {
                eval_args.push(
                    validate_template_expr(a, registry)
                        .map_err(|e| to_compile_err(e, source_path))?,
                );
            }
            let mut full = receiver.join(".");
            if !full.is_empty() {
                full.push('.');
            }
            full.push_str(method);
            crate::preflight_slots::probe_method_event_call(
                registry,
                &full,
                &eval_args,
                matches!(prop_name, "onclick" | "on_click"),
            )
            .map_err(|e| to_compile_err(e, source_path))
        }
        _ => {
            let _ = validate_any_expr(expr, registry, untyped_vars, source_path)?;
            Ok(())
        }
    }
}

fn validate_if_node(
    cif: &CompiledIf,
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
) -> Result<(), CompileError> {
    for br in &cif.branches {
        if let Some(cond_expr) = &br.condition {
            if let Some(val) = validate_any_expr(cond_expr, registry, untyped_vars, source_path)? {
                try_eval_bool(&val).map_err(|e| to_compile_err(e, source_path))?;
            }
        }
        for child in &br.children {
            validate_node(child, registry, untyped_vars, source_path)?;
        }
    }
    Ok(())
}

struct PreflightForItemReg<'a> {
    parent: &'a dyn Registry,
    item_var: &'a str,
    sample_item: Option<&'a Value>,
}

impl Registry for PreflightForItemReg<'_> {
    fn get(&self, path: &str) -> Option<Value> {
        let trimmed = path.trim();
        if trimmed == self.item_var {
            return Some(
                self.sample_item
                    .cloned()
                    .unwrap_or_else(|| Value::Str(String::new())),
            );
        }
        if let Some(tail) = trimmed
            .strip_prefix(self.item_var)
            .and_then(|r| r.strip_prefix('.'))
        {
            if let Some(item) = self.sample_item {
                if let Value::Record(rec) = item {
                    return rec.get(tail);
                }
                return None;
            }
            return Some(Value::Str(String::new()));
        }
        self.parent.get(path)
    }

    fn signal(&self, path: &str) -> Option<DynSignal> {
        let trimmed = path.trim();
        if trimmed == self.item_var
            || trimmed
                .strip_prefix(self.item_var)
                .and_then(|r| r.strip_prefix('.'))
                .is_some()
        {
            if let Some(Value::Record(rec)) = self.sample_item {
                if let Some(tail) = trimmed
                    .strip_prefix(self.item_var)
                    .and_then(|r| r.strip_prefix('.'))
                {
                    return rec.signal(tail);
                }
            }
            return None;
        }
        self.parent.signal(path)
    }

    fn call(&self, name: &str, args: &[Value]) -> Result<Value, CallError> {
        self.parent.call(name, args)
    }

    fn validate_call(&self, name: &str, args: &[Value]) -> Result<Value, CallError> {
        if let Some(tail) = name
            .trim()
            .strip_prefix(self.item_var)
            .and_then(|r| r.strip_prefix('.'))
        {
            if let Some(Value::Record(rec)) = self.sample_item {
                return rec.validate_call(tail, args);
            }
            return Err(CallError::UnknownMethod(name.to_string()));
        }
        self.parent.validate_call(name, args)
    }
}

fn validate_for_node(
    cfor: &CompiledFor,
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
) -> Result<(), CompileError> {
    let maybe_list = validate_any_expr(&cfor.list, registry, untyped_vars, source_path)?;
    let sample_item = match &maybe_list {
        Some(Value::List(items)) => items.first(),
        Some(other) => {
            return Err(to_compile_err(
                EvalError::TypeError(format!("`<for each>` requires List value, got {other:?}")),
                source_path,
            ));
        }
        None => None,
    };

    for empty_child in &cfor.empty_body {
        validate_node(empty_child, registry, untyped_vars, source_path)?;
    }

    let item_reg = PreflightForItemReg {
        parent: registry,
        item_var: &cfor.item_var,
        sample_item,
    };
    let mut inner_untyped: Vec<&str> = untyped_vars.to_vec();
    if sample_item.is_none() {
        inner_untyped.push(cfor.item_var.as_str());
    }
    let _ = validate_any_expr(&cfor.key, &item_reg, &inner_untyped, source_path)?;
    for body_child in &cfor.body {
        validate_node(body_child, &item_reg, &inner_untyped, source_path)?;
    }
    Ok(())
}

fn validate_element_node(
    node: &CompiledNode,
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
) -> Result<(), CompileError> {
    for part in node
        .text_parts
        .iter()
        .chain(node.placeholder_parts.iter())
        .chain(node.aria_label_parts.iter())
        .chain(node.title_parts.iter())
        .chain(node.img_src.iter())
        .chain(node.img_alt.iter())
        .chain(node.link_href.iter())
        .chain(node.class_parts.iter())
        .chain(node.dynamic_inline_style_parts.iter())
        .chain(node.dynamic_attrs.iter().flat_map(|a| a.parts.iter()))
        .chain(node.rich_spans.iter().flat_map(|s| s.parts.iter()))
    {
        if let CompiledTextPart::Dynamic { expr, .. } = part {
            let _ = validate_any_expr(expr, registry, untyped_vars, source_path)?;
        }
    }

    validate_select_children(&node.select_children, registry, untyped_vars, source_path)?;
    validate_paint_and_layout_slots(node, registry, untyped_vars, source_path)?;
    validate_event_and_binding_slots(node, registry, untyped_vars, source_path)?;
    for dir in &node.directives {
        if let Some(expr) = &dir.expr {
            let _ = validate_any_expr(expr, registry, untyped_vars, source_path)?;
        }
    }

    for child in &node.children {
        validate_node(child, registry, untyped_vars, source_path)?;
    }
    Ok(())
}

fn validate_select_children(
    children: &[CompiledSelectChild],
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
) -> Result<(), CompileError> {
    for child in children {
        match child {
            CompiledSelectChild::Option(opt) => {
                validate_select_option_parts(opt, registry, untyped_vars, source_path)?;
            }
            CompiledSelectChild::For(sfor) => {
                let maybe_list =
                    validate_any_expr(&sfor.list, registry, untyped_vars, source_path)?;
                let sample_item = match &maybe_list {
                    Some(Value::List(items)) => items.first(),
                    Some(other) => {
                        return Err(to_compile_err(
                            EvalError::TypeError(format!(
                                "`<for each>` requires List value, got {other:?}"
                            )),
                            source_path,
                        ));
                    }
                    None => None,
                };
                let item_reg = PreflightForItemReg {
                    parent: registry,
                    item_var: &sfor.item_var,
                    sample_item,
                };
                let mut inner_untyped: Vec<&str> = untyped_vars.to_vec();
                if sample_item.is_none() {
                    inner_untyped.push(sfor.item_var.as_str());
                }
                let _ = validate_any_expr(&sfor.key, &item_reg, &inner_untyped, source_path)?;
                for opt in &sfor.options {
                    validate_select_option_parts(opt, &item_reg, &inner_untyped, source_path)?;
                }
            }
        }
    }
    Ok(())
}

fn validate_select_option_parts(
    opt: &CompiledDynamicSelectOption,
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
) -> Result<(), CompileError> {
    for parts in [&opt.value_parts, &opt.label_parts] {
        for part in parts {
            if let CompiledTextPart::Dynamic { expr, .. } = part {
                let _ = validate_any_expr(expr, registry, untyped_vars, source_path)?;
            }
        }
    }
    Ok(())
}
