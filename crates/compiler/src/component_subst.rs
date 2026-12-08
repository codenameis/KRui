//! Component prop parsing, `<slot/>` splicing, and `{prop}` expression substitution.

use crate::component_slots::SlotBindings;
use crate::expr::{
    is_closure_expr_syntax, parse_template_expr, BinaryOp, TemplateExpr, TemplateLit,
};
use crate::html::{AttrSyntax, RawAttr, RawHtmlNode, RawIfBranch};
use crate::html_lexer::scan_template_expr_hole;
use crate::interpolation::{
    ensure_no_pure_braced_in_quotes, extract_braced_inner, is_valid_rust_ident,
    parse_interpolated_text_strict,
};
use crate::source_span::SourceSpan;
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
    for (k, v, syntax, attr_offset) in attrs {
        if matches!(
            k.as_str(),
            "bind_value" | "bind-value" | "bind_checked" | "bind-checked"
        ) {
            let canonical = if k.contains("value") {
                "bind:value"
            } else {
                "bind:checked"
            };
            return Err(CompileError::at_offset(
                source,
                *attr_offset,
                format!(
                    "Legacy prop `{k}` on `<{comp_name}>` is removed; use `{canonical}={{...}}`"
                ),
            ));
        }
        if k.starts_with("on:") {
            let suggested = k.strip_prefix("on:").unwrap_or("");
            return Err(CompileError::at_offset(
                source,
                *attr_offset,
                format!("Legacy event prop `{k}` on `<{comp_name}>` is removed; use `on{suggested}={{...}}`"),
            ));
        }
        if let Some(target_prop) = k.strip_prefix("bind:") {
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
            continue;
        }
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
        let expr = match *syntax {
            AttrSyntax::BareBool => TemplateExpr::Literal(TemplateLit::Bool(true)),
            AttrSyntax::Braced => {
                let inner = extract_braced_inner(source, *attr_offset, k, v)?;
                if is_closure_expr_syntax(inner) {
                    TemplateExpr::InlineClosure {
                        source: inner.to_string(),
                    }
                } else {
                    parse_template_expr(source, *attr_offset, inner)?
                }
            }
            AttrSyntax::Quoted => {
                let parts = parse_interpolated_text_strict(source, *attr_offset, v)?;
                parts_to_prop_expr(parts)
            }
        };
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

#[derive(Clone, Copy)]
struct SubstCtx<'a> {
    props: &'a HashMap<String, TemplateExpr>,
    two_way_props: &'a HashSet<String>,
    slots: &'a SlotBindings,
    call_offset: usize,
    call_span: &'a SourceSpan,
}

pub(crate) fn instantiate_component_body(
    nodes: &[RawHtmlNode],
    props: &HashMap<String, TemplateExpr>,
    two_way_props: &HashSet<String>,
    slots: &SlotBindings,
    call_offset: usize,
    call_span: &SourceSpan,
) -> Vec<RawHtmlNode> {
    instantiate_nodes_ctx(
        nodes,
        SubstCtx {
            props,
            two_way_props,
            slots,
            call_offset,
            call_span,
        },
    )
}

fn instantiate_nodes_ctx(nodes: &[RawHtmlNode], ctx: SubstCtx<'_>) -> Vec<RawHtmlNode> {
    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        match node {
            RawHtmlNode::Slot {
                name: None,
                fallback,
                ..
            } => {
                if ctx.slots.default.is_empty() {
                    let empty_slots = SlotBindings::default();
                    out.extend(instantiate_nodes_ctx(
                        fallback,
                        SubstCtx {
                            slots: &empty_slots,
                            ..ctx
                        },
                    ));
                } else {
                    out.extend(ctx.slots.default.iter().cloned());
                }
            }
            RawHtmlNode::Slot {
                name: Some(n),
                fallback,
                ..
            } => match ctx.slots.named.get(n) {
                Some(list) if !list.is_empty() => out.extend(list.iter().cloned()),
                _ => {
                    let empty_slots = SlotBindings::default();
                    out.extend(instantiate_nodes_ctx(
                        fallback,
                        SubstCtx {
                            slots: &empty_slots,
                            ..ctx
                        },
                    ));
                }
            },
            RawHtmlNode::Element { .. } => {
                if let Some(elem) = try_instantiate_element(node, ctx) {
                    out.push(elem);
                }
            }
            other => out.push(instantiate_single_node(other, ctx)),
        }
    }
    out
}

