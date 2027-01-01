//! Multi-diagnostic `.htmlx` syntax, semantic, component contract, and CSS class/`--var` checker.

use super::catalog::{
    ComponentCatalogEntry, CssSymbolIndex, WorkspaceIntelCache, kebab_field_match,
    levenshtein_best, load_sibling_rs,
};
use super::{IntelDiagnostic, IntelSeverity, IntelSpan};
use crate::workspace_index::{ComponentKindMeta, SiblingRsMeta, VirtualBufferMap};
use krui_htmlx_parser::{
    ComponentIr, DomEventPayloadKind, ElementIr, EventArg, EventBinding, FieldValidator,
    HtmlxError, LineIndex, SourceSpan, TemplateNode, find_dom_event, parse_htmlx_standalone,
    parse_htmlx_with_validator, pascal_to_kebab,
};
use std::path::Path;

struct SiblingRsFieldValidator<'a> {
    meta: &'a SiblingRsMeta,
}

impl FieldValidator for SiblingRsFieldValidator<'_> {
    fn validate_expr_root(&self, root: &str) -> Result<(), String> {
        if let Some(ty) = self.meta.field_types.get(root) {
            if self.meta.symbols.non_expr_fields.contains(root) {
                return Err(format!(
                    "field `{root}` ({ty}) cannot be read in `.htmlx` expressions"
                ));
            }
            return Ok(());
        }
        let candidates = self
            .meta
            .field_types
            .keys()
            .filter(|k| !self.meta.symbols.non_expr_fields.contains(*k))
            .map(String::as_str);
        if let Some(hint) = levenshtein_best(root, candidates, 2) {
            return Err(format!(
                "unknown field or loop variable `{root}`; did you mean `{hint}`?"
            ));
        }
        Err(format!("unknown field or loop variable `{root}`"))
    }

    fn validate_node_ref(&self, name: &str) -> Result<(), String> {
        if self.meta.symbols.node_ref_fields.contains(name) {
            return Ok(());
        }
        if self.meta.field_types.contains_key(name) {
            return Err(format!(
                "`ref=\"{name}\"` requires `{name}` to have type `NodeRef`"
            ));
        }
        let hint = levenshtein_best(
            name,
            self.meta.symbols.node_ref_fields.iter().map(String::as_str),
            2,
        );
        if let Some(cand) = hint {
            return Err(format!(
                "unknown `NodeRef` field `{name}`; did you mean `{cand}`?"
            ));
        }
        Err(format!("unknown `NodeRef` field `{name}`"))
    }

    fn validate_bind_root(&self, bind_prop: &str, root: &str) -> Result<(), String> {
        if !self.meta.field_types.contains_key(root) {
            let hint = levenshtein_best(
                root,
                self.meta
                    .field_types
                    .keys()
                    .filter(|k| {
                        !self.meta.symbols.non_expr_fields.contains(*k)
                            && !self.meta.prop_fields.iter().any(|p| p == *k)
                    })
                    .map(String::as_str),
                2,
            );
            return match hint {
                Some(cand) => Err(format!(
                    "unknown field `{root}` in `bind:{bind_prop}`; did you mean `{cand}`?"
                )),
                None => Err(format!("unknown field `{root}` in `bind:{bind_prop}`")),
            };
        }
        if self.meta.prop_fields.iter().any(|p| p == root) {
            return Err(format!(
                "`bind:{bind_prop}` target `{root}` cannot be a read-only `Prop<T>` field"
            ));
        }
        if self.meta.symbols.non_expr_fields.contains(root) {
            return Err(format!(
                "`bind:{bind_prop}` target `{root}` must be a mutable local state field"
            ));
        }
        Ok(())
    }
}

