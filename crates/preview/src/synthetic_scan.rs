//! Source wrapper and IR requirement scanner powering [`SyntheticRegistry`](crate::synthetic_registry::SyntheticRegistry).

mod schema;
pub use schema::SyntheticFieldKind;
use schema::{
    build_isolated_component_source, infer_binary_hint, insert_with_priority, normalize_hint,
    HintStrength,
};
pub(crate) use schema::{CollectedRequirements, SyntheticListSchema};

pub use crate::design_context::tag_scan::list_declared_components;
use crate::design_context::{
    build_all_components_sheet_source, resolve_design_context, DesignContext,
    ALL_COMPONENTS_ISOLATE_KEY,
};
use krui_compiler::{
    compile_krui_source, compile_krui_source_from_path, compile_krui_source_with_virtual_buffers,
    CompileError, CompiledBoolAttr, CompiledDocument, CompiledNode, CompiledNodeKind,
    CompiledTextPart, PaintSlot, TemplateExpr, UnaryOp, VirtualBufferMap,
};
use std::collections::BTreeMap;
use std::path::Path;

/// Compiles a standalone `.krui` page or component-only `.krui` file (optionally isolating one
/// `<component name="...">` or `"__all__"` sheet) and returns the compiled document alongside its
/// inherited [`DesignContext`].
pub fn compile_studio_krui_with_context(
    path: Option<&Path>,
    source: &str,
    vbufs: Option<&VirtualBufferMap>,
    isolate_component: Option<&str>,
) -> Result<(CompiledDocument, DesignContext), CompileError> {
    let ctx = path
        .map(|p| resolve_design_context(p, source, vbufs))
        .unwrap_or_default();
    if let Some(target_name) = isolate_component.map(str::trim).filter(|s| !s.is_empty()) {
        let declared = list_declared_components(source);
        if target_name == ALL_COMPONENTS_ISOLATE_KEY {
            let sheet_src = if declared.is_empty() {
                source.to_string()
            } else {
                build_all_components_sheet_source(source, &declared)
            };
            let augmented = ctx.append_to_source(&sheet_src);
            let doc = compile_rewritten_source(path, &augmented, vbufs)?;
            return Ok((doc, ctx));
        }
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
        let augmented = ctx.append_to_source(&rewritten);
        let doc = compile_rewritten_source(path, &augmented, vbufs)?;
        return Ok((doc, ctx));
    }
    let augmented = ctx.append_to_source(source);
    let doc = compile_rewritten_source(path, &augmented, vbufs)?;
    if doc.roots.is_empty() {
        let declared = list_declared_components(source);
        if declared.len() > 1 {
            let sheet_src = build_all_components_sheet_source(source, &declared);
            let final_src = ctx.append_to_source(&sheet_src);
            let sheet_doc = compile_rewritten_source(path, &final_src, vbufs)?;
            return Ok((sheet_doc, ctx));
        }
        if let Some(first) = declared.first() {
            let appended = format!("{source}\n<{first} />\n");
            let final_src = ctx.append_to_source(&appended);
            let single_doc = compile_rewritten_source(path, &final_src, vbufs)?;
            return Ok((single_doc, ctx));
        }
    }
    Ok((doc, ctx))
}

