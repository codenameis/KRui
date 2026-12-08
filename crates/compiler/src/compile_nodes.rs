//! Recursively lowers expanded [`RawHtmlNode`] AST subtrees into slim [`CompiledNode`] IR
//! with Stylo-ready attributes/classes/inline styles, SVG vector ops, and slot bindings.

use crate::component_subst::parse_component_props;
use crate::control_attrs::{build_compiled_element_node, parse_element_text_and_placeholder};
use crate::element_attrs::{extract_select_options, parse_element_attributes};
use crate::expr::parse_template_expr;
use crate::html::{AttrSyntax, RawAttr, RawHtmlNode, RawIfBranch};
use crate::inline_style_slots::analyze_element_inline_style;
use crate::interpolation::parse_interpolated_text_strict;
use crate::line_col_at;
use crate::rich_inline::maybe_collapse_rich_inline_paragraph;
use crate::source_span::{line_col_utf16_at, SourceSpan};
use crate::{
    CompileError, CompileWarning, CompileWarningKind, CompiledComponentCall, CompiledComponentProp,
    CompiledFor, CompiledIf, CompiledIfBranch, CompiledNode, CompiledNodeKind, HtmlTag,
};

fn apply_node_span(
    node: &mut CompiledNode,
    source: &str,
    start_offset: usize,
    end_offset: usize,
    resolved: Option<SourceSpan>,
) {
    if let Some(sp) = resolved {
        node.source_line = sp.start_line;
        node.source_column = sp.start_column;
        node.end_line = sp.end_line;
        node.end_column = sp.end_column;
        node.source_file = sp.file;
        node.call_site = sp.call_site.map(|b| *b);
    } else {
        let (sl, sc) = line_col_utf16_at(source, start_offset);
        let (el, ec) = line_col_utf16_at(source, end_offset.max(start_offset));
        node.source_line = sl;
        node.source_column = sc;
        node.end_line = el;
        node.end_column = ec;
    }
}

pub(crate) fn compile_expanded_roots(
    source: &str,
    raw_nodes: Vec<RawHtmlNode>,
    warnings: &mut Vec<CompileWarning>,
) -> Result<Vec<CompiledNode>, CompileError> {
    compile_node_list(source, raw_nodes, warnings, false)
}

fn compile_node_list(
    source: &str,
    raw_nodes: Vec<RawHtmlNode>,
    warnings: &mut Vec<CompileWarning>,
    in_keyed_for_direct_item: bool,
) -> Result<Vec<CompiledNode>, CompileError> {
    let mut out = Vec::with_capacity(raw_nodes.len());
    for raw in raw_nodes {
        match raw {
            RawHtmlNode::Element {
                tag,
                custom_tag,
                tag_offset,
                end_offset,
                resolved_span,
                attributes,
                text_content,
                text_offset,
                children,
            } => out.push(compile_element_node(
                source,
                (tag, custom_tag, tag_offset, end_offset, resolved_span),
                attributes,
                (text_content, text_offset),
                children,
                warnings,
                in_keyed_for_direct_item,
            )?),
            RawHtmlNode::TextRun {
                text,
                offset,
                end_offset,
                resolved_span,
            } => {
                let mut span = CompiledNode::from_kind(CompiledNodeKind::Element);
                span.tag = HtmlTag::Span;
                span.is_synthetic_text_run = true;
                span.text_parts = parse_interpolated_text_strict(source, offset, &text)?;
                apply_node_span(&mut span, source, offset, end_offset, resolved_span);
                out.push(span);
            }
            RawHtmlNode::If {
                tag_offset,
                end_offset,
                resolved_span,
                branches,
            } => {
                out.push(compile_if_node(
                    source,
                    (tag_offset, end_offset, resolved_span),
                    branches,
                    warnings,
                )?);
            }
            RawHtmlNode::For {
                tag_offset,
                end_offset,
                resolved_span,
                item_var,
                list_expr,
                key_expr,
                body,
                empty_body,
            } => {
                out.push(compile_for_node(
                    source,
                    (tag_offset, end_offset, resolved_span),
                    (item_var, list_expr, key_expr),
                    body,
                    empty_body,
                    warnings,
                )?);
            }
            RawHtmlNode::Component {
                name,
                tag_offset,
                end_offset,
                resolved_span,
                attributes,
                children,
            } => out.push(compile_rust_component_node(
                source,
                (name, tag_offset, end_offset, resolved_span),
                attributes,
                children,
                warnings,
            )?),
            RawHtmlNode::Slot { tag_offset, .. } => {
                return Err(CompileError::at_offset(
                    source,
                    tag_offset,
                    "`<slot/>` is only valid inside a `<component>` definition",
                ));
            }
        }
    }
    Ok(out)
}

