//! Source wrapper and IR requirement scanner powering [`SyntheticRegistry`](crate::synthetic_registry::SyntheticRegistry).

use krui_compiler::{
    compile_krui_source, compile_krui_source_from_path, compile_krui_source_with_virtual_buffers,
    BinaryOp, CompileError, CompiledBoolAttr, CompiledDocument, CompiledNode, CompiledNodeKind,
    CompiledTextPart, PaintSlot, TemplateExpr, TemplateLit, UnaryOp, VirtualBufferMap,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

/// Inferred value category for a synthesized binding path inside [`SyntheticRegistry`](crate::synthetic_registry::SyntheticRegistry).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SyntheticFieldKind {
    Bool,
    Int,
    Float,
    ScaleFloat,
    SizeFloat,
    String,
    List,
    Command,
    InputHandler,
    PointerHandler,
    WheelHandler,
    CanvasDraw,
    FastTransform,
    TextCall,
}

#[derive(Clone, Debug)]
pub(crate) struct SyntheticListSchema {
    pub(crate) item_var: String,
    pub(crate) scalar_key: bool,
    pub(crate) fields: BTreeMap<String, SyntheticFieldKind>,
}

#[derive(Default)]
pub(crate) struct CollectedRequirements {
    pub(crate) fields: BTreeMap<String, SyntheticFieldKind>,
    pub(crate) lists: HashMap<String, SyntheticListSchema>,
    pub(crate) actions: BTreeSet<String>,
    pub(crate) text_calls: BTreeSet<String>,
}

/// Lists all `<component name="...">` declarations inside `source` in declaration order.
#[must_use]
pub fn list_declared_components(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut idx = 0_usize;
    let bytes = source.as_bytes();
    while idx < bytes.len() {
        if let Some(next) = skip_comment_or_raw_block(source, idx) {
            idx = next;
            continue;
        }
        if bytes[idx] == b'<'
            && source[idx..].starts_with("<component")
            && bytes.get(idx + 10).is_some_and(u8::is_ascii_whitespace)
        {
            if let Some((tag_end, tag_slice)) = read_opening_tag_slice(source, idx) {
                if let Some(name) = extract_attr_value(tag_slice, "name") {
                    if !out.contains(&name) {
                        out.push(name);
                    }
                }
                idx = tag_end;
                continue;
            }
        }
        idx += 1;
    }
    out
}

/// Compiles a standalone `.krui` page or component-only `.krui` file (optionally isolating one
/// `<component name="...">`) into a [`CompiledDocument`].
pub fn compile_studio_krui_source(
    path: Option<&Path>,
    source: &str,
    vbufs: Option<&VirtualBufferMap>,
    isolate_component: Option<&str>,
) -> Result<CompiledDocument, CompileError> {
    if let Some(target_name) = isolate_component.map(str::trim).filter(|s| !s.is_empty()) {
        let declared = list_declared_components(source);
        if !declared.iter().any(|c| c == target_name) {
            let mut err = CompileError::new(
                1,
                1,
                format!("Component `<{target_name}>` was not found in document"),
            );
            if let Some(p) = path {
                err = err.with_file(p.to_path_buf());
            }
            return Err(err);
        }
        let rewritten = build_isolated_component_source(source, target_name);
        return compile_rewritten_source(path, &rewritten, vbufs);
    }
    let doc = compile_rewritten_source(path, source, vbufs)?;
    if doc.roots.is_empty() {
        let declared = list_declared_components(source);
        if let Some(first) = declared.first() {
            let appended = format!("{source}\n<{first} />\n");
            return compile_rewritten_source(path, &appended, vbufs);
        }
    }
    Ok(doc)
}

fn compile_rewritten_source(
    path: Option<&Path>,
    source: &str,
    vbufs: Option<&VirtualBufferMap>,
) -> Result<CompiledDocument, CompileError> {
    match (path, vbufs) {
        (Some(p), Some(map)) => compile_krui_source_with_virtual_buffers(p, Some(source), map),
        (Some(p), None) => compile_krui_source_from_path(p, source),
        (None, _) => compile_krui_source(source),
    }
}