fn is_pure_slot_wrapper_tree(node: &RawHtmlNode) -> bool {
    match node {
        RawHtmlNode::Slot { .. } => true,
        RawHtmlNode::Element {
            attributes,
            text_content,
            children,
            ..
        } => {
            text_content.trim().is_empty()
                && !attributes
                    .iter()
                    .any(|(k, _, _, _)| k == "id" || k.starts_with("on") || k.starts_with("bind:"))
                && !children.is_empty()
                && children.iter().all(is_pure_slot_wrapper_tree)
        }
        _ => false,
    }
}

fn try_instantiate_element(node: &RawHtmlNode, ctx: SubstCtx<'_>) -> Option<RawHtmlNode> {
    let RawHtmlNode::Element {
        tag,
        custom_tag,
        end_offset,
        resolved_span,
        attributes,
        text_content,
        children,
        ..
    } = node
    else {
        return Some(instantiate_single_node(node, ctx));
    };
    let instantiated_children = instantiate_nodes_ctx(children, ctx);
    if instantiated_children.is_empty() && is_pure_slot_wrapper_tree(node) {
        return None;
    }
    let can_promote_bind = matches!(
        tag,
        crate::HtmlTag::Input | crate::HtmlTag::Textarea | crate::HtmlTag::Select
    );
    Some(RawHtmlNode::Element {
        tag: *tag,
        custom_tag: custom_tag.clone(),
        tag_offset: ctx.call_offset,
        end_offset: *end_offset,
        resolved_span: stamp_call_site_opt(resolved_span.as_ref(), ctx.call_span),
        attributes: rewrite_attrs(
            attributes,
            ctx.props,
            ctx.two_way_props,
            ctx.call_offset,
            false,
            can_promote_bind,
        ),
        text_content: rewrite_interpolated(text_content, ctx.props, false, true),
        text_offset: ctx.call_offset,
        children: instantiated_children,
    })
}

fn stamp_call_site_opt(span: Option<&SourceSpan>, call_span: &SourceSpan) -> Option<SourceSpan> {
    Some(crate::source_span::stamp_call_site(span, call_span))
}

fn instantiate_single_node(node: &RawHtmlNode, ctx: SubstCtx<'_>) -> RawHtmlNode {
    match node {
        RawHtmlNode::Slot {
            name,
            fallback,
            end_offset,
            resolved_span,
            ..
        } => {
            let empty_slots = SlotBindings::default();
            RawHtmlNode::Slot {
                name: name.clone(),
                fallback: instantiate_nodes_ctx(
                    fallback,
                    SubstCtx {
                        slots: &empty_slots,
                        ..ctx
                    },
                ),
                tag_offset: ctx.call_offset,
                end_offset: *end_offset,
                resolved_span: stamp_call_site_opt(resolved_span.as_ref(), ctx.call_span),
            }
        }
        RawHtmlNode::TextRun {
            text,
            end_offset,
            resolved_span,
            ..
        } => RawHtmlNode::TextRun {
            text: rewrite_interpolated(text, ctx.props, false, true),
            offset: ctx.call_offset,
            end_offset: *end_offset,
            resolved_span: stamp_call_site_opt(resolved_span.as_ref(), ctx.call_span),
        },
        RawHtmlNode::Element { .. } => {
            try_instantiate_element(node, ctx).unwrap_or_else(|| node.clone())
        }
        RawHtmlNode::Component {
            name,
            end_offset,
            resolved_span,
            attributes,
            children,
            ..
        } => RawHtmlNode::Component {
            name: name.clone(),
            tag_offset: ctx.call_offset,
            end_offset: *end_offset,
            resolved_span: stamp_call_site_opt(resolved_span.as_ref(), ctx.call_span),
            attributes: rewrite_attrs(
                attributes,
                ctx.props,
                ctx.two_way_props,
                ctx.call_offset,
                true,
                true,
            ),
            children: instantiate_nodes_ctx(children, ctx),
        },
        RawHtmlNode::If {
            end_offset,
            resolved_span,
            branches,
            ..
        } => instantiate_if_node(
            branches,
            (
                *end_offset,
                stamp_call_site_opt(resolved_span.as_ref(), ctx.call_span),
            ),
            ctx,
        ),
        RawHtmlNode::For {
            item_var,
            list_expr,
            key_expr,
            body,
            empty_body,
            end_offset,
            resolved_span,
            ..
        } => instantiate_for_node(
            (item_var, list_expr, key_expr),
            (body, empty_body),
            (
                *end_offset,
                stamp_call_site_opt(resolved_span.as_ref(), ctx.call_span),
            ),
            ctx,
        ),
    }
}