fn compile_element_node(
    source: &str,
    (tag, custom_tag, tag_offset, end_offset, resolved_span): (
        HtmlTag,
        Option<String>,
        usize,
        usize,
        Option<SourceSpan>,
    ),
    attributes: Vec<RawAttr>,
    (text_content, text_offset): (String, usize),
    mut raw_children: Vec<RawHtmlNode>,
    warnings: &mut Vec<CompileWarning>,
    in_keyed_for_direct_item: bool,
) -> Result<CompiledNode, CompileError> {
    let attrs = parse_element_attributes(source, tag, &attributes)?;
    if let Some(flip_off) = attrs.animate_flip {
        if !in_keyed_for_direct_item {
            return Err(CompileError::at_offset(
                source,
                flip_off,
                "`animate:flip` is only valid on direct item elements inside a keyed `<for each={...} key={...}>`",
            ));
        }
    }
    let (sl, sc) = line_col_at(source, tag_offset);
    if !matches!(tag, HtmlTag::Input | HtmlTag::Textarea | HtmlTag::Select)
        && attrs.bind_value.is_some()
    {
        return Err(CompileError::at_offset(
            source,
            tag_offset,
            format!(
                "`bind:value` is only supported on `<input>`, `<textarea>`, and `<select>`, not `<{}>`",
                tag.as_str()
            ),
        ));
    }
    let select_spec = extract_select_options(source, tag, tag_offset, &mut raw_children)?;
    let svg_data = if tag == HtmlTag::Svg
        && (attrs.media.svg_src.is_empty() || !text_content.trim().is_empty())
    {
        Some(crate::svg_compile::compile_svg_element(
            source,
            tag_offset,
            &attrs.media.svg_root,
            &text_content,
            text_offset,
        )?)
    } else {
        None
    };
    let text_parts = if tag == HtmlTag::Svg {
        (Vec::new(), Vec::new())
    } else {
        parse_element_text_and_placeholder(source, &attrs, text_content, text_offset)?
    };
    let mut analysis = analyze_element_inline_style(source, tag, &attrs)?;
    let flow_hints = (analysis.explicit_flex_dir, analysis.explicit_align_items);
    warnings.append(&mut analysis.warnings);
    let children = compile_node_list(source, raw_children, warnings, false)?;

    let mut node =
        build_compiled_element_node(tag, attrs, analysis, text_parts, select_spec, children);
    if let Some(ref custom_name) = custom_tag {
        warnings.push(CompileWarning {
            kind: CompileWarningKind::UnknownHtmlElement,
            suppressed: false,
            node_tag: custom_name.clone(),
            property: "tag".to_string(),
            signal_expr: format!("{sl}:{sc}"),
            message: format!(
                "Unknown HTML element `<{custom_name}>`; treating as a generic `<div>` container"
            ),
            suggested_fix:
                "Replace with a semantic HTML5 tag or PascalCase component if unintended"
                    .to_string(),
        });
    }
    node.custom_tag = custom_tag;
    node.svg_data = svg_data;
    apply_node_span(&mut node, source, tag_offset, end_offset, resolved_span);
    node.component_scope = attributes
        .iter()
        .find(|(k, _, _, _)| k.eq_ignore_ascii_case("data-krui-scope"))
        .and_then(|(_, v, _, _)| v.split_whitespace().next_back().map(str::to_string));
    maybe_collapse_rich_inline_paragraph(&mut node, flow_hints);
    Ok(node)
}

