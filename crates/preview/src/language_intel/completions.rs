//! Context-aware single-brace `.htmlx` completion engine and brace-aware cursor scanner.

use super::catalog::{
    ComponentCatalogEntry, WorkspaceIntelCache, active_each_bindings, extract_inner_generic,
    find_enclosing_custom_tag, format_seed_literal, load_sibling_rs, utf16_pos_to_byte_offset,
};
use super::component_assist::{
    ChainLookupCtx, collect_present_attr_names, field_matches_prop_kind, parse_member_chain,
    push_component_tag_completions, push_design_prop_names, push_expected_expr_literals,
    push_remaining_component_attrs, push_static_prop_value_completions, rank_sort_text,
    resolve_chain_fields,
};
use super::{IntelCompletion, IntelCompletionKind, IntelPosition};
use crate::component_contract::PropValueKind;
use crate::workspace_index::{SiblingRsMeta, VirtualBufferMap};
use krui_htmlx_parser::{
    design_attr_names, find_dom_event, is_valid_custom_tag, standard_dom_events, standard_html_tags,
};
use std::path::Path;

const COMMON_HTML_ATTRS: &[(&str, &str)] = &[
    ("class", "CSS class list"),
    ("id", "Unique element identifier"),
    ("type", "Input or button type"),
    ("placeholder", "Input placeholder text"),
    ("disabled", "Disable interactive control"),
    (
        "value",
        "Form value (static string or auto two-way {field})",
    ),
    ("checked", "Checkbox state (auto two-way {flag})"),
    ("href", "Link destination URL"),
    ("src", "Media source URL"),
    ("alt", "Accessible image description"),
    ("name", "Form field name"),
    ("role", "ARIA semantic role"),
    ("aria-label", "ARIA accessible label"),
    ("tabindex", "Keyboard focus order"),
];

enum CursorCtx {
    TagName {
        prefix: String,
    },
    SlotFillTag {
        parent_tag: String,
    },
    AttrName {
        tag: String,
        tag_slice: String,
    },
    DesignPropAttrName {
        tag: String,
    },
    EventModifier {
        event_name: String,
    },
    ClassToggleAttr,
    CssVarAttr,
    DesignClassAttr,
    ClassAttrValue,
    StaticPropValue {
        tag: String,
        prop: String,
    },
    DesignPropValue {
        tag: String,
        prop: String,
    },
    EventHandler,
    NodeRefValue,
    Expr {
        tag: Option<String>,
        attr: Option<String>,
        tail: String,
    },
}