struct CheckCtx<'a> {
    htmlx_path: &'a Path,
    src: &'a str,
    lines: &'a LineIndex<'a>,
    workspace_root: &'a Path,
    parent_meta: &'a SiblingRsMeta,
    has_parent_rs: bool,
    vbufs: &'a VirtualBufferMap,
    css_index: &'a CssSymbolIndex,
    cache: &'a mut WorkspaceIntelCache,
    out: &'a mut Vec<IntelDiagnostic>,
}

/// Runs syntax parsing plus multi-diagnostic semantic and CSS Warning/Hint checks.
pub(super) fn analyze_document_inner(
    htmlx_path: &Path,
    src: &str,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
    cache: &mut WorkspaceIntelCache,
) -> Vec<IntelDiagnostic> {
    let lines = LineIndex::new(src);
    let (rs_path, parent_meta) = load_sibling_rs(htmlx_path, vbufs);
    let has_parent_rs = rs_path.is_some() && parent_meta.struct_name.is_some();
    let parsed = if has_parent_rs {
        let validator = SiblingRsFieldValidator { meta: &parent_meta };
        parse_htmlx_with_validator(src, &validator)
    } else {
        parse_htmlx_standalone(src)
    };
    let parsed = match parsed {
        Ok(tpl) => tpl,
        Err(err) => return vec![classify_parse_error(src, &lines, &err)],
    };
    let css_index = cache.css_index_for(htmlx_path, workspace_root, &parent_meta, vbufs);
    let mut out = Vec::new();
    let mut ctx = CheckCtx {
        htmlx_path,
        src,
        lines: &lines,
        workspace_root,
        parent_meta: &parent_meta,
        has_parent_rs,
        vbufs,
        css_index: &css_index,
        cache,
        out: &mut out,
    };
    check_element(&parsed.root, &mut ctx);
    out
}

fn check_element(el: &ElementIr, ctx: &mut CheckCtx<'_>) {
    let tag_end = opening_tag_end(ctx.src, el.span.start_byte);
    let tag_slice = ctx.src.get(el.span.start_byte..tag_end).unwrap_or("");
    for ev in &el.attrs.events {
        check_dom_event(ev, el.span, tag_slice, ctx);
        check_handler_signature(ev, el.span, tag_slice, ctx);
    }
    if ctx.css_index.has_sources {
        check_element_css(el, tag_slice, ctx);
    }
    check_children(&el.children, ctx);
}

fn check_children(nodes: &[TemplateNode], ctx: &mut CheckCtx<'_>) {
    for node in nodes {
        match node {
            TemplateNode::Element(el) => check_element(el, ctx),
            TemplateNode::Component(comp) => check_component(comp, ctx),
            TemplateNode::If {
                then_children,
                else_children,
                ..
            } => {
                check_children(then_children, ctx);
                check_children(else_children, ctx);
            }
            TemplateNode::Each { children, .. } => check_children(children, ctx),
            TemplateNode::Slot { .. } | TemplateNode::Text(..) => {}
        }
    }
}

