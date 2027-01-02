//! Shared widget-contract completion, dot-chain resolution, legacy migration, and hover helpers.

use super::catalog::{
    ComponentCatalogEntry, extract_inner_generic, format_emit_hover, format_prop_hover,
    kebab_field_match, levenshtein_best,
};
use super::{IntelCompletion, IntelCompletionKind, IntelDiagnostic, IntelSeverity, IntelSpan};
use crate::component_contract::{
    ComponentContract, PropContract, PropValueKind, builtin_icon_names, is_numeric_rust_type,
    is_static_str_prop_type, resolve_struct_fields_cross_file, strip_literal_quotes,
    unwrap_prop_or_ref_type,
};
use crate::workspace_index::SiblingRsMeta;
use krui_htmlx_parser::{ComponentIr, ElementIr, LineIndex};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Parses a possibly partial dotted expression tail (`"state.na"` -> `(["state"], "na")`).
#[must_use]
pub(super) fn parse_member_chain(expr_tail: &str) -> Option<(Vec<String>, String)> {
    let trimmed = expr_tail.trim_end_matches(' ');
    let start = trimmed
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
        .map_or(0, |i| i + 1);
    let token = trimmed.get(start..)?;
    if !token.contains('.') {
        return None;
    }
    let parts: Vec<&str> = token.split('.').collect();
    let (last, prefix_raw) = parts.split_last()?;
    if prefix_raw.is_empty() || prefix_raw.iter().any(|s| s.is_empty()) {
        return None;
    }
    Some((
        prefix_raw.iter().map(|s| (*s).to_string()).collect(),
        (*last).to_string(),
    ))
}

/// Inputs for walking a dotted member expression chain across files.
pub(super) struct ChainLookupCtx<'a> {
    pub(super) loop_vars: &'a [(String, String)],
    pub(super) current_rs_path: Option<&'a Path>,
    pub(super) meta: &'a SiblingRsMeta,
    pub(super) workspace_root: &'a Path,
    pub(super) vbufs: &'a crate::workspace_index::VirtualBufferMap,
    pub(super) struct_cache: &'a mut BTreeMap<String, Vec<(String, String)>>,
}

/// Walks a multi-level member chain (`a.b.c`) across loop vars, `Prop<Struct>`, and `use` imports.
pub(super) fn resolve_chain_fields(
    chain: &[String],
    ctx: &mut ChainLookupCtx<'_>,
) -> Option<Vec<(String, String)>> {
    let (root, rest) = chain.split_first()?;
    let root_ty = ctx
        .loop_vars
        .iter()
        .find(|(v, _)| v == root)
        .and_then(|(_, list_name)| ctx.meta.field_types.get(list_name))
        .and_then(|ty| extract_inner_generic(ty))
        .or_else(|| ctx.meta.field_types.get(root).map(String::as_str))?;
    let mut cur_ty = unwrap_prop_or_ref_type(root_ty).to_string();
    let mut active_rs = ctx.current_rs_path.map(std::path::Path::to_path_buf);
    let mut active_meta = ctx.meta.clone();
    for seg in rest {
        let resolved = resolve_struct_fields_cross_file(
            &cur_ty,
            active_rs.as_deref(),
            &active_meta,
            ctx.workspace_root,
            ctx.vbufs,
            ctx.struct_cache,
        )?;
        if let Some(next_rs) = resolved.source_rs {
            if active_rs.as_ref() != Some(&next_rs)
                && let Ok(src) = crate::workspace_index::read_with_virtual(&next_rs, ctx.vbufs)
            {
                active_meta = crate::workspace_index::parse_sibling_rs_meta(&src);
            }
            active_rs = Some(next_rs);
        }
        let (_, next_ty) = resolved.fields.into_iter().find(|(f, _)| f == seg)?;
        cur_ty = unwrap_prop_or_ref_type(&next_ty).to_string();
    }
    resolve_struct_fields_cross_file(
        &cur_ty,
        active_rs.as_deref(),
        &active_meta,
        ctx.workspace_root,
        ctx.vbufs,
        ctx.struct_cache,
    )
    .map(|r| r.fields)
}

#[must_use]
pub(super) fn rank_sort_text(matches_expected: bool, label: &str) -> String {
    if matches_expected {
        format!("0_{label}")
    } else {
        format!("1_{label}")
    }
}