fn build_isolated_component_source(source: &str, component_name: &str) -> String {
    let mut out = String::with_capacity(source.len() + component_name.len() + 8);
    let bytes = source.as_bytes();
    let (mut i, mut depth, mut keeping_component) = (0_usize, 0_usize, false);
    while i < bytes.len() {
        if let Some(next) = skip_comment_or_raw_block(source, i) {
            push_kept_or_blank(&source[i..next], depth == 0 || keeping_component, &mut out);
            i = next;
            continue;
        }
        if bytes[i] == b'<' {
            if let Some((tag_end, tag_slice)) = read_opening_tag_slice(source, i) {
                advance_tag_for_isolation(
                    tag_slice,
                    &mut depth,
                    &mut keeping_component,
                    &mut out,
                );
                i = tag_end;
                continue;
            }
        }
        let ch = source[i..].chars().next().unwrap_or(' ');
        out.push(if depth == 0 || keeping_component || ch == '\n' { ch } else { ' ' });
        i += ch.len_utf8();
    }
    out.push_str(&format!("\n<{component_name} />\n"));
    out
}

fn advance_tag_for_isolation(
    tag_slice: &str,
    depth: &mut usize,
    keeping_component: &mut bool,
    out: &mut String,
) {
    let lower_name = extract_tag_name_lower(tag_slice);
    let self_closing = tag_slice.trim_end().ends_with("/>");
    let is_closing = lower_name.starts_with('/');
    let is_top_decl = *depth == 0
        && matches!(lower_name.as_str(), "component" | "style" | "link");
    push_kept_or_blank(tag_slice, is_top_decl || (*keeping_component && *depth > 0), out);
    if !self_closing && !is_closing && !is_void_html_tag(&lower_name) {
        if *depth == 0 && lower_name == "component" {
            *keeping_component = true;
        }
        *depth += 1;
    } else if is_closing {
        *depth = depth.saturating_sub(1);
        if *depth == 0 {
            *keeping_component = false;
        }
    }
}

fn push_kept_or_blank(slice: &str, keep: bool, out: &mut String) {
    if keep {
        out.push_str(slice);
    } else {
        for ch in slice.chars() {
            out.push(if ch == '\n' { '\n' } else { ' ' });
        }
    }
}

fn skip_comment_or_raw_block(source: &str, idx: usize) -> Option<usize> {
    if source[idx..].starts_with("<!--") {
        let end = source[idx + 4..].find("-->")?;
        return Some(idx + 4 + end + 3);
    }
    if source[idx..].starts_with("<style") {
        let end = source[idx..].find("</style>")?;
        return Some(idx + end + "</style>".len());
    }
    None
}

fn read_opening_tag_slice(source: &str, start: usize) -> Option<(usize, &str)> {
    let bytes = source.as_bytes();
    let (mut i, mut quote, mut brace_depth) = (start + 1, None::<u8>, 0_usize);
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'{' => brace_depth += 1,
            None if b == b'}' => brace_depth = brace_depth.saturating_sub(1),
            None if b == b'>' && brace_depth == 0 => return Some((i + 1, &source[start..=i])),
            _ => {}
        }
        i += 1;
    }
    None
}