/// Computes context-aware `.htmlx` completions at a 0-based UTF-16 LSP cursor position.
pub(super) fn complete_at_inner(
    htmlx_path: &Path,
    src: &str,
    pos: IntelPosition,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
    cache: &mut WorkspaceIntelCache,
) -> Vec<IntelCompletion> {
    let cursor = utf16_pos_to_byte_offset(src, pos.line, pos.col_utf16);
    let (rs_path, meta) = load_sibling_rs(htmlx_path, vbufs);
    let doc = DocIntelCtx {
        htmlx_path,
        workspace_root,
        meta: &meta,
        vbufs,
    };
    let mut out = Vec::new();
    match scan_cursor_context(src, cursor) {
        CursorCtx::TagName { prefix } => {
            complete_tag_name(&prefix, src, cursor, &doc, cache, &mut out)
        }
        CursorCtx::SlotFillTag { parent_tag } => {
            if let Some(entry) =
                cache.resolve_component(htmlx_path, &parent_tag, workspace_root, &meta, vbufs)
            {
                push_slot_completions(&entry, &mut out);
            }
        }
        CursorCtx::AttrName { tag, tag_slice } => {
            complete_attr_name(&tag, &tag_slice, &doc, cache, &mut out)
        }
        CursorCtx::DesignPropAttrName { tag } => complete_contract_for(&tag, &doc, cache, |c| {
            push_design_prop_names(c, &mut out);
        }),
        CursorCtx::StaticPropValue { tag, prop } | CursorCtx::DesignPropValue { tag, prop } => {
            complete_contract_for(&tag, &doc, cache, |c| {
                push_static_prop_value_completions(c, &prop, &mut out);
            });
        }
        CursorCtx::EventModifier { event_name } => complete_event_modifier(&event_name, &mut out),
        CursorCtx::ClassToggleAttr | CursorCtx::DesignClassAttr | CursorCtx::ClassAttrValue => {
            for cls in cache
                .css_index_for(htmlx_path, workspace_root, &meta, vbufs)
                .classes
            {
                out.push(plain_item(
                    &cls,
                    IntelCompletionKind::CssClass,
                    "CSS class",
                    &cls,
                ));
            }
        }
        CursorCtx::CssVarAttr => {
            for prop in cache
                .css_index_for(htmlx_path, workspace_root, &meta, vbufs)
                .custom_props
            {
                out.push(plain_item(
                    &prop,
                    IntelCompletionKind::CssVar,
                    "CSS custom property",
                    &prop,
                ));
            }
        }
        CursorCtx::EventHandler => push_handler_completions(&meta, &mut out),
        CursorCtx::NodeRefValue => {
            for field in &meta.symbols.node_ref_fields {
                out.push(plain_item(
                    field,
                    IntelCompletionKind::Field,
                    "NodeRef",
                    field,
                ));
            }
        }
        CursorCtx::Expr { tag, attr, tail } => {
            let expected = resolve_expected_prop_kind(tag.as_deref(), attr.as_deref(), &doc, cache);
            let mut env = ExprCompleteEnv {
                src,
                cursor,
                current_rs_path: rs_path.as_deref(),
                meta: &meta,
                workspace_root,
                vbufs,
                struct_cache: &mut cache.struct_fields_cache,
                tail: &tail,
                expected: expected.as_ref(),
            };
            push_expr_completions(&mut env, &mut out);
        }
    }
    out
}

fn complete_tag_name(
    prefix: &str,
    src: &str,
    cursor: usize,
    doc: &DocIntelCtx<'_>,
    cache: &mut WorkspaceIntelCache,
    out: &mut Vec<IntelCompletion>,
) {
    if prefix.starts_with("slot:") {
        if let Some(pt) = find_enclosing_custom_tag(src, cursor)
            && let Some(entry) = cache.resolve_component(
                doc.htmlx_path,
                &pt,
                doc.workspace_root,
                doc.meta,
                doc.vbufs,
            )
        {
            push_slot_completions(&entry, out);
        }
    } else {
        push_tag_completions(doc.htmlx_path, doc.workspace_root, doc.vbufs, cache, out);
    }
}

fn complete_attr_name(
    tag: &str,
    tag_slice: &str,
    doc: &DocIntelCtx<'_>,
    cache: &mut WorkspaceIntelCache,
    out: &mut Vec<IntelCompletion>,
) {
    let present = collect_present_attr_names(tag_slice);
    if tag == "template" {
        push_template_attr_completions(out);
    } else if is_valid_custom_tag(tag)
        && let Some(entry) =
            cache.resolve_component(doc.htmlx_path, tag, doc.workspace_root, doc.meta, doc.vbufs)
    {
        push_remaining_component_attrs(&entry, &present, out);
    } else {
        push_standard_html_attrs(out);
    }
}

fn complete_contract_for(
    tag: &str,
    doc: &DocIntelCtx<'_>,
    cache: &mut WorkspaceIntelCache,
    f: impl FnOnce(&crate::component_contract::ComponentContract),
) {
    let target = is_valid_custom_tag(tag)
        .then(|| tag.to_string())
        .or_else(|| doc.meta.scope_tag.clone());
    if let Some(t) = target
        && let Some(entry) =
            cache.resolve_component(doc.htmlx_path, &t, doc.workspace_root, doc.meta, doc.vbufs)
    {
        f(&entry.contract);
    }
}