#[must_use]
pub(super) fn field_matches_prop_kind(rust_type: &str, expected: &PropValueKind) -> bool {
    let inner = unwrap_prop_or_ref_type(rust_type);
    match expected {
        PropValueKind::Bool => inner == "bool",
        PropValueKind::String | PropValueKind::StringUnion { .. } | PropValueKind::IconName => {
            is_static_str_prop_type(inner)
        }
        PropValueKind::Number => is_numeric_rust_type(inner),
        PropValueKind::Other => false,
    }
}

fn comp_item(
    label: String,
    kind: IntelCompletionKind,
    detail: String,
    insert_text: String,
    is_snippet: bool,
    sort_text: Option<String>,
) -> IntelCompletion {
    IntelCompletion {
        label,
        kind,
        detail,
        documentation: None,
        insert_text,
        is_snippet,
        sort_text,
    }
}

fn format_prop_snippet_arg(prop: &PropContract, stop: &mut usize, force: bool) -> Option<String> {
    let include = force
        || prop.two_way_emit.is_some()
        || prop.default_literal.is_none()
        || matches!(prop.value_kind, PropValueKind::StringUnion { .. });
    if !include {
        return None;
    }
    let cur = *stop;
    *stop += 1;
    let part = match &prop.value_kind {
        PropValueKind::StringUnion { literals, .. } if !literals.is_empty() => {
            let escaped: Vec<String> = literals.iter().map(|s| escape_snippet_choice(s)).collect();
            format!("{}=\"${{{cur}|{}|}}\"", prop.kebab_name, escaped.join(","))
        }
        PropValueKind::IconName => format!("{}=\"${{{cur}:check}}\"", prop.kebab_name),
        PropValueKind::Bool => format!("{}={{${{{cur}:false}}}}", prop.kebab_name),
        PropValueKind::Number => format!("{}={{${{{cur}:0}}}}", prop.kebab_name),
        PropValueKind::String if prop.accepts_static_str => {
            let seed = if force {
                ""
            } else {
                prop.default_literal
                    .as_deref()
                    .and_then(strip_literal_quotes)
                    .unwrap_or(&prop.field_name)
            };
            format!("{}=\"${{{cur}:{seed}}}\"", prop.kebab_name)
        }
        _ => format!("{}={{${{{cur}:{}}}}}", prop.kebab_name, prop.field_name),
    };
    Some(part)
}

fn escape_snippet_choice(raw: &str) -> String {
    raw.replace('\\', "\\\\")
        .replace(',', "\\,")
        .replace('|', "\\|")
        .replace('$', "\\$")
        .replace('}', "\\}")
}

/// Builds a smart scaffold snippet for a catalog component.
pub fn build_component_scaffold(contract: &ComponentContract) -> String {
    let mut attrs = Vec::new();
    let mut stop = 1_usize;
    for prop in &contract.props {
        if let Some(attr) = format_prop_snippet_arg(prop, &mut stop, false) {
            attrs.push(attr);
        }
    }
    if let Some(ev) = contract.emits.first() {
        attrs.push(format!(
            "@{}={{${{{stop}:on_{}}}}}",
            ev.kebab_name, ev.field_name
        ));
        stop += 1;
    }
    let attr_str = if attrs.is_empty() {
        String::new()
    } else {
        format!(" {}", attrs.join(" "))
    };
    if !contract.has_default_slot && contract.named_slots.is_empty() {
        format!("{}{attr_str} />$0", contract.kebab_tag)
    } else {
        let mut body = String::new();
        for slot in &contract.named_slots {
            body.push_str(&format!("  <slot:{slot}>${stop}</slot:{slot}>\n"));
            stop += 1;
        }
        if contract.has_default_slot {
            body.push_str("  $0\n");
        }
        format!(
            "{}{attr_str}>\n{body}</{}>",
            contract.kebab_tag, contract.kebab_tag
        )
    }
}

