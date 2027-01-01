//! Context-aware `.htmlx` completion engine and cursor scope scanner.

use super::catalog::{
    ComponentCatalogEntry, WorkspaceIntelCache, extract_inner_generic, format_component_hover,
    format_seed_literal, load_sibling_rs, utf16_pos_to_byte_offset,
};
use super::diagnostics::opening_tag_end;
use super::{IntelCompletion, IntelCompletionKind, IntelPosition};
use crate::workspace_index::{SiblingRsMeta, VirtualBufferMap};
use krui_htmlx_parser::{
    DomEventPayloadKind, design_attr_names, find_dom_event, is_valid_custom_tag,
    standard_dom_events, standard_html_tags,
};
use std::path::Path;

const COMMON_HTML_ATTRS: &[(&str, &str)] = &[
    ("class", "CSS class list"),
    ("id", "Unique element identifier"),
    ("type", "Input or button type"),
    ("placeholder", "Input placeholder text"),
    ("disabled", "Disable interactive control"),
    ("value", "Static form value"),
    ("checked", "Static checkbox state"),
    ("href", "Link destination URL"),
    ("src", "Media source URL"),
    ("alt", "Accessible image description"),
    ("name", "Form field name"),
    ("role", "ARIA semantic role"),
    ("aria-label", "ARIA accessible label"),
    ("tabindex", "Keyboard focus order"),
];

enum CursorCtx<'a> {
    TagName { prefix: &'a str },
    SlotFillTag { parent_tag: String },
    AttrName { tag: String },
    EventModifier { event_name: String },
    ClassToggleAttr,
    CssVarAttr,
    DesignClassAttr,
    ClassAttrValue,
    EventHandler { tag: String, event_name: String },
    NodeRefValue,
    BindValue { bind_prop: String },
    Expr { receiver: Option<String> },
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
    let (_, meta) = load_sibling_rs(htmlx_path, vbufs);
    let ctx = scan_cursor_context(src, cursor);
    let mut out = Vec::new();
    match ctx {
        CursorCtx::TagName { prefix } => {
            if prefix.starts_with("slot:") {
                if let Some(parent_tag) = find_enclosing_custom_tag(src, cursor)
                    && let Some(entry) = cache.resolve_component(
                        htmlx_path,
                        &parent_tag,
                        workspace_root,
                        &meta,
                        vbufs,
                    )
                {
                    push_slot_completions(&entry, &mut out);
                }
            } else {
                push_tag_completions(htmlx_path, workspace_root, vbufs, cache, &mut out);
            }
        }
        CursorCtx::SlotFillTag { parent_tag } => {
            if let Some(entry) =
                cache.resolve_component(htmlx_path, &parent_tag, workspace_root, &meta, vbufs)
            {
                push_slot_completions(&entry, &mut out);
            }
        }
        CursorCtx::AttrName { tag } => {
            let env = AttrCompleteEnv {
                htmlx_path,
                workspace_root,
                parent_meta: &meta,
                vbufs,
                cache,
            };
            push_attr_completions(&tag, env, &mut out);
        }
        CursorCtx::EventModifier { event_name } => {
            if let Some(spec) = find_dom_event(&event_name) {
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
                        "Prevent default browser action",
                        "prevent",
                    ));
                }
            }
        }
        CursorCtx::ClassToggleAttr | CursorCtx::DesignClassAttr | CursorCtx::ClassAttrValue => {
            let css = cache.css_index_for(htmlx_path, workspace_root, &meta, vbufs);
            for cls in css.classes {
                out.push(plain_item(
                    &cls,
                    IntelCompletionKind::CssClass,
                    "CSS class",
                    &cls,
                ));
            }
        }
        CursorCtx::CssVarAttr => {
            let css = cache.css_index_for(htmlx_path, workspace_root, &meta, vbufs);
            for prop in css.custom_props {
                out.push(plain_item(
                    &prop,
                    IntelCompletionKind::CssVar,
                    "CSS custom property",
                    &prop,
                ));
            }
        }
        CursorCtx::EventHandler { tag, event_name } => {
            push_handler_completions(&meta, &tag, &event_name, &mut out);
        }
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
        CursorCtx::BindValue { bind_prop } => {
            push_bind_completions(&meta, &bind_prop, &mut out);
        }
        CursorCtx::Expr { receiver } => {
            push_expr_completions(src, cursor, &meta, receiver.as_deref(), &mut out);
        }
    }
    out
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
        insert_text: "template if=\"${1:cond}\">\n  $0\n</template>".to_string(),
        is_snippet: true,
    });
    out.push(IntelCompletion {
        label: "template (each)".to_string(),
        kind: IntelCompletionKind::Snippet,
        detail: "Keyed loop block".to_string(),
        documentation: None,
        insert_text: "template each=\"${1:item} in ${2:items}\" key=\"${1:item}.${3:id}\">\n  $0\n</template>"
            .to_string(),
        is_snippet: true,
    });
    out.push(plain_item(
        "slot",
        IntelCompletionKind::Tag,
        "Component slot outlet",
        "slot",
    ));
    let catalog = cache.components_for(htmlx_path, workspace_root, vbufs);
    for entry in catalog.values() {
        out.push(IntelCompletion {
            label: entry.kebab_tag.clone(),
            kind: IntelCompletionKind::Component,
            detail: format!("Component ({} props)", entry.meta.prop_fields.len()),
            documentation: Some(format_component_hover(entry)),
            insert_text: entry.kebab_tag.clone(),
            is_snippet: false,
        });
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
        });
    }
}