fn complete_event_modifier(event_name: &str, out: &mut Vec<IntelCompletion>) {
    if let Some(spec) = find_dom_event(event_name) {
        if spec.allows_stop {
            out.push(plain_item(
                "stop",
                IntelCompletionKind::Keyword,
                "Stop event propagation",
                "stop",
            ));
        }
        if spec.allows_prevent {
            out.push(plain_item(
                "prevent",
                IntelCompletionKind::Keyword,
                "Prevent default action",
                "prevent",
            ));
        }
    }
}

struct DocIntelCtx<'a> {
    htmlx_path: &'a Path,
    workspace_root: &'a Path,
    meta: &'a SiblingRsMeta,
    vbufs: &'a VirtualBufferMap,
}

fn resolve_expected_prop_kind(
    tag: Option<&str>,
    attr: Option<&str>,
    doc: &DocIntelCtx<'_>,
    cache: &mut WorkspaceIntelCache,
) -> Option<PropValueKind> {
    let attr_name = attr?;
    if matches!(attr_name, "disabled" | "checked" | "if" | "else-if") {
        return Some(PropValueKind::Bool);
    }
    if attr_name == "value" && tag.is_some_and(|t| matches!(t, "input" | "textarea" | "select")) {
        return Some(PropValueKind::String);
    }
    let tag_name = tag?;
    if !is_valid_custom_tag(tag_name) {
        return None;
    }
    let entry = cache.resolve_component(
        doc.htmlx_path,
        tag_name,
        doc.workspace_root,
        doc.meta,
        doc.vbufs,
    )?;
    entry
        .contract
        .props
        .iter()
        .find(|p| p.kebab_name == attr_name)
        .map(|p| p.value_kind.clone())
}

fn push_tag_completions(
    htmlx_path: &Path,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
    cache: &mut WorkspaceIntelCache,
    out: &mut Vec<IntelCompletion>,
) {
    out.push(IntelCompletion {
        label: "template (if)".to_string(),
        kind: IntelCompletionKind::Snippet,
        detail: "Conditional block".to_string(),
        documentation: None,
        insert_text: "template if={${1:cond}}>\n  $0\n</template>".to_string(),
        is_snippet: true,
        sort_text: Some("0_template_if".to_string()),
    });
    out.push(IntelCompletion {
        label: "template (each)".to_string(),
        kind: IntelCompletionKind::Snippet,
        detail: "Keyed loop block".to_string(),
        documentation: None,
        insert_text:
            "template each={${1:item} in ${2:items}} key={${1:item}.${3:id}}>\n  $0\n</template>"
                .to_string(),
        is_snippet: true,
        sort_text: Some("0_template_each".to_string()),
    });
    out.push(plain_item(
        "slot",
        IntelCompletionKind::Tag,
        "Component slot outlet",
        "slot",
    ));
    let entries: Vec<ComponentCatalogEntry> = cache
        .components_for(htmlx_path, workspace_root, vbufs)
        .values()
        .cloned()
        .collect();
    for entry in &entries {
        let hover = super::catalog::format_component_hover(entry);
        push_component_tag_completions(entry, hover, out);
    }
    for tag in standard_html_tags() {
        if *tag != "template" && *tag != "slot" {
            out.push(plain_item(
                tag,
                IntelCompletionKind::Tag,
                "HTML5 element",
                tag,
            ));
        }
    }
}

fn push_slot_completions(entry: &ComponentCatalogEntry, out: &mut Vec<IntelCompletion>) {
    for name in entry.declared_slots.iter().filter_map(|s| s.as_deref()) {
        out.push(IntelCompletion {
            label: format!("slot:{name}"),
            kind: IntelCompletionKind::Tag,
            detail: format!("Named slot on `<{}>`", entry.kebab_tag),
            documentation: None,
            insert_text: format!("slot:{name}>$0</slot:{name}>"),
            is_snippet: true,
            sort_text: Some(rank_sort_text(true, name)),
        });
    }
}