fn check_dom_event(
    ev: &EventBinding,
    el_span: SourceSpan,
    tag_slice: &str,
    ctx: &mut CheckCtx<'_>,
) {
    let needle = format!("@{}", ev.kebab_name);
    let span = find_attr_name_span(ctx.lines, el_span.start_byte, tag_slice, &needle)
        .unwrap_or_else(|| IntelSpan::from_source_span(el_span));
    let Some(spec) = find_dom_event(&ev.kebab_name) else {
        let hint = levenshtein_best(
            &ev.kebab_name,
            krui_htmlx_parser::standard_dom_events()
                .iter()
                .map(|s| s.name),
            2,
        );
        let msg = match hint {
            Some(c) => format!(
                "unsupported DOM event `@{}`; did you mean `@{c}`?",
                ev.kebab_name
            ),
            None => format!(
                "unsupported DOM event `@{}` on standard HTML element",
                ev.kebab_name
            ),
        };
        ctx.out.push(IntelDiagnostic {
            span,
            severity: IntelSeverity::Error,
            code: "unknown-dom-event".to_string(),
            message: msg,
            suggestion: hint.map(|c| format!("@{c}")),
            replacement_span: hint.map(|_| span),
        });
        return;
    };
    if ev.stop_propagation && !spec.allows_stop {
        ctx.out.push(simple_diag(
            span,
            IntelSeverity::Error,
            "unsupported-event-modifier",
            format!("`.stop` modifier is not supported on `@{}`", ev.kebab_name),
        ));
    }
    if ev.prevent_default && !spec.allows_prevent {
        ctx.out.push(simple_diag(
            span,
            IntelSeverity::Error,
            "unsupported-event-modifier",
            format!(
                "`.prevent` modifier is not supported on `@{}`",
                ev.kebab_name
            ),
        ));
    }
    if ev.arg == EventArg::Value && spec.payload == DomEventPayloadKind::None {
        ctx.out.push(simple_diag(
            span,
            IntelSeverity::Error,
            "invalid-event-arg",
            format!(
                "DOM event `@{}` does not carry a `$value` payload",
                ev.kebab_name
            ),
        ));
    } else if ev.arg == EventArg::Event && spec.payload == DomEventPayloadKind::None {
        ctx.out.push(simple_diag(
            span,
            IntelSeverity::Warning,
            "redundant-event-arg",
            format!(
                "DOM event `@{}` does not carry an `$event` payload; omit `($event)`",
                ev.kebab_name
            ),
        ));
    }
}

fn check_handler_signature(
    ev: &EventBinding,
    el_span: SourceSpan,
    tag_slice: &str,
    ctx: &mut CheckCtx<'_>,
) {
    if !ctx.has_parent_rs {
        return;
    }
    let span = find_token_in_slice(ctx.lines, el_span.start_byte, tag_slice, &ev.handler)
        .unwrap_or_else(|| IntelSpan::from_source_span(el_span));
    if !ctx.parent_meta.actions.iter().any(|a| a == &ev.handler) {
        let hint = levenshtein_best(
            &ev.handler,
            ctx.parent_meta.actions.iter().map(String::as_str),
            2,
        );
        let msg = match hint {
            Some(c) => format!(
                "handler method `{}` not found on sibling `.rs`; did you mean `{c}`?",
                ev.handler
            ),
            None => format!(
                "handler method `{}` not found on sibling `.rs` `impl` block",
                ev.handler
            ),
        };
        ctx.out.push(IntelDiagnostic {
            span,
            severity: IntelSeverity::Error,
            code: "unknown-handler".to_string(),
            message: msg,
            suggestion: hint.map(str::to_string),
            replacement_span: hint.map(|_| span),
        });
        return;
    }
    if let Some(param_opt) = ctx.parent_meta.symbols.action_params.get(&ev.handler) {
        let expects_arg = param_opt.is_some();
        let passes_arg = ev.arg != EventArg::None;
        if expects_arg && !passes_arg {
            ctx.out.push(simple_diag(
                span,
                IntelSeverity::Warning,
                "handler-arity-mismatch",
                format!(
                    "handler `{}` expects a parameter (`{}`), but no `$value`/`$event` argument was passed",
                    ev.handler,
                    param_opt.as_deref().unwrap_or("_")
                ),
            ));
        } else if !expects_arg && passes_arg {
            ctx.out.push(simple_diag(
                span,
                IntelSeverity::Warning,
                "handler-arity-mismatch",
                format!(
                    "handler `{}` takes no event parameter, but an argument was passed",
                    ev.handler
                ),
            ));
        }
    }
}