/// Emits smart scaffold snippet + bare tag fallback for `<tag` completions.
pub(super) fn push_component_tag_completions(
    entry: &ComponentCatalogEntry,
    hover: String,
    out: &mut Vec<IntelCompletion>,
) {
    let mut scaffold = comp_item(
        entry.contract.kebab_tag.clone(),
        IntelCompletionKind::Component,
        format!(
            "{} · {} props",
            entry.contract.group_label,
            entry.contract.props.len()
        ),
        build_component_scaffold(&entry.contract),
        true,
        Some(rank_sort_text(true, &entry.contract.kebab_tag)),
    );
    scaffold.documentation = Some(hover.clone());
    out.push(scaffold);
    let mut bare = comp_item(
        format!("{} (bare tag)", entry.contract.kebab_tag),
        IntelCompletionKind::Component,
        entry.contract.struct_name.clone(),
        entry.contract.kebab_tag.clone(),
        false,
        Some(rank_sort_text(false, &entry.contract.kebab_tag)),
    );
    bare.documentation = Some(hover);
    out.push(bare);
}

/// Emits only attributes not yet present on the custom component opening tag.
pub(super) fn push_remaining_component_attrs(
    entry: &ComponentCatalogEntry,
    present_attrs: &BTreeSet<String>,
    out: &mut Vec<IntelCompletion>,
) {
    for prop in &entry.contract.props {
        if present_attrs.contains(&prop.kebab_name) {
            continue;
        }
        let mut stop = 1_usize;
        let ins = format_prop_snippet_arg(prop, &mut stop, true).unwrap_or_default();
        let tw = if prop.two_way_emit.is_some() {
            " (two-way)"
        } else {
            ""
        };
        let mut item = comp_item(
            prop.kebab_name.clone(),
            IntelCompletionKind::Field,
            format!("{}{tw}", prop.rust_type),
            ins,
            true,
            Some(rank_sort_text(
                prop.default_literal.is_none(),
                &prop.kebab_name,
            )),
        );
        item.documentation = Some(format_prop_hover(entry, &prop.kebab_name));
        out.push(item);
    }
    for emit in &entry.contract.emits {
        let key = format!("@{}", emit.kebab_name);
        if present_attrs.contains(&key) {
            continue;
        }
        let mut item = comp_item(
            key.clone(),
            IntelCompletionKind::Event,
            format!("Emit<{}>", emit.payload_type),
            format!("@{}={{${{1:on_{}}}}}", emit.kebab_name, emit.field_name),
            true,
            Some(rank_sort_text(true, &key)),
        );
        item.documentation = Some(format_emit_hover(entry, &emit.kebab_name));
        out.push(item);
    }
    if !present_attrs.contains("class") {
        out.push(comp_item(
            "class".to_string(),
            IntelCompletionKind::Attribute,
            "CSS class list".to_string(),
            "class=\"$1\"".to_string(),
            true,
            Some(rank_sort_text(false, "class")),
        ));
    }
    out.push(comp_item(
        "class.".to_string(),
        IntelCompletionKind::Keyword,
        "Conditional CSS class toggle".to_string(),
        "class.${1:is-active}={${2:active}}".to_string(),
        true,
        Some(rank_sort_text(false, "class.")),
    ));
    out.push(comp_item(
        "d:prop.".to_string(),
        IntelCompletionKind::Attribute,
        "Design-time prop preview override".to_string(),
        "d:prop.${1:variant}=\"$2\"".to_string(),
        true,
        Some(rank_sort_text(false, "d:prop.")),
    ));
}

/// Emits static quoted-string value completions (`variant="|"`, `icon="|"`, `d:prop.mode="|"`).
pub(super) fn push_static_prop_value_completions(
    contract: &ComponentContract,
    prop_kebab: &str,
    out: &mut Vec<IntelCompletion>,
) {
    let Some(prop) = contract.props.iter().find(|p| p.kebab_name == prop_kebab) else {
        return;
    };
    match &prop.value_kind {
        PropValueKind::StringUnion { literals, .. } => {
            for lit in literals {
                out.push(comp_item(
                    lit.clone(),
                    IntelCompletionKind::Keyword,
                    format!("{} variant", prop.kebab_name),
                    lit.clone(),
                    false,
                    Some(rank_sort_text(true, lit)),
                ));
            }
        }
        PropValueKind::IconName => {
            for &name in builtin_icon_names() {
                out.push(comp_item(
                    name.to_string(),
                    IntelCompletionKind::Keyword,
                    "Built-in icon".to_string(),
                    name.to_string(),
                    false,
                    Some(rank_sort_text(true, name)),
                ));
            }
        }
        PropValueKind::Bool => {
            for lit in ["true", "false"] {
                out.push(comp_item(
                    lit.to_string(),
                    IntelCompletionKind::Keyword,
                    "bool literal".to_string(),
                    lit.to_string(),
                    false,
                    Some(rank_sort_text(true, lit)),
                ));
            }
        }
        PropValueKind::String | PropValueKind::Number | PropValueKind::Other => {}
    }
}