fn push_template_attr_completions(out: &mut Vec<IntelCompletion>) {
    for (lbl, detail, ins, is_snip) in [
        ("if", "Conditional branch", "if={${1:cond}}", true),
        ("else-if", "Chained branch", "else-if={${1:cond}}", true),
        ("else", "Fallback branch", "else", false),
        (
            "each",
            "Keyed list iteration",
            "each={${1:item} in ${2:items}} key={${1:item}.${3:id}}",
            true,
        ),
        (
            "key",
            "Stable item key expression",
            "key={${1:item.id}}",
            true,
        ),
        (
            "d:if",
            "Design-time condition override",
            "d:if=\"${1|true,false|}\"",
            true,
        ),
        (
            "d:count",
            "Design-time repeat count",
            "d:count=\"${1:3}\"",
            true,
        ),
    ] {
        out.push(IntelCompletion {
            label: lbl.to_string(),
            kind: IntelCompletionKind::Attribute,
            detail: detail.to_string(),
            documentation: None,
            insert_text: ins.to_string(),
            is_snippet: is_snip,
            sort_text: Some(rank_sort_text(true, lbl)),
        });
    }
}

fn push_standard_html_attrs(out: &mut Vec<IntelCompletion>) {
    for &(name, doc) in COMMON_HTML_ATTRS {
        let ins = if name == "disabled" {
            "disabled={${1:true}}".to_string()
        } else if name == "checked" {
            "checked={${1:agreed}}".to_string()
        } else {
            format!("{name}=\"$1\"")
        };
        out.push(IntelCompletion {
            label: name.to_string(),
            kind: IntelCompletionKind::Attribute,
            detail: doc.to_string(),
            documentation: None,
            insert_text: ins,
            is_snippet: true,
            sort_text: None,
        });
    }
    for (lbl, detail, ins) in [
        (
            "class.",
            "Conditional CSS class toggle",
            "class.${1:is-active}={${2:active}}",
        ),
        (
            "style.--",
            "CSS custom property binding",
            "style.--${1:token}={${2:value}}",
        ),
        ("ref", "NodeRef handle binding", "ref={${1:node_ref}}"),
        (
            "d:prop.",
            "Design-time prop preview override",
            "d:prop.${1:variant}=\"$2\"",
        ),
    ] {
        out.push(IntelCompletion {
            label: lbl.to_string(),
            kind: IntelCompletionKind::Keyword,
            detail: detail.to_string(),
            documentation: None,
            insert_text: ins.to_string(),
            is_snippet: true,
            sort_text: None,
        });
    }
    for d in design_attr_names() {
        out.push(plain_item(
            d,
            IntelCompletionKind::Attribute,
            "Design-time preview attribute",
            d,
        ));
    }
    for ev in standard_dom_events() {
        out.push(IntelCompletion {
            label: format!("@{}", ev.name),
            kind: IntelCompletionKind::Event,
            detail: ev.summary.to_string(),
            documentation: None,
            insert_text: format!("@{}={{${{1:on_{}}}}}", ev.name, ev.name),
            is_snippet: true,
            sort_text: None,
        });
    }
}

fn push_handler_completions(meta: &SiblingRsMeta, out: &mut Vec<IntelCompletion>) {
    for name in &meta.actions {
        let param = meta
            .symbols
            .action_params
            .get(name)
            .and_then(Option::as_deref);
        let detail = param.map_or_else(
            || "fn(&mut self)".to_string(),
            |ty| format!("fn(&mut self, {ty})"),
        );
        out.push(IntelCompletion {
            label: name.clone(),
            kind: IntelCompletionKind::Method,
            detail,
            documentation: None,
            insert_text: name.clone(),
            is_snippet: false,
            sort_text: Some(rank_sort_text(true, name)),
        });
    }
}