fn compile_rust_component_node(
    source: &str,
    (name, tag_offset, end_offset, resolved_span): (String, usize, usize, Option<SourceSpan>),
    attributes: Vec<RawAttr>,
    children: Vec<RawHtmlNode>,
    warnings: &mut Vec<CompileWarning>,
) -> Result<CompiledNode, CompileError> {
    let parsed = parse_component_props(source, &name, &attributes)?;
    let mut props = Vec::with_capacity(attributes.len());
    for (raw_name, raw_val, syntax, _) in &attributes {
        let is_two_way = raw_name.starts_with("bind:");
        let prop_name = raw_name.strip_prefix("bind:").unwrap_or(raw_name.as_str());
        if let Some(expr) = parsed.values.get(prop_name) {
            let clean_raw = if *syntax == AttrSyntax::Braced {
                let trimmed = raw_val.trim();
                trimmed
                    .strip_prefix('{')
                    .and_then(|s| s.strip_suffix('}'))
                    .unwrap_or(trimmed)
                    .trim()
                    .to_string()
            } else {
                expr.to_string()
            };
            props.push(CompiledComponentProp {
                name: prop_name.to_string(),
                is_two_way,
                raw_expr: clean_raw,
                expr: expr.clone(),
            });
        }
    }
    let compiled_children = compile_node_list(source, children, warnings, false)?;
    let mut node = CompiledNode::from_kind(CompiledNodeKind::ComponentCall(Box::new(
        CompiledComponentCall {
            name: name.clone(),
            props,
            children: compiled_children,
        },
    )));
    apply_node_span(&mut node, source, tag_offset, end_offset, resolved_span);
    node.component_scope = Some(name);
    Ok(node)
}

fn compile_if_node(
    source: &str,
    (tag_offset, end_offset, resolved_span): (usize, usize, Option<SourceSpan>),
    branches: Vec<RawIfBranch>,
    warnings: &mut Vec<CompileWarning>,
) -> Result<CompiledNode, CompileError> {
    let mut compiled = Vec::with_capacity(branches.len());
    for br in branches {
        let (condition_expr, condition) = match br.condition {
            Some((expr_str, off)) => {
                let parsed = parse_template_expr(source, off, &expr_str)?;
                (Some(expr_str), Some(parsed))
            }
            None => (None, None),
        };
        let children = compile_node_list(source, br.children, warnings, false)?;
        compiled.push(CompiledIfBranch {
            condition_expr,
            condition,
            children,
        });
    }
    let mut out = CompiledNode::from_kind(CompiledNodeKind::If(CompiledIf { branches: compiled }));
    apply_node_span(&mut out, source, tag_offset, end_offset, resolved_span);
    Ok(out)
}

fn compile_for_node(
    source: &str,
    (tag_offset, end_offset, resolved_span): (usize, usize, Option<SourceSpan>),
    (item_var, list_expr, key_expr): (String, String, String),
    raw_body: Vec<RawHtmlNode>,
    raw_empty: Vec<RawHtmlNode>,
    warnings: &mut Vec<CompileWarning>,
) -> Result<CompiledNode, CompileError> {
    let list = parse_template_expr(source, tag_offset, &list_expr)?;
    let key = parse_template_expr(source, tag_offset, &key_expr)?;
    let body = compile_node_list(source, raw_body, warnings, true)?;
    let empty_body = compile_node_list(source, raw_empty, warnings, false)?;
    let mut out = CompiledNode::from_kind(CompiledNodeKind::For(Box::new(CompiledFor {
        item_var,
        list_expr,
        list,
        key_expr,
        key,
        body,
        empty_body,
    })));
    apply_node_span(&mut out, source, tag_offset, end_offset, resolved_span);
    Ok(out)
}