/// Emits `d:prop.<name>` attribute-name completions from a component contract.
pub(super) fn push_design_prop_names(contract: &ComponentContract, out: &mut Vec<IntelCompletion>) {
    for prop in &contract.props {
        out.push(comp_item(
            format!("d:prop.{}", prop.kebab_name),
            IntelCompletionKind::Attribute,
            format!("Design-time seed ({})", prop.rust_type),
            format!("d:prop.{}=\"$1\"", prop.kebab_name),
            true,
            Some(rank_sort_text(true, &prop.kebab_name)),
        ));
    }
}

/// Emits literal suggestions matching an expected braced expression prop type (`disabled={|}`).
pub(super) fn push_expected_expr_literals(
    expected: &PropValueKind,
    out: &mut Vec<IntelCompletion>,
) {
    match expected {
        PropValueKind::Bool => {
            for lit in ["true", "false"] {
                out.push(comp_item(
                    lit.to_string(),
                    IntelCompletionKind::Keyword,
                    "bool literal".to_string(),
                    lit.to_string(),
                    false,
                    Some(format!("00_{lit}")),
                ));
            }
        }
        PropValueKind::StringUnion { literals, .. } => {
            for lit in literals {
                let q = format!("\"{lit}\"");
                out.push(comp_item(
                    q.clone(),
                    IntelCompletionKind::Keyword,
                    "variant literal".to_string(),
                    q,
                    false,
                    Some(format!("00_{lit}")),
                ));
            }
        }
        _ => {}
    }
}

/// Inputs for checking custom component props, variant unions, and sibling imports.
pub(super) struct PropCheckCtx<'a> {
    pub(super) parent_meta: &'a SiblingRsMeta,
    pub(super) tag_span: IntelSpan,
    pub(super) tag_slice: &'a str,
    pub(super) lines: &'a LineIndex<'a>,
}

/// Checks static & dynamic custom component props, variant typos, and missing sibling `.rs` imports.
pub(super) fn check_component_props_and_imports(
    comp: &ComponentIr,
    child: &ComponentCatalogEntry,
    ctx: &PropCheckCtx<'_>,
    out: &mut Vec<IntelDiagnostic>,
) {
    let (parent_meta, tag_span, tag_slice, lines) =
        (ctx.parent_meta, ctx.tag_span, ctx.tag_slice, ctx.lines);
    if !parent_meta.use_imports.is_empty()
        && !parent_meta.use_imports.contains_key("*")
        && !parent_meta
            .use_imports
            .contains_key(&child.contract.struct_name)
        && let Some(imp) = &child.contract.rust_import
    {
        out.push(IntelDiagnostic {
            span: tag_span,
            severity: IntelSeverity::Warning,
            code: "missing-component-import".to_string(),
            message: format!(
                "component `<{}>` (`{}`) is not imported in sibling `.rs`; add `use {imp};`",
                comp.kebab_tag, child.contract.struct_name
            ),
            suggestion: Some(format!("use {imp};")),
            replacement_span: None,
        });
    }
    let valid_kebab: Vec<&str> = child
        .contract
        .props
        .iter()
        .map(|p| p.kebab_name.as_str())
        .collect();
    for (prop_kebab, val) in &comp.attrs.static_attrs {
        if prop_kebab == "class" {
            continue;
        }
        let span = find_attr_span_basic(lines, comp.span.start_byte, tag_slice, prop_kebab)
            .unwrap_or(tag_span);
        let Some(prop) = child
            .contract
            .props
            .iter()
            .find(|p| kebab_field_match(prop_kebab, &p.field_name))
        else {
            push_unknown_prop_diag(comp, prop_kebab, &valid_kebab, span, out);
            continue;
        };
        if !prop.accepts_static_str {
            let valid_expr = !val.trim().is_empty() && !val.chars().any(char::is_whitespace);
            out.push(IntelDiagnostic {
                span,
                severity: IntelSeverity::Error,
                code: "static-str-non-string-prop".to_string(),
                message: format!(
                    "prop `{prop_kebab}` on `<{}>` expects `{}`, not a static quoted string",
                    comp.kebab_tag, prop.rust_type
                ),
                suggestion: valid_expr.then(|| format!("{prop_kebab}={{{}}}", val.trim())),
                replacement_span: valid_expr
                    .then(|| {
                        find_full_attr_assignment_span(
                            lines,
                            comp.span.start_byte,
                            tag_slice,
                            prop_kebab,
                        )
                    })
                    .flatten(),
            });
            continue;
        }
        if let PropValueKind::StringUnion {
            literals,
            has_empty_fallback,
        } = &prop.value_kind
            && !(*has_empty_fallback && val.is_empty())
            && !literals.iter().any(|l| l == val)
        {
            let hint = levenshtein_best(val, literals.iter().map(String::as_str), 2);
            let msg = match hint {
                Some(c) => format!(
                    "unknown `{prop_kebab}` variant `{val}` on `<{}>`; did you mean `{c}`? (expected: {})",
                    comp.kebab_tag,
                    literals.join(" | ")
                ),
                None => format!(
                    "unknown `{prop_kebab}` variant `{val}` on `<{}>` (expected: {})",
                    comp.kebab_tag,
                    literals.join(" | ")
                ),
            };
            let val_span =
                find_quoted_val_span(lines, comp.span.start_byte, tag_slice, prop_kebab, val);
            out.push(IntelDiagnostic {
                span: val_span.unwrap_or(span),
                severity: IntelSeverity::Warning,
                code: "unknown-prop-variant".to_string(),
                message: msg,
                suggestion: hint.map(str::to_string),
                replacement_span: hint.and(val_span),
            });
        }
    }
    for (prop_kebab, _) in &comp.attrs.bound_attrs {
        if prop_kebab != "class"
            && !child
                .contract
                .props
                .iter()
                .any(|p| kebab_field_match(prop_kebab, &p.field_name))
        {
            let span = find_attr_span_basic(lines, comp.span.start_byte, tag_slice, prop_kebab)
                .unwrap_or(tag_span);
            push_unknown_prop_diag(comp, prop_kebab, &valid_kebab, span, out);
        }
    }
}