fn instantiate_if_node(
    branches: &[RawIfBranch],
    (end_offset, resolved_span): (usize, Option<SourceSpan>),
    ctx: SubstCtx<'_>,
) -> RawHtmlNode {
    let new_branches = branches
        .iter()
        .map(|br| RawIfBranch {
            condition: br
                .condition
                .as_ref()
                .map(|(c, _)| (rewrite_raw_expr(c, ctx.props), ctx.call_offset)),
            children: instantiate_nodes_ctx(&br.children, ctx),
        })
        .collect();
    RawHtmlNode::If {
        tag_offset: ctx.call_offset,
        end_offset,
        resolved_span,
        branches: new_branches,
    }
}

fn instantiate_for_node(
    (item_var, list_expr, key_expr): (&str, &str, &str),
    (body, empty_body): (&[RawHtmlNode], &[RawHtmlNode]),
    (end_offset, resolved_span): (usize, Option<SourceSpan>),
    ctx: SubstCtx<'_>,
) -> RawHtmlNode {
    let new_list = rewrite_raw_expr(list_expr, ctx.props);
    let mut body_props = ctx.props.clone();
    body_props.remove(item_var);
    RawHtmlNode::For {
        tag_offset: ctx.call_offset,
        end_offset,
        resolved_span,
        item_var: item_var.to_string(),
        list_expr: new_list,
        key_expr: rewrite_raw_expr(key_expr, &body_props),
        body: instantiate_nodes_ctx(
            body,
            SubstCtx {
                props: &body_props,
                ..ctx
            },
        ),
        empty_body: instantiate_nodes_ctx(empty_body, ctx),
    }
}

fn rewrite_attrs(
    attrs: &[RawAttr],
    props: &HashMap<String, TemplateExpr>,
    two_way_props: &HashSet<String>,
    call_offset: usize,
    target_is_component: bool,
    can_promote_bind: bool,
) -> Vec<RawAttr> {
    let mut out = Vec::with_capacity(attrs.len());
    for (k, v, syntax, _) in attrs {
        if can_promote_bind {
            if let Some(promoted_name) =
                promoted_two_way_attr_name(k, v, *syntax, props, two_way_props)
            {
                let new_v = rewrite_interpolated(v, props, true, false);
                out.push((promoted_name, new_v, AttrSyntax::Braced, call_offset));
                continue;
            }
        }
        if !target_is_component && should_omit_empty_optional_attr(k, v, *syntax, props) {
            continue;
        }
        let force_braces = attr_requires_braces(k);
        let (new_v, new_syntax) = match *syntax {
            AttrSyntax::BareBool => (v.clone(), AttrSyntax::BareBool),
            AttrSyntax::Braced => {
                let rewritten = rewrite_interpolated(v, props, force_braces, !target_is_component);
                let next_syntax = if rewritten.trim().starts_with('{') {
                    AttrSyntax::Braced
                } else {
                    AttrSyntax::Quoted
                };
                (rewritten, next_syntax)
            }
            AttrSyntax::Quoted => (
                rewrite_interpolated(v, props, force_braces, !target_is_component),
                AttrSyntax::Quoted,
            ),
        };
        out.push((k.clone(), new_v, new_syntax, call_offset));
    }
    out
}