fn check_component(comp: &ComponentIr, ctx: &mut CheckCtx<'_>) {
    let tag_end = opening_tag_end(ctx.src, comp.span.start_byte);
    let tag_slice = ctx.src.get(comp.span.start_byte..tag_end).unwrap_or("");
    let tag_span = find_tag_name_span(ctx.lines, comp.span.start_byte, &comp.kebab_tag);
    let resolved = ctx.cache.resolve_component(
        ctx.htmlx_path,
        &comp.kebab_tag,
        ctx.workspace_root,
        ctx.parent_meta,
        ctx.vbufs,
    );
    let Some(child) = resolved else {
        let catalog = ctx
            .cache
            .components_for(ctx.htmlx_path, ctx.workspace_root, ctx.vbufs);
        let hint = levenshtein_best(&comp.kebab_tag, catalog.keys().map(String::as_str), 3);
        let msg = match hint {
            Some(c) => format!(
                "unknown custom component `<{}>`; did you mean `<{c}>`?",
                comp.kebab_tag
            ),
            None => format!(
                "custom component `<{}>` could not be resolved in this crate or `krui-controls`",
                comp.kebab_tag
            ),
        };
        ctx.out.push(IntelDiagnostic {
            span: tag_span,
            severity: IntelSeverity::Warning,
            code: "unknown-custom-tag".to_string(),
            message: msg,
            suggestion: hint.map(str::to_string),
            replacement_span: hint.map(|_| tag_span),
        });
        for (_, slot_nodes) in &comp.slots {
            check_children(slot_nodes, ctx);
        }
        return;
    };

    check_component_contract(comp, &child, tag_span, tag_slice, ctx);
    for (slot_name, slot_nodes) in &comp.slots {
        if let Some(name) = slot_name
            && child.slots_parsed
            && !child.declared_slots.contains(&Some(name.clone()))
        {
            let hint = levenshtein_best(
                name,
                child.declared_slots.iter().filter_map(|s| s.as_deref()),
                2,
            );
            let msg = match hint {
                Some(c) => format!(
                    "component `<{}>` does not declare `<slot name=\"{name}\">`; did you mean `{c}`?",
                    comp.kebab_tag
                ),
                None => format!(
                    "component `<{}>` does not declare `<slot name=\"{name}\">`",
                    comp.kebab_tag
                ),
            };
            ctx.out.push(simple_diag(
                tag_span,
                IntelSeverity::Error,
                "unknown-slot",
                msg,
            ));
        }
        check_children(slot_nodes, ctx);
    }
}

fn check_component_contract(
    comp: &ComponentIr,
    child: &ComponentCatalogEntry,
    tag_span: IntelSpan,
    tag_slice: &str,
    ctx: &mut CheckCtx<'_>,
) {
    if ctx.parent_meta.symbols.component_kind == Some(ComponentKindMeta::Widget)
        && child.meta.symbols.component_kind == Some(ComponentKindMeta::View)
    {
        ctx.out.push(simple_diag(
            tag_span,
            IntelSeverity::Error,
            "widget-cannot-nest-view",
            format!(
                "`#[derive(Widget)]` cannot nest `#[derive(View)]` component `<{}>`",
                comp.kebab_tag
            ),
        ));
    }
    let child_props_kebab: Vec<String> = child
        .meta
        .prop_fields
        .iter()
        .map(|f| pascal_to_kebab(f).replace('_', "-"))
        .collect();
    for (prop_kebab, _) in &comp.attrs.bound_attrs {
        if !child
            .meta
            .prop_fields
            .iter()
            .any(|p| kebab_field_match(prop_kebab, p))
        {
            let needle = format!(":{prop_kebab}");
            let span = find_attr_name_span(ctx.lines, comp.span.start_byte, tag_slice, &needle)
                .unwrap_or(tag_span);
            let hint =
                levenshtein_best(prop_kebab, child_props_kebab.iter().map(String::as_str), 2);
            let msg = match hint {
                Some(c) => format!(
                    "unknown prop `:{prop_kebab}` on `<{}>`; did you mean `:{c}`?",
                    comp.kebab_tag
                ),
                None => format!("unknown prop `:{prop_kebab}` on `<{}>`", comp.kebab_tag),
            };
            ctx.out.push(IntelDiagnostic {
                span,
                severity: IntelSeverity::Error,
                code: "unknown-prop".to_string(),
                message: msg,
                suggestion: hint.map(|c| format!(":{c}")),
                replacement_span: hint.map(|_| span),
            });
        }
    }
    let child_emits_kebab: Vec<String> = child
        .meta
        .symbols
        .emit_fields
        .keys()
        .map(|f| f.replace('_', "-"))
        .collect();
    for ev in &comp.attrs.events {
        if !child
            .meta
            .symbols
            .emit_fields
            .keys()
            .any(|e| kebab_field_match(&ev.kebab_name, e))
        {
            let needle = format!("@{}", ev.kebab_name);
            let span = find_attr_name_span(ctx.lines, comp.span.start_byte, tag_slice, &needle)
                .unwrap_or(tag_span);
            let hint = levenshtein_best(
                &ev.kebab_name,
                child_emits_kebab.iter().map(String::as_str),
                2,
            );
            let msg = match hint {
                Some(c) => format!(
                    "unknown emit `@{}` on `<{}>`; did you mean `@{c}`?",
                    ev.kebab_name, comp.kebab_tag
                ),
                None => format!(
                    "unknown emit `@{}` on `<{}>`",
                    ev.kebab_name, comp.kebab_tag
                ),
            };
            ctx.out.push(IntelDiagnostic {
                span,
                severity: IntelSeverity::Error,
                code: "unknown-emit".to_string(),
                message: msg,
                suggestion: hint.map(|c| format!("@{c}")),
                replacement_span: hint.map(|_| span),
            });
        }
        check_handler_signature(ev, comp.span, tag_slice, ctx);
    }
}

