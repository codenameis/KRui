//! Loop schema inference, sample row synthesis, and Studio field snapshot helpers for `eval_state`.

use super::{PreviewValue, StudioFieldSnapshot};
use krui_htmlx_parser::{Expr, TemplateNode, TextPart};
use std::collections::BTreeMap;

pub(super) fn literal_hint(expr: &Expr) -> Option<PreviewValue> {
    match expr {
        Expr::Bool(_) => Some(PreviewValue::Bool(false)),
        Expr::Int(_) => Some(PreviewValue::Int(0)),
        Expr::Float(_) => Some(PreviewValue::Float(0.0)),
        Expr::Str(_) => Some(PreviewValue::Str(String::new())),
        _ => None,
    }
}

pub(super) fn collect_loop_subfields(
    expr: &Expr,
    item_var: &str,
    out: &mut BTreeMap<String, PreviewValue>,
) {
    match expr {
        Expr::Path(parts)
            if parts.first().map(String::as_str) == Some(item_var) && parts.len() >= 2 =>
        {
            out.entry(parts[1].clone())
                .or_insert_with(|| PreviewValue::Str(parts[1].clone()));
        }
        Expr::Not(inner) => collect_loop_subfields(inner, item_var, out),
        Expr::Binary { lhs, rhs, .. } => {
            collect_loop_subfields(lhs, item_var, out);
            collect_loop_subfields(rhs, item_var, out);
        }
        _ => {}
    }
}

pub(super) fn collect_loop_subfields_nodes(
    nodes: &[TemplateNode],
    item_var: &str,
    out: &mut BTreeMap<String, PreviewValue>,
) {
    for node in nodes {
        match node {
            TemplateNode::Element(el) => {
                for (_, e) in &el.attrs.bound_attrs {
                    collect_loop_subfields(e, item_var, out);
                }
                for (_, e) in &el.attrs.class_toggles {
                    collect_loop_subfields(e, item_var, out);
                }
                if let Some(parts) = &el.inline_text {
                    for p in parts {
                        if let TextPart::Expr(e) = p {
                            collect_loop_subfields(e, item_var, out);
                        }
                    }
                }
                collect_loop_subfields_nodes(&el.children, item_var, out);
            }
            TemplateNode::Component(comp) => {
                for (_, e) in &comp.attrs.bound_attrs {
                    collect_loop_subfields(e, item_var, out);
                }
                for (_, sn) in &comp.slots {
                    collect_loop_subfields_nodes(sn, item_var, out);
                }
            }
            TemplateNode::If {
                cond,
                then_children,
                else_children,
                ..
            } => {
                collect_loop_subfields(cond, item_var, out);
                collect_loop_subfields_nodes(then_children, item_var, out);
                collect_loop_subfields_nodes(else_children, item_var, out);
            }
            TemplateNode::Each {
                list_expr,
                key_expr,
                children,
                ..
            } => {
                collect_loop_subfields(list_expr, item_var, out);
                collect_loop_subfields(key_expr, item_var, out);
                collect_loop_subfields_nodes(children, item_var, out);
            }
            TemplateNode::Text(parts, _) => {
                for p in parts {
                    if let TextPart::Expr(e) = p {
                        collect_loop_subfields(e, item_var, out);
                    }
                }
            }
            TemplateNode::Slot { .. } => {}
        }
    }
}

pub(super) fn make_sample_item(
    seq: usize,
    schema: &BTreeMap<String, PreviewValue>,
) -> PreviewValue {
    if schema.is_empty() {
        return PreviewValue::Str(format!("Item {seq}"));
    }
    let mut obj = BTreeMap::new();
    for field in schema.keys() {
        let val = if field == "id" {
            PreviewValue::Int(seq as i64)
        } else {
            PreviewValue::Str(format!("{field} {seq}"))
        };
        obj.insert(field.clone(), val);
    }
    PreviewValue::Object(obj)
}

pub(super) fn collect_snapshots(
    prefix: &str,
    val: &PreviewValue,
    roles: &BTreeMap<String, String>,
    options: &BTreeMap<String, Vec<String>>,
    out: &mut Vec<StudioFieldSnapshot>,
) {
    let role = || {
        roles
            .get(prefix)
            .cloned()
            .unwrap_or_else(|| "state".to_string())
    };
    match val {
        PreviewValue::Object(map) => {
            for (k, v) in map {
                collect_snapshots(&format!("{prefix}.{k}"), v, roles, options, out);
            }
        }
        PreviewValue::List(items) => out.push(StudioFieldSnapshot {
            name: prefix.to_string(),
            kind: "list".to_string(),
            role: role(),
            value: format!("{}", items.len()),
            writable: true,
            list_len: Some(items.len()),
            options: Vec::new(),
        }),
        scalar => out.push(StudioFieldSnapshot {
            name: prefix.to_string(),
            kind: scalar.kind_name().to_string(),
            role: role(),
            value: scalar.to_display_string(),
            writable: true,
            list_len: None,
            options: options.get(prefix).cloned().unwrap_or_default(),
        }),
    }
}