fn promoted_two_way_attr_name(
    k: &str,
    v: &str,
    syntax: AttrSyntax,
    props: &HashMap<String, TemplateExpr>,
    two_way_props: &HashSet<String>,
) -> Option<String> {
    if syntax == AttrSyntax::BareBool {
        return None;
    }
    let prop_ref = v
        .trim()
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .map(str::trim)?;
    if !matches!(prop_ref, "value" | "checked") {
        return None;
    }
    if (k == "value" || k == "checked")
        && prop_ref == k
        && two_way_props.contains(k)
        && props.contains_key(k)
    {
        return Some(format!("bind:{k}"));
    }
    None
}

fn should_omit_empty_optional_attr(
    k: &str,
    v: &str,
    syntax: AttrSyntax,
    props: &HashMap<String, TemplateExpr>,
) -> bool {
    if syntax == AttrSyntax::BareBool || !is_omittable_optional_attr(k) {
        return false;
    }
    let trimmed = v.trim();
    let Some(prop_name) = trimmed
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .map(str::trim)
    else {
        return false;
    };
    matches!(
        props.get(prop_name),
        Some(TemplateExpr::Literal(TemplateLit::Str(s))) if s.is_empty()
    )
}

fn is_omittable_optional_attr(k: &str) -> bool {
    let kl = k.to_ascii_lowercase();
    kl.starts_with("on")
        || kl.starts_with("bind:")
        || kl.starts_with("bind-")
        || kl.starts_with("style:")
        || matches!(
            kl.as_str(),
            "id" | "title"
                | "aria-label"
                | "placeholder"
                | "href"
                | "value"
                | "checked"
                | "name"
                | "for"
                | "rows"
                | "min"
                | "max"
                | "step"
                | "draw"
        )
}

fn attr_requires_braces(k: &str) -> bool {
    let kl = k.to_ascii_lowercase();
    kl.starts_with("on")
        || kl.starts_with("bind:")
        || kl.starts_with("bind-")
        || kl.starts_with("style:")
        || kl == "draw"
}

fn rewrite_raw_expr(raw: &str, props: &HashMap<String, TemplateExpr>) -> String {
    if props.is_empty() {
        return raw.to_string();
    }
    match parse_template_expr(raw, 0, raw) {
        Ok(ast) => ast.substitute_props(props).to_string(),
        Err(_) => raw.to_string(),
    }
}

fn rewrite_interpolated(
    input: &str,
    props: &HashMap<String, TemplateExpr>,
    force_braces: bool,
    unbox_bool: bool,
) -> String {
    if props.is_empty() || !input.contains("{") {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i..].starts_with("{{") {
            out.push_str("{{");
            i += 2;
            continue;
        }
        if input[i..].starts_with("{") {
            if let Some(next_i) =
                try_rewrite_hole(input, i, props, force_braces, unbox_bool, &mut out)
            {
                i = next_i;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn try_rewrite_hole(
    input: &str,
    i: usize,
    props: &HashMap<String, TemplateExpr>,
    force_braces: bool,
    unbox_bool: bool,
    out: &mut String,
) -> Option<usize> {
    let close = scan_template_expr_hole(input, i).ok()?;
    let inner = input[i + 1..close].trim();
    let (has_frame, clean) = match inner.strip_prefix("frame:") {
        Some(rest) => (true, rest.trim()),
        None => (false, inner),
    };
    let ast = parse_template_expr(clean, 0, clean).ok()?;
    let sub = ast.substitute_props(props);
    if !force_braces && !has_frame {
        match &sub {
            TemplateExpr::Literal(TemplateLit::Str(s)) => {
                push_escaped_static_text(out, s);
                return Some(close + 1);
            }
            TemplateExpr::Literal(TemplateLit::Bool(b)) if unbox_bool => {
                out.push_str(if *b { "true" } else { "false" });
                return Some(close + 1);
            }
            _ => {}
        }
    }
    if has_frame {
        out.push_str(&format!("{{frame:{sub}}}"));
    } else {
        out.push_str(&format!("{{{sub}}}"));
    }
    Some(close + 1)
}

fn push_escaped_static_text(out: &mut String, s: &str) {
    let escaped = s
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace("{", "{{")
        .replace("}", "}}");
    out.push_str(&escaped);
}