struct AttrCompleteEnv<'a> {
    htmlx_path: &'a Path,
    workspace_root: &'a Path,
    parent_meta: &'a SiblingRsMeta,
    vbufs: &'a VirtualBufferMap,
    cache: &'a mut WorkspaceIntelCache,
}

fn push_attr_completions(tag: &str, env: AttrCompleteEnv<'_>, out: &mut Vec<IntelCompletion>) {
    if tag == "template" {
        push_template_attr_completions(out);
        return;
    }
    if is_valid_custom_tag(tag)
        && let Some(entry) = env.cache.resolve_component(
            env.htmlx_path,
            tag,
            env.workspace_root,
            env.parent_meta,
            env.vbufs,
        )
    {
        push_custom_component_attrs(&entry, out);
        return;
    }
    push_standard_html_attrs(out);
}

fn push_template_attr_completions(out: &mut Vec<IntelCompletion>) {
    for (lbl, detail, ins, is_snip) in [
        ("if", "Conditional branch", "if=\"${1:cond}\"", true),
        ("else-if", "Chained branch", "else-if=\"${1:cond}\"", true),
        ("else", "Fallback branch", "else", false),
        (
            "each",
            "Keyed list iteration",
            "each=\"${1:item} in ${2:items}\" key=\"${1:item}.${3:id}\"",
            true,
        ),
        (
            "key",
            "Stable item key expression",
            "key=\"${1:item.id}\"",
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
        });
    }
}

fn push_custom_component_attrs(entry: &ComponentCatalogEntry, out: &mut Vec<IntelCompletion>) {
    for prop in &entry.meta.prop_fields {
        let kebab = prop.replace('_', "-");
        let ty = entry
            .meta
            .field_types
            .get(prop)
            .map_or("Prop", String::as_str);
        out.push(IntelCompletion {
            label: format!(":{kebab}"),
            kind: IntelCompletionKind::Field,
            detail: ty.to_string(),
            documentation: None,
            insert_text: format!(":{kebab}=\"${{1:{prop}}}\""),
            is_snippet: true,
        });
    }
    for (emit, payload) in &entry.meta.symbols.emit_fields {
        let kebab = emit.replace('_', "-");
        out.push(IntelCompletion {
            label: format!("@{kebab}"),
            kind: IntelCompletionKind::Event,
            detail: format!("Emit<{payload}>"),
            documentation: None,
            insert_text: format!("@{kebab}=\"${{1:on_{emit}}}\""),
            is_snippet: true,
        });
    }
}

fn push_standard_html_attrs(out: &mut Vec<IntelCompletion>) {
    for &(name, doc) in COMMON_HTML_ATTRS {
        out.push(IntelCompletion {
            label: name.to_string(),
            kind: IntelCompletionKind::Attribute,
            detail: doc.to_string(),
            documentation: None,
            insert_text: format!("{name}=\"$1\""),
            is_snippet: true,
        });
    }
    for (lbl, detail, ins) in [
        (
            ":class.",
            "Conditional CSS class toggle",
            ":class.${1:is-active}=\"${2:active}\"",
        ),
        (
            ":style.--",
            "CSS custom property binding",
            ":style.--${1:token}=\"${2:value}\"",
        ),
        (
            "bind:value",
            "Two-way String binding",
            "bind:value=\"${1:text}\"",
        ),
        (
            "bind:checked",
            "Two-way bool checkbox binding",
            "bind:checked=\"${1:checked}\"",
        ),
        ("ref", "NodeRef handle binding", "ref=\"${1:node_ref}\""),
    ] {
        out.push(IntelCompletion {
            label: lbl.to_string(),
            kind: IntelCompletionKind::Keyword,
            detail: detail.to_string(),
            documentation: None,
            insert_text: ins.to_string(),
            is_snippet: true,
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
            insert_text: format!("@{}=\"${{1:on_{}}}\"", ev.name, ev.name),
            is_snippet: true,
        });
    }
}