/// Compiles a standalone `.krui` page or component-only `.krui` file (optionally isolating one
/// `<component name="...">`) into a [`CompiledDocument`].
pub fn compile_studio_krui_source(
    path: Option<&Path>,
    source: &str,
    vbufs: Option<&VirtualBufferMap>,
    isolate_component: Option<&str>,
) -> Result<CompiledDocument, CompileError> {
    compile_studio_krui_with_context(path, source, vbufs, isolate_component).map(|(doc, _)| doc)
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

#[derive(Default)]
struct ScanCollector {
    out: CollectedRequirements,
    strengths: BTreeMap<String, HintStrength>,
}

pub(crate) fn collect_doc_requirements(roots: &[CompiledNode]) -> CollectedRequirements {
    let mut collector = ScanCollector::default();
    let scope_vars = Vec::new();
    for node in roots {
        scan_node(node, &scope_vars, None, &mut collector);
    }
    collector.out
}

fn scan_node(
    node: &CompiledNode,
    loop_vars: &[String],
    mut item_col: Option<&mut SyntheticListSchema>,
    collector: &mut ScanCollector,
) {
    match &node.kind {
        CompiledNodeKind::If(cif) => {
            for br in &cif.branches {
                if let Some(cond) = &br.condition {
                    scan_expr(
                        cond,
                        SyntheticFieldKind::Bool,
                        HintStrength::Hard,
                        loop_vars,
                        item_col.as_deref_mut(),
                        collector,
                    );
                }
                for child in &br.children {
                    scan_node(child, loop_vars, item_col.as_deref_mut(), collector);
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
                    scan_expr(
                        &cfor.key,
                        SyntheticFieldKind::String,
                        HintStrength::Heuristic,
                        loop_vars,
                        Some(&mut schema),
                        collector,
                    );
                    for child in &cfor.body {
                        scan_node(child, &next_vars, Some(&mut schema), collector);
                    }
                    collector.out.lists.insert(list_path, schema);
                }
            }
            for child in &cfor.empty_body {
                scan_node(child, loop_vars, item_col.as_deref_mut(), collector);
            }
        }
        CompiledNodeKind::ComponentCall(call) => {
            for prop in &call.props {
                scan_expr(
                    &prop.expr,
                    SyntheticFieldKind::String,
                    HintStrength::Heuristic,
                    loop_vars,
                    item_col.as_deref_mut(),
                    collector,
                );
            }
            for child in &call.children {
                scan_node(child, loop_vars, item_col.as_deref_mut(), collector);
            }
        }
        CompiledNodeKind::Element => scan_element_node(node, loop_vars, item_col, collector),
    }
}

fn scan_element_node(
    node: &CompiledNode,
    loop_vars: &[String],
    mut item_col: Option<&mut SyntheticListSchema>,
    collector: &mut ScanCollector,
) {
    for part_list in [
        &node.text_parts,
        &node.placeholder_parts,
        &node.title_parts,
        &node.aria_label_parts,
        &node.class_parts,
        &node.dynamic_inline_style_parts,
    ] {
        scan_parts(part_list, loop_vars, item_col.as_deref_mut(), collector);
    }
    for attr in &node.dynamic_attrs {
        scan_parts(&attr.parts, loop_vars, item_col.as_deref_mut(), collector);
    }
    for pb in &node.paint_bindings {
        let kind = match pb.slot {
            PaintSlot::FastTransform => SyntheticFieldKind::FastTransform,
            PaintSlot::Opacity
            | PaintSlot::ScaleX
            | PaintSlot::ScaleY
            | PaintSlot::ScaleUniform => SyntheticFieldKind::ScaleFloat,
            _ => SyntheticFieldKind::Float,
        };
        scan_expr(
            &pb.expr,
            kind,
            HintStrength::Hard,
            loop_vars,
            item_col.as_deref_mut(),
            collector,
        );
    }
    for lb in &node.layout_bindings {
        scan_expr(
            &lb.expr,
            SyntheticFieldKind::SizeFloat,
            HintStrength::Hard,
            loop_vars,
            item_col.as_deref_mut(),
            collector,
        );
    }
    scan_element_events_and_controls(node, loop_vars, item_col.as_deref_mut(), collector);
    for child in &node.children {
        scan_node(child, loop_vars, item_col.as_deref_mut(), collector);
    }
}

fn scan_hard_opt_exprs<'a>(
    exprs: impl IntoIterator<Item = &'a Option<TemplateExpr>>,
    kind: SyntheticFieldKind,
    loop_vars: &[String],
    mut item_col: Option<&mut SyntheticListSchema>,
    collector: &mut ScanCollector,
) {
    for expr in exprs.into_iter().flatten() {
        scan_expr(
            expr,
            kind,
            HintStrength::Hard,
            loop_vars,
            item_col.as_deref_mut(),
            collector,
        );
    }
}

fn scan_element_events_and_controls(
    node: &CompiledNode,
    loop_vars: &[String],
    mut item_col: Option<&mut SyntheticListSchema>,
    collector: &mut ScanCollector,
) {
    for b_attr in [&node.disabled, &node.required, &node.checked]
        .into_iter()
        .flatten()
    {
        if let CompiledBoolAttr::Dynamic { expr, .. } = b_attr {
            scan_expr(
                expr,
                SyntheticFieldKind::Bool,
                HintStrength::Hard,
                loop_vars,
                item_col.as_deref_mut(),
                collector,
            );
        }
    }
    for (opt, kind) in [
        (&node.bind_checked, SyntheticFieldKind::Bool),
        (&node.bind_value, SyntheticFieldKind::String),
        (&node.on_wheel, SyntheticFieldKind::WheelHandler),
        (&node.on_swipe, SyntheticFieldKind::SwipeHandler),
        (&node.on_pinch, SyntheticFieldKind::PinchHandler),
        (&node.on_long_press, SyntheticFieldKind::LongPressHandler),
        (&node.canvas_draw, SyntheticFieldKind::CanvasDraw),
    ] {
        if let Some(expr) = opt {
            scan_expr(
                expr,
                kind,
                HintStrength::Hard,
                loop_vars,
                item_col.as_deref_mut(),
                collector,
            );
        }
    }
    scan_hard_opt_exprs(
        [
            &node.on_click,
            &node.on_focus,
            &node.on_blur,
            &node.on_scroll,
            &node.on_submit,
            &node.on_reset,
        ],
        SyntheticFieldKind::Command,
        loop_vars,
        item_col.as_deref_mut(),
        collector,
    );
    scan_hard_opt_exprs(
        [&node.on_input, &node.on_change, &node.on_keydown],
        SyntheticFieldKind::InputHandler,
        loop_vars,
        item_col.as_deref_mut(),
        collector,
    );
    scan_hard_opt_exprs(
        [
            &node.on_pointer_down,
            &node.on_pointer_up,
            &node.on_pointer_move,
            &node.on_context_menu,
        ],
        SyntheticFieldKind::PointerHandler,
        loop_vars,
        item_col,
        collector,
    );
}