fn push_unknown_prop_diag(
    comp: &ComponentIr,
    prop_kebab: &str,
    valid_kebab: &[&str],
    span: IntelSpan,
    out: &mut Vec<IntelDiagnostic>,
) {
    let hint = levenshtein_best(prop_kebab, valid_kebab.iter().copied(), 2);
    let msg = match hint {
        Some(c) => format!(
            "unknown prop `{prop_kebab}` on `<{}>`; did you mean `{c}`?",
            comp.kebab_tag
        ),
        None => format!("unknown prop `{prop_kebab}` on `<{}>`", comp.kebab_tag),
    };
    out.push(IntelDiagnostic {
        span,
        severity: IntelSeverity::Error,
        code: "unknown-prop".to_string(),
        message: msg,
        suggestion: hint.map(str::to_string),
        replacement_span: hint.map(|_| span),
    });
}

/// Emits a Hint when `d:value` is placed on non-`<input>`/`<textarea>` elements.
pub(super) fn check_design_value_attr(
    el: &ElementIr,
    tag_slice: &str,
    lines: &LineIndex<'_>,
    out: &mut Vec<IntelDiagnostic>,
) {
    if el.attrs.design.value.is_some() && !matches!(el.tag.as_str(), "input" | "textarea") {
        let span = find_attr_span_basic(lines, el.span.start_byte, tag_slice, "d:value")
            .unwrap_or_else(|| IntelSpan::from_source_span(el.span));
        out.push(IntelDiagnostic {
            span,
            severity: IntelSeverity::Hint,
            code: "design-value-non-input".to_string(),
            message: format!(
                "`d:value` on `<{}>` only seeds form inputs; use `d:text=\"...\"` or `d:prop.<name>=\"...\"` instead",
                el.tag
            ),
            suggestion: Some("d:text".to_string()),
            replacement_span: Some(span),
        });
    }
}