struct ExprCompleteEnv<'a> {
    src: &'a str,
    cursor: usize,
    current_rs_path: Option<&'a Path>,
    meta: &'a SiblingRsMeta,
    workspace_root: &'a Path,
    vbufs: &'a VirtualBufferMap,
    struct_cache: &'a mut std::collections::BTreeMap<String, Vec<(String, String)>>,
    tail: &'a str,
    expected: Option<&'a PropValueKind>,
}

fn push_expr_completions(env: &mut ExprCompleteEnv<'_>, out: &mut Vec<IntelCompletion>) {
    let loop_vars = active_each_bindings(env.src, env.cursor);
    if let Some((chain, partial)) = parse_member_chain(env.tail) {
        let mut lctx = ChainLookupCtx {
            loop_vars: &loop_vars,
            current_rs_path: env.current_rs_path,
            meta: env.meta,
            workspace_root: env.workspace_root,
            vbufs: env.vbufs,
            struct_cache: env.struct_cache,
        };
        if let Some(fields) = resolve_chain_fields(&chain, &mut lctx) {
            for (f, fty) in fields {
                if !partial.is_empty() && !f.starts_with(&partial) {
                    continue;
                }
                let matches = env
                    .expected
                    .is_some_and(|e| field_matches_prop_kind(&fty, e));
                out.push(IntelCompletion {
                    label: f.clone(),
                    kind: IntelCompletionKind::Field,
                    detail: fty,
                    documentation: None,
                    insert_text: f.clone(),
                    is_snippet: false,
                    sort_text: Some(rank_sort_text(matches, &f)),
                });
            }
        }
        return;
    }
    if let Some(exp) = env.expected {
        push_expected_expr_literals(exp, out);
    }
    for (var, list_name) in &loop_vars {
        let detail = env
            .meta
            .field_types
            .get(list_name)
            .and_then(|t| extract_inner_generic(t))
            .map_or_else(|| "loop item".to_string(), |t| format!("loop item: {t}"));
        out.push(plain_item(var, IntelCompletionKind::Field, &detail, var));
    }
    for (field, ty) in &env.meta.field_types {
        if env.meta.symbols.non_expr_fields.contains(field) {
            continue;
        }
        let default_note = env
            .meta
            .scalar_defaults
            .get(field)
            .map(|d| format!(" = {}", format_seed_literal(d)))
            .unwrap_or_default();
        let matches = env.expected.is_some_and(|e| field_matches_prop_kind(ty, e));
        out.push(IntelCompletion {
            label: field.clone(),
            kind: IntelCompletionKind::Field,
            detail: format!("{ty}{default_note}"),
            documentation: None,
            insert_text: field.clone(),
            is_snippet: false,
            sort_text: Some(rank_sort_text(matches, field)),
        });
    }
}

fn scan_cursor_context(src: &str, cursor: usize) -> CursorCtx {
    let before = src.get(..cursor).unwrap_or("");
    let bytes = before.as_bytes();
    let mut tag_start: Option<usize> = None;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut quote_start = 0_usize;
    let mut brace_starts: Vec<usize> = Vec::new();
    let mut i = 0_usize;
    while i < bytes.len() {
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
        match b {
            b'<' if brace_starts.is_empty() => {
                tag_start = Some(i);
            }
            b'>' if brace_starts.is_empty() => {
                tag_start = None;
            }
            b'"' | b'\'' if tag_start.is_some() || !brace_starts.is_empty() => {
                quote = Some(b);
                quote_start = i;
            }
            b'{' => {
                brace_starts.push(i);
            }
            b'}' => {
                brace_starts.pop();
            }
            _ => {}
        }
        i += 1;
    }

    if let Some(lt) = tag_start {
        return classify_in_tag_ctx(src, before, lt, quote, quote_start, &brace_starts);
    }

    if let Some(&b_start) = brace_starts.last() {
        let tail = before.get(b_start + 1..).unwrap_or("").to_string();
        return CursorCtx::Expr {
            tag: None,
            attr: None,
            tail,
        };
    }
    CursorCtx::Expr {
        tag: None,
        attr: None,
        tail: String::new(),
    }
}