fn scan_parts(
    parts: &[CompiledTextPart],
    loop_vars: &[String],
    mut item_col: Option<&mut SyntheticListSchema>,
    collector: &mut ScanCollector,
) {
    for part in parts {
        if let CompiledTextPart::Dynamic { expr, .. } = part {
            scan_expr(
                expr,
                SyntheticFieldKind::TextCall,
                HintStrength::Heuristic,
                loop_vars,
                item_col.as_deref_mut(),
                collector,
            );
        }
    }
}

fn scan_path_expr(
    segs: &[String],
    hint: SyntheticFieldKind,
    strength: HintStrength,
    loop_vars: &[String],
    item_col: Option<&mut SyntheticListSchema>,
    collector: &mut ScanCollector,
) {
    if let Some(schema) = item_col {
        if segs[0] == schema.item_var && segs.len() >= 2 {
            let eff = if hint == SyntheticFieldKind::TextCall {
                SyntheticFieldKind::String
            } else {
                hint
            };
            schema.fields.entry(segs[1].clone()).or_insert(eff);
            return;
        }
    }
    if loop_vars.iter().any(|v| v == &segs[0]) {
        return;
    }
    let path = segs.join(".");
    let kind = normalize_hint(&path, hint);
    insert_with_priority(
        &mut collector.out.fields,
        &mut collector.strengths,
        kind,
        strength,
        path,
    );
}

fn scan_call_expr(
    receiver: &[String],
    method: &str,
    args: &[TemplateExpr],
    (hint, loop_vars): (SyntheticFieldKind, &[String]),
    mut item_col: Option<&mut SyntheticListSchema>,
    collector: &mut ScanCollector,
) {
    let full = if receiver.is_empty() {
        method.to_string()
    } else {
        format!("{}.{method}", receiver.join("."))
    };
    if hint == SyntheticFieldKind::TextCall {
        collector.out.text_calls.insert(full);
    } else {
        collector.out.actions.insert(full);
    }
    for arg in args {
        scan_expr(
            arg,
            SyntheticFieldKind::Int,
            HintStrength::Heuristic,
            loop_vars,
            item_col.as_deref_mut(),
            collector,
        );
    }
}

fn scan_expr(
    expr: &TemplateExpr,
    hint: SyntheticFieldKind,
    strength: HintStrength,
    loop_vars: &[String],
    mut item_col: Option<&mut SyntheticListSchema>,
    collector: &mut ScanCollector,
) {
    match expr {
        TemplateExpr::Path(segs) if !segs.is_empty() => {
            scan_path_expr(segs, hint, strength, loop_vars, item_col, collector);
        }
        TemplateExpr::Unary { op, expr: inner } => {
            let next_hint = if matches!(op, UnaryOp::Not) {
                SyntheticFieldKind::Bool
            } else {
                SyntheticFieldKind::Int
            };
            scan_expr(
                inner,
                next_hint,
                HintStrength::Hard,
                loop_vars,
                item_col,
                collector,
            );
        }
        TemplateExpr::Binary { op, left, right } => {
            let (child_hint, child_strength) = infer_binary_hint(*op, left, right);
            scan_expr(
                left,
                child_hint,
                child_strength,
                loop_vars,
                item_col.as_deref_mut(),
                collector,
            );
            scan_expr(
                right,
                child_hint,
                child_strength,
                loop_vars,
                item_col,
                collector,
            );
        }
        TemplateExpr::Call {
            receiver,
            method,
            args,
        } => {
            scan_call_expr(
                receiver,
                method,
                args,
                (hint, loop_vars),
                item_col,
                collector,
            );
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hard_string_comparison_beats_counter_name_heuristic() {
        let src = r#"
        <div>
            <span>{controller.name_counter}</span>
            <if test={controller.name_counter != ''}>
                <span>{controller.name_counter}</span>
            </if>
        </div>
        "#;
        let doc = compile_krui_source(src).expect("compile sample");
        let reqs = collect_doc_requirements(&doc.roots);
        assert_eq!(
            reqs.fields.get("controller.name_counter").copied(),
            Some(SyntheticFieldKind::String),
            "explicit `!= ''` string constraint must override `.contains(\"count\")` heuristic"
        );
    }
}