fn check_element_css(el: &ElementIr, tag_slice: &str, ctx: &mut CheckCtx<'_>) {
    if el.attrs.static_classes.is_empty()
        && let Some(span) = find_attr_name_span(ctx.lines, el.span.start_byte, tag_slice, "class")
        && has_empty_class_value(tag_slice)
    {
        ctx.out.push(simple_diag(
            span,
            IntelSeverity::Hint,
            "empty-class-attr",
            "empty `class=\"\"` attribute can be removed".to_string(),
        ));
    }
    for cls in &el.attrs.static_classes {
        check_single_css_class(cls, el.span, tag_slice, ctx, false);
    }
    for (cls, _) in &el.attrs.class_toggles {
        check_single_css_class(cls, el.span, tag_slice, ctx, true);
    }
    for (var_name, _) in &el.attrs.css_vars {
        if !ctx.css_index.custom_props.contains(var_name) {
            let needle = format!(":style.{var_name}");
            let span = find_attr_name_span(ctx.lines, el.span.start_byte, tag_slice, &needle)
                .unwrap_or_else(|| IntelSpan::from_source_span(el.span));
            let hint = levenshtein_best(
                var_name,
                ctx.css_index.custom_props.iter().map(String::as_str),
                2,
            );
            let msg = match hint {
                Some(c) => {
                    format!("undefined CSS custom property `{var_name}`; did you mean `{c}`?")
                }
                None => format!(
                    "CSS custom property `{var_name}` is not defined in sibling or active theme stylesheets"
                ),
            };
            let rep = find_token_in_slice(ctx.lines, el.span.start_byte, tag_slice, var_name)
                .or(Some(span));
            ctx.out.push(IntelDiagnostic {
                span,
                severity: IntelSeverity::Warning,
                code: "unknown-css-var".to_string(),
                message: msg,
                suggestion: hint.map(str::to_string),
                replacement_span: hint.and(rep),
            });
        }
    }
}