fn classify_in_tag_ctx(
    src: &str,
    before: &str,
    lt: usize,
    quote: Option<u8>,
    quote_start: usize,
    brace_starts: &[usize],
) -> CursorCtx {
    let in_tag = before.get(lt + 1..).unwrap_or("");
    let tag_len = in_tag
        .bytes()
        .take_while(|b| !b.is_ascii_whitespace())
        .count();
    let tag = in_tag.get(..tag_len).unwrap_or("").to_string();
    if let Some(&b_start) = brace_starts.first() {
        let tail = before.get(b_start + 1..).unwrap_or("").to_string();
        let attr_raw = before
            .get(lt + 1..b_start)
            .unwrap_or("")
            .trim_end()
            .strip_suffix('=')
            .unwrap_or("");
        let attr = attr_raw
            .rsplit(|c: char| c.is_ascii_whitespace())
            .next()
            .unwrap_or("");
        if attr.starts_with('@') {
            return CursorCtx::EventHandler;
        }
        if attr == "ref" {
            return CursorCtx::NodeRefValue;
        }
        return CursorCtx::Expr {
            tag: Some(tag),
            attr: Some(attr.to_string()),
            tail,
        };
    }
    if quote.is_some() {
        let before_q = before
            .get(lt + 1..quote_start)
            .unwrap_or("")
            .trim_end()
            .strip_suffix('=')
            .unwrap_or("");
        let attr = before_q
            .rsplit(|c: char| c.is_ascii_whitespace())
            .next()
            .unwrap_or("");
        if attr == "class" {
            return CursorCtx::ClassAttrValue;
        }
        if let Some(prop) = attr.strip_prefix("d:prop.") {
            return CursorCtx::DesignPropValue {
                tag,
                prop: prop.to_string(),
            };
        }
        if is_valid_custom_tag(&tag) && !attr.is_empty() {
            return CursorCtx::StaticPropValue {
                tag,
                prop: attr.to_string(),
            };
        }
    }
    if in_tag.chars().all(|c| !c.is_ascii_whitespace()) {
        if in_tag.is_empty()
            && let Some(parent_tag) = find_enclosing_custom_tag(src, lt)
        {
            return CursorCtx::SlotFillTag { parent_tag };
        }
        return CursorCtx::TagName {
            prefix: in_tag.to_string(),
        };
    }
    let tail_tok = in_tag
        .rsplit(|c: char| c.is_ascii_whitespace())
        .next()
        .unwrap_or("");
    if let Some(rest) = tail_tok.strip_prefix('@')
        && let Some((ev, _)) = rest.split_once('.')
    {
        return CursorCtx::EventModifier {
            event_name: ev.to_string(),
        };
    }
    if tail_tok.starts_with("class.") {
        return CursorCtx::ClassToggleAttr;
    }
    if tail_tok.starts_with("style.--") {
        return CursorCtx::CssVarAttr;
    }
    if tail_tok.starts_with("d:class.") {
        return CursorCtx::DesignClassAttr;
    }
    if tail_tok.starts_with("d:prop.") {
        return CursorCtx::DesignPropAttrName { tag };
    }
    CursorCtx::AttrName {
        tag,
        tag_slice: format!("<{in_tag}>"),
    }
}

fn plain_item(
    label: &str,
    kind: IntelCompletionKind,
    detail: &str,
    insert_text: &str,
) -> IntelCompletion {
    IntelCompletion {
        label: label.to_string(),
        kind,
        detail: detail.to_string(),
        documentation: None,
        insert_text: insert_text.to_string(),
        is_snippet: false,
        sort_text: None,
    }
}