fn push_handler_completions(
    meta: &SiblingRsMeta,
    tag: &str,
    event_name: &str,
    out: &mut Vec<IntelCompletion>,
) {
    let default_arg = if is_valid_custom_tag(tag) {
        Some("$value")
    } else {
        find_dom_event(event_name).and_then(|spec| match spec.payload {
            DomEventPayloadKind::None => None,
            DomEventPayloadKind::StringValue => Some("$value"),
            DomEventPayloadKind::Key
            | DomEventPayloadKind::Pointer
            | DomEventPayloadKind::Wheel => Some("$event"),
        })
    };
    for name in &meta.actions {
        let param = meta
            .symbols
            .action_params
            .get(name)
            .and_then(Option::as_deref);
        let (ins, detail) = match (param, default_arg) {
            (Some(ty), Some(arg)) => (format!("{name}({arg})"), format!("fn(&mut self, {ty})")),
            (Some(ty), None) => (format!("{name}($value)"), format!("fn(&mut self, {ty})")),
            (None, _) => (name.clone(), "fn(&mut self)".to_string()),
        };
        out.push(IntelCompletion {
            label: name.clone(),
            kind: IntelCompletionKind::Method,
            detail,
            documentation: None,
            insert_text: ins,
            is_snippet: false,
        });
    }
}

fn push_bind_completions(meta: &SiblingRsMeta, bind_prop: &str, out: &mut Vec<IntelCompletion>) {
    for (field, ty) in &meta.field_types {
        if meta.symbols.non_expr_fields.contains(field)
            || meta.prop_fields.iter().any(|p| p == field)
        {
            continue;
        }
        let matches_preferred = if bind_prop == "checked" {
            ty == "bool"
        } else {
            ty.contains("String")
        };
        let detail = if matches_preferred {
            format!("{ty} (recommended)")
        } else {
            ty.clone()
        };
        out.push(plain_item(
            field,
            IntelCompletionKind::Field,
            &detail,
            field,
        ));
    }
}

fn push_expr_completions(
    src: &str,
    cursor: usize,
    meta: &SiblingRsMeta,
    receiver: Option<&str>,
    out: &mut Vec<IntelCompletion>,
) {
    let loop_vars = active_each_bindings(src, cursor);
    if let Some(recv) = receiver {
        let raw_ty = loop_vars
            .iter()
            .find(|(v, _)| v == recv)
            .and_then(|(_, list_name)| meta.field_types.get(list_name))
            .and_then(|ty| extract_inner_generic(ty))
            .or_else(|| meta.field_types.get(recv).map(String::as_str));
        if let Some(item_ty) = raw_ty {
            let key = item_ty.trim_start_matches('&').trim();
            if let Some(fields) = meta.symbols.local_struct_fields.get(key) {
                for (f, fty) in fields {
                    out.push(plain_item(f, IntelCompletionKind::Field, fty, f));
                }
            }
        }
        return;
    }
    for (var, list_name) in &loop_vars {
        let detail = meta
            .field_types
            .get(list_name)
            .and_then(|t| extract_inner_generic(t))
            .map_or_else(|| "loop item".to_string(), |t| format!("loop item: {t}"));
        out.push(plain_item(var, IntelCompletionKind::Field, &detail, var));
    }
    for (field, ty) in &meta.field_types {
        if meta.symbols.non_expr_fields.contains(field) {
            continue;
        }
        let default_note = meta
            .scalar_defaults
            .get(field)
            .map(|d| format!(" = {}", format_seed_literal(d)))
            .unwrap_or_default();
        out.push(plain_item(
            field,
            IntelCompletionKind::Field,
            &format!("{ty}{default_note}"),
            field,
        ));
    }
}

fn scan_cursor_context(src: &str, cursor: usize) -> CursorCtx<'_> {
    let before = src.get(..cursor).unwrap_or("");
    if let Some(open_interp) = before.rfind("{{") {
        let after = before.get(open_interp + 2..).unwrap_or("");
        if !after.contains("}}") {
            return CursorCtx::Expr {
                receiver: trailing_member_receiver(after),
            };
        }
    }
    let Some(lt) = before.rfind('<') else {
        return CursorCtx::Expr { receiver: None };
    };
    let in_tag = before.get(lt + 1..).unwrap_or("");
    if in_tag.contains('>') {
        return CursorCtx::Expr { receiver: None };
    }
    if in_tag.chars().all(|c| !c.is_ascii_whitespace()) {
        if in_tag.is_empty()
            && let Some(parent_tag) = find_enclosing_custom_tag(src, lt)
        {
            return CursorCtx::SlotFillTag { parent_tag };
        }
        return CursorCtx::TagName { prefix: in_tag };
    }
    let tag_len = in_tag
        .bytes()
        .take_while(|b| !b.is_ascii_whitespace())
        .count();
    let tag = in_tag.get(..tag_len).unwrap_or("").to_string();
    if let Some(ctx) = scan_attr_value_context(in_tag, &tag) {
        return ctx;
    }
    let tail_token = in_tag
        .rsplit(|c: char| c.is_ascii_whitespace())
        .next()
        .unwrap_or("");
    if let Some(rest) = tail_token.strip_prefix('@')
        && let Some((ev, _)) = rest.split_once('.')
    {
        return CursorCtx::EventModifier {
            event_name: ev.to_string(),
        };
    }
    if tail_token.starts_with(":class.") {
        return CursorCtx::ClassToggleAttr;
    }
    if tail_token.starts_with(":style.--") {
        return CursorCtx::CssVarAttr;
    }
    if tail_token.starts_with("d:class.") {
        return CursorCtx::DesignClassAttr;
    }
    CursorCtx::AttrName { tag }
}