fn check_single_css_class(
    cls: &str,
    el_span: SourceSpan,
    tag_slice: &str,
    ctx: &mut CheckCtx<'_>,
    is_toggle: bool,
) {
    if ctx.css_index.classes.contains(cls) {
        return;
    }
    let span = if is_toggle {
        let needle = format!(":class.{cls}");
        find_attr_name_span(ctx.lines, el_span.start_byte, tag_slice, &needle)
            .and_then(|_| find_token_in_slice(ctx.lines, el_span.start_byte, tag_slice, cls))
    } else {
        find_token_in_slice(ctx.lines, el_span.start_byte, tag_slice, cls)
    }
    .unwrap_or_else(|| IntelSpan::from_source_span(el_span));
    let hint = levenshtein_best(cls, ctx.css_index.classes.iter().map(String::as_str), 2);
    if let Some(cand) = hint {
        ctx.out.push(IntelDiagnostic {
            span,
            severity: IntelSeverity::Warning,
            code: "unknown-css-class".to_string(),
            message: format!("unknown CSS class `{cls}`; did you mean `{cand}`?"),
            suggestion: Some(cand.to_string()),
            replacement_span: Some(span),
        });
    } else {
        ctx.out.push(simple_diag(
            span,
            IntelSeverity::Hint,
            "unknown-css-class",
            format!("CSS class `{cls}` is not defined in sibling or active theme stylesheets"),
        ));
    }
}

fn classify_parse_error(src: &str, lines: &LineIndex<'_>, err: &HtmlxError) -> IntelDiagnostic {
    let base_span = IntelSpan::from_source_span(err.span);
    if err.message.contains("dynamic `:ref` is unsupported") {
        let rep = find_attr_name_span(
            lines,
            err.span.start_byte,
            src.get(err.span.start_byte..err.span.end_byte)
                .unwrap_or(""),
            ":ref",
        )
        .unwrap_or(base_span);
        return IntelDiagnostic {
            span: rep,
            severity: IntelSeverity::Error,
            code: "colon-ref".to_string(),
            message: err.message.clone(),
            suggestion: Some("ref".to_string()),
            replacement_span: Some(rep),
        };
    }
    if let Some(raw_attr) = extract_backtick_after(&err.message, "unsafe HTML attribute `") {
        let low = raw_attr.to_ascii_lowercase();
        if let Some(ev) = low.strip_prefix("on")
            && find_dom_event(ev).is_some()
        {
            let slice = src
                .get(err.span.start_byte..err.span.end_byte)
                .unwrap_or("");
            let rep = find_attr_name_span(lines, err.span.start_byte, slice, raw_attr)
                .unwrap_or(base_span);
            return IntelDiagnostic {
                span: rep,
                severity: IntelSeverity::Error,
                code: "legacy-event-attr".to_string(),
                message: err.message.clone(),
                suggestion: Some(format!("@{ev}")),
                replacement_span: Some(rep),
            };
        }
    }
    if err.message.contains("requires a `key=") {
        return simple_diag(
            base_span,
            IntelSeverity::Error,
            "missing-each-key",
            err.message.clone(),
        );
    }
    let raw_bad = extract_backtick_after(&err.message, "unknown field or loop variable `")
        .or_else(|| extract_backtick_after(&err.message, "unknown field `"))
        .or_else(|| extract_backtick_after(&err.message, "unknown `NodeRef` field `"));
    if let Some(bad) = raw_bad {
        let sug = extract_backtick_after(&err.message, "did you mean `");
        let slice = src
            .get(err.span.start_byte..err.span.end_byte)
            .unwrap_or("");
        let rep = find_token_in_slice(lines, err.span.start_byte, slice, bad);
        return IntelDiagnostic {
            span: rep.unwrap_or(base_span),
            severity: IntelSeverity::Error,
            code: "unknown-field".to_string(),
            message: err.message.clone(),
            suggestion: sug.map(str::to_string),
            replacement_span: sug.and(rep),
        };
    }
    simple_diag(
        base_span,
        IntelSeverity::Error,
        "syntax-error",
        err.message.clone(),
    )
}