/// Collects attribute names already present inside an opening tag slice.
#[must_use]
pub(super) fn collect_present_attr_names(tag_slice: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let trimmed = tag_slice
        .trim_start_matches('<')
        .trim_end_matches(['>', '/']);
    let Some(rest_start) = trimmed.find(|c: char| c.is_ascii_whitespace()) else {
        return set;
    };
    let rest = trimmed.get(rest_start..).unwrap_or("");
    let bytes = rest.as_bytes();
    let mut i = 0_usize;
    while i < bytes.len() {
        while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        let name_start = i;
        while bytes
            .get(i)
            .is_some_and(|&b| !b.is_ascii_whitespace() && !matches!(b, b'=' | b'>' | b'/'))
        {
            i += 1;
        }
        if i > name_start
            && let Some(name) = rest.get(name_start..i)
        {
            set.insert(name.to_string());
        }
        while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        if bytes.get(i) == Some(&b'=') {
            i += 1;
            while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
                i += 1;
            }
            if let Some(&q @ (b'"' | b'\'')) = bytes.get(i) {
                i += 1;
                while i < bytes.len() && bytes.get(i) != Some(&q) {
                    i += 1;
                }
                i += 1;
            } else if bytes.get(i) == Some(&b'{') {
                let mut depth = 0_usize;
                let mut inner_q: Option<u8> = None;
                let mut inner_esc = false;
                while let Some(&b) = bytes.get(i) {
                    if let Some(q) = inner_q {
                        if inner_esc {
                            inner_esc = false;
                        } else if b == b'\\' {
                            inner_esc = true;
                        } else if b == q {
                            inner_q = None;
                        }
                    } else if b == b'"' || b == b'\'' {
                        inner_q = Some(b);
                    } else if b == b'{' {
                        depth += 1;
                    } else if b == b'}' {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            i += 1;
                            break;
                        }
                    }
                    i += 1;
                }
            }
        }
    }
    set
}

fn find_attr_offset_bounded(slice: &str, attr: &str) -> Option<usize> {
    let bytes = slice.as_bytes();
    let mut from = 0_usize;
    while let Some(rel) = slice.get(from..).and_then(|s| s.find(attr)) {
        let pos = from + rel;
        let end = pos + attr.len();
        let ok_l = pos == 0
            || bytes
                .get(pos - 1)
                .is_some_and(|&b| b.is_ascii_whitespace() || b == b'<');
        let ok_r = bytes
            .get(end)
            .is_none_or(|&b| b.is_ascii_whitespace() || matches!(b, b'=' | b'.' | b'>' | b'/'));
        if ok_l && ok_r {
            return Some(pos);
        }
        from = end;
    }
    None
}

fn find_attr_span_basic(
    lines: &LineIndex<'_>,
    base: usize,
    slice: &str,
    attr: &str,
) -> Option<IntelSpan> {
    let pos = find_attr_offset_bounded(slice, attr)?;
    Some(IntelSpan::from_source_span(
        lines.span(base + pos, base + pos + attr.len()),
    ))
}

fn find_full_attr_assignment_span(
    lines: &LineIndex<'_>,
    base: usize,
    slice: &str,
    attr: &str,
) -> Option<IntelSpan> {
    let rel = find_attr_offset_bounded(slice, attr)?;
    let rest = slice.get(rel..)?;
    let eq_off = rest.find('=')?;
    let after_eq = rest.get(eq_off + 1..)?;
    let q_off = after_eq.find(['"', '\''])?;
    let quote = after_eq.as_bytes().get(q_off)?;
    let close_off = after_eq.get(q_off + 1..)?.find(*quote as char)?;
    Some(IntelSpan::from_source_span(lines.span(
        base + rel,
        base + rel + eq_off + 1 + q_off + 1 + close_off + 1,
    )))
}

fn find_quoted_val_span(
    lines: &LineIndex<'_>,
    base: usize,
    slice: &str,
    attr: &str,
    val: &str,
) -> Option<IntelSpan> {
    let rel = find_attr_offset_bounded(slice, attr)?;
    let rest = slice.get(rel + attr.len()..)?;
    let q_off = rest.find(['"', '\''])?;
    let inside = rest.get(q_off + 1..)?;
    inside.starts_with(val).then(|| {
        let start = base + rel + attr.len() + q_off + 1;
        IntelSpan::from_source_span(lines.span(start, start + val.len()))
    })
}

pub(super) fn mask_comments_and_quotes(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = vec![b' '; bytes.len()];
    let mut i = 0_usize;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    while i < bytes.len() {
        if quote.is_none() && bytes.get(i..i + 4) == Some(b"<!--") {
            i += 4;
            while i < bytes.len() && bytes.get(i..i + 3) != Some(b"-->") {
                i += 1;
            }
            i = (i + 3).min(bytes.len());
            continue;
        }
        let b = bytes[i];
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
            i += 1;
            continue;
        }
        out[i] = b;
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