fn extract_tag_name_lower(tag_slice: &str) -> String {
    tag_slice
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim_end_matches('/')
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn extract_attr_value(tag_slice: &str, attr_name: &str) -> Option<String> {
    let pattern = format!("{attr_name}=");
    let pos = tag_slice.find(&pattern)?;
    let rest = tag_slice[pos + pattern.len()..].trim_start();
    let quote = rest.as_bytes().first().copied()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let after = &rest[1..];
    let end = after.find(quote as char)?;
    Some(after[..end].to_string())
}

fn is_void_html_tag(tag_lower: &str) -> bool {
    matches!(tag_lower, "link" | "img" | "input" | "br" | "hr" | "meta")
}

pub(crate) fn collect_doc_requirements(roots: &[CompiledNode]) -> CollectedRequirements {
    let mut out = CollectedRequirements::default();
    let scope_vars = Vec::new();
    for node in roots {
        scan_node(node, &scope_vars, None, &mut out);
    }
    out
}

fn scan_node(
    node: &CompiledNode,
    loop_vars: &[String],
    mut item_col: Option<&mut SyntheticListSchema>,
    out: &mut CollectedRequirements,
) {
    match &node.kind {
        CompiledNodeKind::If(cif) => {
            for br in &cif.branches {
                if let Some(cond) = &br.condition {
                    scan_expr(cond, SyntheticFieldKind::Bool, loop_vars, item_col.as_deref_mut(), out);
                }
                for child in &br.children {
                    scan_node(child, loop_vars, item_col.as_deref_mut(), out);
                }
            }
        }
        CompiledNodeKind::For(cfor) => {
            if let TemplateExpr::Path(segs) = &cfor.list {
                let list_path = segs.join(".");
                if !list_path.is_empty() {
                    let scalar_key = matches!(
                        &cfor.key,
                        TemplateExpr::Path(k) if k.len() == 1 && k[0] == cfor.item_var
                    );
                    let mut schema = SyntheticListSchema {
                        item_var: cfor.item_var.clone(),
                        scalar_key,
                        fields: BTreeMap::new(),
                    };
                    let mut next_vars = loop_vars.to_vec();
                    next_vars.push(cfor.item_var.clone());
                    scan_expr(&cfor.key, SyntheticFieldKind::String, loop_vars, Some(&mut schema), out);
                    for child in &cfor.body {
                        scan_node(child, &next_vars, Some(&mut schema), out);
                    }
                    out.lists.insert(list_path, schema);
                }
            }
            for child in &cfor.empty_body {
                scan_node(child, loop_vars, item_col.as_deref_mut(), out);
            }
        }
        CompiledNodeKind::ComponentCall(call) => {
            for prop in &call.props {
                scan_expr(&prop.expr, SyntheticFieldKind::String, loop_vars, item_col.as_deref_mut(), out);
            }
            for child in &call.children {
                scan_node(child, loop_vars, item_col.as_deref_mut(), out);
            }
        }
        CompiledNodeKind::Element => scan_element_node(node, loop_vars, item_col, out),
    }
}

fn scan_element_node(
    node: &CompiledNode,
    loop_vars: &[String],
    mut item_col: Option<&mut SyntheticListSchema>,
    out: &mut CollectedRequirements,
) {
    for part_list in [
        &node.text_parts,
        &node.placeholder_parts,
        &node.title_parts,
        &node.aria_label_parts,
        &node.class_parts,
        &node.dynamic_inline_style_parts,
    ] {
        scan_parts(part_list, loop_vars, item_col.as_deref_mut(), out);
    }
    for attr in &node.dynamic_attrs {
        scan_parts(&attr.parts, loop_vars, item_col.as_deref_mut(), out);
    }
    for pb in &node.paint_bindings {
        let kind = match pb.slot {
            PaintSlot::FastTransform => SyntheticFieldKind::FastTransform,
            PaintSlot::Opacity | PaintSlot::ScaleX | PaintSlot::ScaleY | PaintSlot::ScaleUniform => {
                SyntheticFieldKind::ScaleFloat
            }
            _ => SyntheticFieldKind::Float,
        };
        scan_expr(&pb.expr, kind, loop_vars, item_col.as_deref_mut(), out);
    }
    for lb in &node.layout_bindings {
        scan_expr(&lb.expr, SyntheticFieldKind::SizeFloat, loop_vars, item_col.as_deref_mut(), out);
    }
    scan_element_events_and_controls(node, loop_vars, item_col.as_deref_mut(), out);
    for child in &node.children {
        scan_node(child, loop_vars, item_col.as_deref_mut(), out);
    }
}

fn scan_element_events_and_controls(
    node: &CompiledNode,
    loop_vars: &[String],
    mut item_col: Option<&mut SyntheticListSchema>,
    out: &mut CollectedRequirements,
) {
    for b_attr in [&node.disabled, &node.required, &node.checked].into_iter().flatten() {
        if let CompiledBoolAttr::Dynamic { expr, .. } = b_attr {
            scan_expr(expr, SyntheticFieldKind::Bool, loop_vars, item_col.as_deref_mut(), out);
        }
    }
    for (opt, kind) in [
        (&node.bind_checked, SyntheticFieldKind::Bool),
        (&node.bind_value, SyntheticFieldKind::String),
        (&node.on_wheel, SyntheticFieldKind::WheelHandler),
        (&node.canvas_draw, SyntheticFieldKind::CanvasDraw),
    ] {
        if let Some(expr) = opt {
            scan_expr(expr, kind, loop_vars, item_col.as_deref_mut(), out);
        }
    }
    for expr in [&node.on_click, &node.on_focus, &node.on_blur, &node.on_scroll, &node.on_submit, &node.on_reset]
        .into_iter()
        .flatten()
    {
        scan_expr(expr, SyntheticFieldKind::Command, loop_vars, item_col.as_deref_mut(), out);
    }
    for expr in [&node.on_input, &node.on_change, &node.on_keydown].into_iter().flatten() {
        scan_expr(expr, SyntheticFieldKind::InputHandler, loop_vars, item_col.as_deref_mut(), out);
    }
    for expr in [&node.on_pointer_down, &node.on_pointer_up, &node.on_pointer_move, &node.on_context_menu]
        .into_iter()
        .flatten()
    {
        scan_expr(expr, SyntheticFieldKind::PointerHandler, loop_vars, item_col.as_deref_mut(), out);
    }
}

fn scan_parts(
    parts: &[CompiledTextPart],
    loop_vars: &[String],
    mut item_col: Option<&mut SyntheticListSchema>,
    out: &mut CollectedRequirements,
) {
    for part in parts {
        if let CompiledTextPart::Dynamic { expr, .. } = part {
            scan_expr(expr, SyntheticFieldKind::TextCall, loop_vars, item_col.as_deref_mut(), out);
        }
    }
}

fn scan_expr(
    expr: &TemplateExpr,
    hint: SyntheticFieldKind,
    loop_vars: &[String],
    mut item_col: Option<&mut SyntheticListSchema>,
    out: &mut CollectedRequirements,
) {
    match expr {
        TemplateExpr::Path(segs) if !segs.is_empty() => {
            if let Some(schema) = item_col.as_deref_mut() {
                if segs[0] == schema.item_var && segs.len() >= 2 {
                    let eff = if hint == SyntheticFieldKind::TextCall { SyntheticFieldKind::String } else { hint };
                    schema.fields.entry(segs[1].clone()).or_insert(eff);
                    return;
                }
            }
            if loop_vars.iter().any(|v| v == &segs[0]) {
                return;
            }
            let path = segs.join(".");
            insert_with_priority(&mut out.fields, normalize_hint(&path, hint), path);
        }
        TemplateExpr::Unary { op, expr: inner } => {
            let next_hint = if matches!(op, UnaryOp::Not) { SyntheticFieldKind::Bool } else { SyntheticFieldKind::Int };
            scan_expr(inner, next_hint, loop_vars, item_col, out);
        }
        TemplateExpr::Binary { op, left, right } => {
            let child_hint = infer_binary_hint(*op, left, right);
            scan_expr(left, child_hint, loop_vars, item_col.as_deref_mut(), out);
            scan_expr(right, child_hint, loop_vars, item_col, out);
        }
        TemplateExpr::Call { receiver, method, args } => {
            let full = if receiver.is_empty() { method.clone() } else { format!("{}.{}", receiver.join("."), method) };
            if hint == SyntheticFieldKind::TextCall {
                out.text_calls.insert(full);
            } else {
                out.actions.insert(full);
            }
            for arg in args {
                scan_expr(arg, SyntheticFieldKind::Int, loop_vars, item_col.as_deref_mut(), out);
            }
        }
        _ => {}
    }
}

fn normalize_hint(path: &str, hint: SyntheticFieldKind) -> SyntheticFieldKind {
    if hint != SyntheticFieldKind::TextCall {
        return hint;
    }
    let leaf = path.rsplit('.').next().unwrap_or(path);
    if leaf.starts_with("is_") || leaf.starts_with("has_") || leaf.starts_with("can_") {
        SyntheticFieldKind::Bool
    } else if leaf.contains("count") || leaf.contains("total") || leaf.contains("index") {
        SyntheticFieldKind::Int
    } else {
        SyntheticFieldKind::String
    }
}

fn infer_binary_hint(op: BinaryOp, left: &TemplateExpr, right: &TemplateExpr) -> SyntheticFieldKind {
    if matches!(op, BinaryOp::And | BinaryOp::Or) {
        return SyntheticFieldKind::Bool;
    }
    if matches!(left, TemplateExpr::Literal(TemplateLit::Float(_)))
        || matches!(right, TemplateExpr::Literal(TemplateLit::Float(_)))
    {
        return SyntheticFieldKind::Float;
    }
    if matches!(left, TemplateExpr::Literal(TemplateLit::Int(_)))
        || matches!(right, TemplateExpr::Literal(TemplateLit::Int(_)))
        || matches!(op, BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge)
    {
        return SyntheticFieldKind::Int;
    }
    SyntheticFieldKind::String
}

fn insert_with_priority(map: &mut BTreeMap<String, SyntheticFieldKind>, kind: SyntheticFieldKind, path: String) {
    match map.get(&path).copied() {
        Some(prev) if prev == kind => {}
        Some(SyntheticFieldKind::String) if kind != SyntheticFieldKind::String => {
            map.insert(path, kind);
        }
        None => {
            map.insert(path, kind);
        }
        Some(_) => {}
    }
}