fn scan_attr_value_context<'a>(in_tag: &'a str, tag: &str) -> Option<CursorCtx<'a>> {
    let quote_count = in_tag.bytes().filter(|&b| b == b'"').count();
    if quote_count % 2 == 0 {
        return None;
    }
    let q_idx = in_tag.rfind('"')?;
    let val_prefix = in_tag.get(q_idx + 1..).unwrap_or("");
    let before_q = in_tag.get(..q_idx)?.trim_end().strip_suffix('=')?;
    let attr = before_q
        .rsplit(|c: char| c.is_ascii_whitespace())
        .next()?
        .trim();
    if attr == "class" {
        return Some(CursorCtx::ClassAttrValue);
    }
    if attr == "ref" {
        return Some(CursorCtx::NodeRefValue);
    }
    if let Some(bind_prop) = attr.strip_prefix("bind:") {
        return Some(CursorCtx::BindValue {
            bind_prop: bind_prop.to_string(),
        });
    }
    if let Some(ev_raw) = attr.strip_prefix('@') {
        let ev_name = ev_raw.split('.').next().unwrap_or("").to_string();
        return Some(CursorCtx::EventHandler {
            tag: tag.to_string(),
            event_name: ev_name,
        });
    }
    if attr.starts_with(':') || matches!(attr, "if" | "else-if" | "key" | "each") {
        return Some(CursorCtx::Expr {
            receiver: trailing_member_receiver(val_prefix),
        });
    }
    None
}

fn trailing_member_receiver(expr_tail: &str) -> Option<String> {
    let trimmed = expr_tail.trim_end();
    let before_dot = trimmed.strip_suffix('.')?;
    let name_len = before_dot
        .bytes()
        .rev()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    let ident = before_dot.get(before_dot.len() - name_len..)?;
    (!ident.is_empty()).then(|| ident.to_string())
}

fn active_each_bindings(src: &str, cursor: usize) -> Vec<(String, String)> {
    let before = src.get(..cursor).unwrap_or("");
    let mut stack: Vec<Option<(String, String)>> = Vec::new();
    let mut i = 0_usize;
    while let Some(rel) = before.get(i..).and_then(|s| s.find("<template")) {
        let open_start = i + rel;
        let close_start = before.get(i..).and_then(|s| s.find("</template>"));
        if let Some(c_rel) = close_start
            && i + c_rel < open_start
        {
            stack.pop();
            i += c_rel + "</template>".len();
            continue;
        }
        let end = opening_tag_end(before, open_start);
        let tag_str = before.get(open_start..end).unwrap_or("");
        let binding = tag_str
            .split_once("each=\"")
            .and_then(|(_, r)| r.split_once('"'))
            .and_then(|(v, _)| v.split_once(" in "))
            .map(|(item, list)| (item.trim().to_string(), list.trim().to_string()));
        stack.push(binding);
        i = end;
    }
    while let Some(c_rel) = before.get(i..).and_then(|s| s.find("</template>")) {
        stack.pop();
        i += c_rel + "</template>".len();
    }
    stack.into_iter().flatten().collect()
}

fn find_enclosing_custom_tag(src: &str, before_pos: usize) -> Option<String> {
    let before = src.get(..before_pos)?;
    let mut stack: Vec<String> = Vec::new();
    let mut i = 0_usize;
    while let Some(rel) = before.get(i..).and_then(|s| s.find('<')) {
        let pos = i + rel;
        let end = opening_tag_end(before, pos);
        let raw = before.get(pos + 1..end.saturating_sub(1)).unwrap_or("");
        if let Some(closing) = raw.strip_prefix('/') {
            let name = closing.trim();
            if stack.last().is_some_and(|t| t == name) {
                stack.pop();
            }
        } else if !raw.starts_with('!') && !raw.ends_with('/') {
            let name_len = raw
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b':')
                .count();
            let name = raw.get(..name_len).unwrap_or("");
            if is_valid_custom_tag(name) {
                stack.push(name.to_string());
            }
        }
        i = end.max(pos + 1);
    }
    stack.pop()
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
    }
}
