//! Component attribute parsing (`bind:prop={...}`, braced exprs, interpolated quotes).

use crate::expr::{
    is_closure_expr_syntax, parse_template_expr, BinaryOp, TemplateExpr, TemplateLit,
};
use crate::html::{AttrSyntax, RawAttr};
use crate::interpolation::{
    ensure_no_pure_braced_in_quotes, extract_braced_inner, is_valid_rust_ident,
    parse_interpolated_text_strict,
};
use crate::{CompileError, CompiledTextPart};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default)]
pub(crate) struct ParsedComponentProps {
    pub(crate) values: HashMap<String, TemplateExpr>,
    pub(crate) two_way_props: HashSet<String>,
}

pub(crate) fn parse_component_props(
    source: &str,
    comp_name: &str,
    attrs: &[RawAttr],
) -> Result<ParsedComponentProps, CompileError> {
    let mut out = ParsedComponentProps::default();
    for attr in attrs {
        let (k, _, _, attr_offset) = attr;
        reject_legacy_component_attr(source, comp_name, k, *attr_offset)?;
        if let Some(target_prop) = k.strip_prefix("bind:") {
            parse_two_way_prop(source, comp_name, attr, target_prop, &mut out)?;
            continue;
        }
        let expr = parse_regular_prop_expr(source, comp_name, attr)?;
        if out.values.contains_key(k) {
            return Err(CompileError::at_offset(
                source,
                *attr_offset,
                format!("Duplicate prop `{k}` on component `<{comp_name}>`"),
            ));
        }
        out.values.insert(k.clone(), expr);
    }
    Ok(out)
}

fn reject_legacy_component_attr(
    source: &str,
    comp_name: &str,
    k: &str,
    attr_offset: usize,
) -> Result<(), CompileError> {
    if matches!(
        k,
        "bind_value" | "bind-value" | "bind_checked" | "bind-checked"
    ) {
        let canonical = if k.contains("value") {
            "bind:value"
        } else {
            "bind:checked"
        };
        return Err(CompileError::at_offset(
            source,
            attr_offset,
            format!("Legacy prop `{k}` on `<{comp_name}>` is removed; use `{canonical}={{...}}`"),
        ));
    }
    if let Some(suggested) = k.strip_prefix("on:") {
        return Err(CompileError::at_offset(
            source,
            attr_offset,
            format!(
                "Legacy event prop `{k}` on `<{comp_name}>` is removed; use `on{suggested}={{...}}`"
            ),
        ));
    }
    Ok(())
}

fn parse_two_way_prop(
    source: &str,
    comp_name: &str,
    (k, v, syntax, attr_offset): &RawAttr,
    target_prop: &str,
    out: &mut ParsedComponentProps,
) -> Result<(), CompileError> {
    if *syntax != AttrSyntax::Braced {
        return Err(CompileError::at_offset(
            source,
            *attr_offset,
            format!("Two-way prop `{k}` on `<{comp_name}>` must use `{k}={{expr}}` without quotes"),
        ));
    }
    if !is_valid_rust_ident(target_prop) {
        return Err(CompileError::at_offset(
            source,
            *attr_offset,
            format!("Invalid prop name `{k}` on component `<{comp_name}>`"),
        ));
    }
    let inner = extract_braced_inner(source, *attr_offset, k, v)?;
    let expr = parse_template_expr(source, *attr_offset, inner)?;
    if out.values.contains_key(target_prop) {
        return Err(CompileError::at_offset(
            source,
            *attr_offset,
            format!("Duplicate prop `{target_prop}` on component `<{comp_name}>`"),
        ));
    }
    out.two_way_props.insert(target_prop.to_string());
    out.values.insert(target_prop.to_string(), expr);
    Ok(())
}

fn parse_regular_prop_expr(
    source: &str,
    comp_name: &str,
    (k, v, syntax, attr_offset): &RawAttr,
) -> Result<TemplateExpr, CompileError> {
    if !is_valid_rust_ident(k) {
        return Err(CompileError::at_offset(
            source,
            *attr_offset,
            format!(
                "Invalid prop name `{k}` on component `<{comp_name}>` (expected a Rust identifier)"
            ),
        ));
    }
    ensure_no_pure_braced_in_quotes(source, *attr_offset, k, v, *syntax)?;
    match *syntax {
        AttrSyntax::BareBool => Ok(TemplateExpr::Literal(TemplateLit::Bool(true))),
        AttrSyntax::Braced => {
            let inner = extract_braced_inner(source, *attr_offset, k, v)?;
            if is_closure_expr_syntax(inner) {
                Ok(TemplateExpr::InlineClosure {
                    source: inner.to_string(),
                })
            } else {
                parse_template_expr(source, *attr_offset, inner)
            }
        }
        AttrSyntax::Quoted => {
            let parts = parse_interpolated_text_strict(source, *attr_offset, v)?;
            Ok(parts_to_prop_expr(parts))
        }
    }
}

fn parts_to_prop_expr(parts: Vec<CompiledTextPart>) -> TemplateExpr {
    if parts.is_empty() {
        return TemplateExpr::Literal(TemplateLit::Str(String::new()));
    }
    let mut iter = parts.into_iter().map(|p| match p {
        CompiledTextPart::Static(s) => TemplateExpr::Literal(TemplateLit::Str(s)),
        CompiledTextPart::Dynamic { expr, .. } => expr,
    });
    let first = iter
        .next()
        .unwrap_or_else(|| TemplateExpr::Literal(TemplateLit::Str(String::new())));
    iter.fold(first, |acc, next| TemplateExpr::Binary {
        op: BinaryOp::Add,
        left: Box::new(acc),
        right: Box::new(next),
    })
}