fn simple_diag(
    span: IntelSpan,
    severity: IntelSeverity,
    code: &str,
    message: String,
) -> IntelDiagnostic {
    IntelDiagnostic {
        span,
        severity,
        code: code.to_string(),
        message,
        suggestion: None,
        replacement_span: None,
    }
}

fn extract_backtick_after<'a>(text: &'a str, marker: &str) -> Option<&'a str> {
    let rest = text.get(text.find(marker)? + marker.len()..)?;
    rest.get(..rest.find('`')?)
}

pub(super) fn opening_tag_end(src: &str, start_byte: usize) -> usize {
    let rest = src.get(start_byte..).unwrap_or("");
    let mut quote: Option<u8> = None;
    for (idx, b) in rest.bytes().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return start_byte + idx + 1,
            None => {}
        }
    }
    src.len()
}

fn has_empty_class_value(tag_slice: &str) -> bool {
    let bytes = tag_slice.as_bytes();
    let mut from = 0_usize;
    while let Some(rel) = tag_slice.get(from..).and_then(|s| s.find("class")) {
        let pos = from + rel;
        let end = pos + "class".len();
        let before_ok = pos == 0 || bytes.get(pos - 1).is_some_and(u8::is_ascii_whitespace);
        if before_ok
            && let Some(after_eq) = tag_slice
                .get(end..)
                .map(str::trim_start)
                .and_then(|s| s.strip_prefix('='))
                .map(str::trim_start)
        {
            return after_eq
                .strip_prefix('"')
                .and_then(|s| s.split_once('"'))
                .or_else(|| after_eq.strip_prefix('\'').and_then(|s| s.split_once('\'')))
                .is_some_and(|(val, _)| val.trim().is_empty());
        }
        from = end;
    }
    false
}

fn find_tag_name_span(lines: &LineIndex<'_>, start_byte: usize, tag: &str) -> IntelSpan {
    let lo = start_byte.saturating_add(1);
    let hi = lo.saturating_add(tag.len());
    IntelSpan::from_source_span(lines.span(lo, hi))
}

fn find_attr_name_span(
    lines: &LineIndex<'_>,
    base_byte: usize,
    slice: &str,
    attr: &str,
) -> Option<IntelSpan> {
    let bytes = slice.as_bytes();
    let mut from = 0_usize;
    while let Some(rel) = slice.get(from..).and_then(|s| s.find(attr)) {
        let pos = from + rel;
        let before_ok = pos == 0
            || bytes
                .get(pos - 1)
                .is_some_and(|&b| b.is_ascii_whitespace() || b == b'<');
        let end = pos + attr.len();
        let after_ok = bytes
            .get(end)
            .is_none_or(|&b| b.is_ascii_whitespace() || matches!(b, b'=' | b'.' | b'>' | b'/'));
        if before_ok && after_ok {
            return Some(IntelSpan::from_source_span(
                lines.span(base_byte + pos, base_byte + end),
            ));
        }
        from = end;
    }
    None
}

fn find_token_in_slice(
    lines: &LineIndex<'_>,
    base_byte: usize,
    slice: &str,
    token: &str,
) -> Option<IntelSpan> {
    if token.is_empty() {
        return None;
    }
    let bytes = slice.as_bytes();
    let mut from = 0_usize;
    while let Some(rel) = slice.get(from..).and_then(|s| s.find(token)) {
        let pos = from + rel;
        let end = pos + token.len();
        let before_ok = pos == 0
            || bytes
                .get(pos - 1)
                .is_some_and(|&b| !b.is_ascii_alphanumeric() && b != b'_' && b != b'-');
        let after_ok = bytes
            .get(end)
            .is_none_or(|&b| !b.is_ascii_alphanumeric() && b != b'_' && b != b'-');
        if before_ok && after_ok {
            return Some(IntelSpan::from_source_span(
                lines.span(base_byte + pos, base_byte + end),
            ));
        }
        from = end;
    }
    None
}
