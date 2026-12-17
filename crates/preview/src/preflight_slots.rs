//! Paint, layout, event, two-way binding, and `<canvas>` preflight slot validators for `krui-preview`.

use crate::eval::{resolve_signal_from_expr, try_eval_bool, EvalError};
use crate::preflight::expr_check::{
    expr_uses_untyped_var, to_compile_err, validate_any_expr, validate_outer_subexprs_when_untyped,
};
use krui_compiler::{CompileError, CompiledBoolAttr, CompiledNode, PaintSlot, TemplateExpr};
use krui_core::{Registry, Value};

pub(crate) fn validate_paint_and_layout_slots(
    node: &CompiledNode,
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
) -> Result<(), CompileError> {
    for pb in &node.paint_bindings {
        let Some(val) = validate_any_expr(&pb.expr, registry, untyped_vars, source_path)? else {
            continue;
        };
        match &pb.slot {
            PaintSlot::FastTransform => {
                if !matches!(val, Value::FastTransform(_)) {
                    return Err(to_compile_err(
                        EvalError::TypeError(format!(
                            "expected FastTransform in paint slot, got {val:?}"
                        )),
                        source_path,
                    ));
                }
            }
            _ => {
                if val.as_f64().is_none() {
                    return Err(to_compile_err(
                        EvalError::TypeError(format!(
                            "expected numeric value in paint slot {:?}, got {val:?}",
                            pb.slot
                        )),
                        source_path,
                    ));
                }
            }
        }
    }

    for lb in &node.layout_bindings {
        let Some(val) = validate_any_expr(&lb.expr, registry, untyped_vars, source_path)? else {
            continue;
        };
        if val.as_f64().is_none() {
            return Err(to_compile_err(
                EvalError::TypeError(format!(
                    "expected numeric value in layout slot {:?}, got {val:?}",
                    lb.slot
                )),
                source_path,
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum EventSlotExpectation {
    Action,
    Pointer,
    Wheel,
    Swipe,
    Pinch,
    LongPress,
}

impl EventSlotExpectation {
    const fn is_rich_handler(self) -> bool {
        !matches!(self, Self::Action)
    }

    fn matches_value(self, val: &Value) -> bool {
        matches!(
            (self, val),
            (_, Value::Command(_))
                | (Self::Pointer, Value::PointerHandler(_))
                | (Self::Wheel, Value::WheelHandler(_))
                | (Self::Swipe, Value::SwipeHandler(_))
                | (Self::Pinch, Value::PinchHandler(_))
                | (Self::LongPress, Value::LongPressHandler(_))
        )
    }
}

fn validate_event_slot(
    expr: &TemplateExpr,
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
    slot_name: &str,
    expectation: EventSlotExpectation,
) -> Result<(), CompileError> {
    if let TemplateExpr::InlineClosure { source } = expr {
        return Err(to_compile_err(
            EvalError::TypeError(format!(
                "`{slot_name}` inline Rust closure `{source}` requires compile-time execution"
            )),
            source_path,
        ));
    }
    if let TemplateExpr::Path(segs) = expr {
        if segs.len() >= 2
            && !expectation.is_rich_handler()
            && !expr_uses_untyped_var(expr, untyped_vars)
            && registry.get(&segs.join(".")).is_none()
        {
            return probe_method_event_call(registry, &segs.join("."), &[], true)
                .map_err(|e| to_compile_err(e, source_path));
        }
    }
    let Some(val) = validate_any_expr(expr, registry, untyped_vars, source_path)? else {
        return Ok(());
    };
    let msg = match expr {
        TemplateExpr::Path(_) => {
            if expectation.matches_value(&val) {
                return Ok(());
            }
            format!("`{slot_name}` path requires handler or Command, got {val:?}")
        }
        TemplateExpr::Call { .. } => match val {
            Value::Command(_) | Value::Unit => return Ok(()),
            _ => format!("`{slot_name}` call requires Command or `()` return, got {val:?}"),
        },
        _ => format!("`{slot_name}` requires a handler, Command path, or method call"),
    };
    Err(to_compile_err(EvalError::TypeError(msg), source_path))
}

pub(crate) fn validate_event_and_binding_slots(
    node: &CompiledNode,
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
) -> Result<(), CompileError> {
    for bool_attr in [&node.disabled, &node.required, &node.checked]
        .into_iter()
        .flatten()
    {
        if let CompiledBoolAttr::Dynamic { expr, .. } = bool_attr {
            if let Some(val) = validate_any_expr(expr, registry, untyped_vars, source_path)? {
                try_eval_bool(&val).map_err(|e| to_compile_err(e, source_path))?;
            }
        }
    }
    for action_expr in [
        &node.on_click,
        &node.on_focus,
        &node.on_blur,
        &node.on_scroll,
        &node.on_submit,
        &node.on_reset,
    ]
    .into_iter()
    .flatten()
    {
        validate_event_slot(
            action_expr,
            registry,
            untyped_vars,
            source_path,
            "event",
            EventSlotExpectation::Action,
        )?;
    }
    for ptr_expr in [
        &node.on_pointer_down,
        &node.on_pointer_up,
        &node.on_pointer_move,
        &node.on_context_menu,
    ]
    .into_iter()
    .flatten()
    {
        validate_event_slot(
            ptr_expr,
            registry,
            untyped_vars,
            source_path,
            "onpointer*",
            EventSlotExpectation::Pointer,
        )?;
    }
    for (opt, name, exp) in [
        (&node.on_wheel, "onwheel", EventSlotExpectation::Wheel),
        (&node.on_swipe, "onswipe", EventSlotExpectation::Swipe),
        (&node.on_pinch, "onpinch", EventSlotExpectation::Pinch),
        (
            &node.on_long_press,
            "onlongpress",
            EventSlotExpectation::LongPress,
        ),
    ] {
        if let Some(expr) = opt {
            validate_event_slot(expr, registry, untyped_vars, source_path, name, exp)?;
        }
    }
    validate_two_way_and_handler_slots(node, registry, untyped_vars, source_path)
}

fn validate_two_way_and_handler_slots(
    node: &CompiledNode,
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
) -> Result<(), CompileError> {
    for bind_expr in [&node.bind_value, &node.bind_checked].into_iter().flatten() {
        if expr_uses_untyped_var(bind_expr, untyped_vars) {
            continue;
        }
        let Some(dyn_sig) = resolve_signal_from_expr(bind_expr, registry) else {
            return Err(to_compile_err(
                EvalError::UnknownSignal(format!("{bind_expr:?}")),
                source_path,
            ));
        };
        if !dyn_sig.is_writable() {
            return Err(to_compile_err(
                EvalError::UnknownSignal(format!("{bind_expr:?} is read-only")),
                source_path,
            ));
        }
    }
    for handler_expr in [&node.on_input, &node.on_change, &node.on_keydown]
        .into_iter()
        .flatten()
    {
        validate_string_handler_expr(handler_expr, registry, untyped_vars, source_path)?;
    }
    if let Some(canvas_expr) = &node.canvas_draw {
        if let Some(val) = validate_any_expr(canvas_expr, registry, untyped_vars, source_path)? {
            if !matches!(val, Value::CanvasDraw(_)) {
                return Err(to_compile_err(
                    EvalError::TypeError(format!("`ondraw` requires CanvasDraw, got {val:?}")),
                    source_path,
                ));
            }
        }
    }
    Ok(())
}

fn validate_string_handler_expr(
    expr: &TemplateExpr,
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
) -> Result<(), CompileError> {
    if expr_uses_untyped_var(expr, untyped_vars) {
        validate_outer_subexprs_when_untyped(expr, registry, untyped_vars, source_path)?;
        return Ok(());
    }
    if let TemplateExpr::Path(segs) = expr {
        if segs.len() >= 2 && registry.get(&segs.join(".")).is_none() {
            return probe_method_event_call(registry, &segs.join("."), &[], false)
                .map_err(|e| to_compile_err(e, source_path));
        }
    }
    if let TemplateExpr::Call {
        receiver,
        method,
        args,
    } = expr
    {
        let mut eval_args = Vec::with_capacity(args.len());
        for a in args {
            eval_args.push(
                crate::eval::validate_template_expr(a, registry)
                    .map_err(|e| to_compile_err(e, source_path))?,
            );
        }
        let mut full = receiver.join(".");
        if !full.is_empty() {
            full.push('.');
        }
        full.push_str(method);
        return probe_method_event_call(registry, &full, &eval_args, false)
            .map_err(|e| to_compile_err(e, source_path));
    }
    let val = crate::eval::validate_template_expr(expr, registry)
        .map_err(|e| to_compile_err(e, source_path))?;
    if matches!(val, Value::InputHandler(_)) {
        return Ok(());
    }
    if let Some(dyn_sig) = resolve_signal_from_expr(expr, registry) {
        if dyn_sig.is_writable() {
            return Ok(());
        }
    }
    Err(to_compile_err(
        EvalError::TypeError(format!(
            "string input event requires InputCommand or writable Signal<String>, got {val:?}"
        )),
        source_path,
    ))
}

pub(crate) fn probe_method_event_call(
    registry: &dyn Registry,
    method_name: &str,
    prefix_args: &[Value],
    unit_action_first: bool,
) -> Result<(), EvalError> {
    if unit_action_first {
        return registry
            .validate_call(method_name, prefix_args)
            .map(|_| ())
            .map_err(EvalError::CallFailed);
    }
    let Err(first_err) = registry.validate_call(method_name, prefix_args) else {
        return Ok(());
    };
    if let krui_core::CallError::ArityMismatch {
        expected, actual, ..
    } = &first_err
    {
        if *expected == *actual + 1 {
            for sample in [Value::Str(String::new()), Value::Bool(false), Value::Int(0)] {
                let mut cand = prefix_args.to_vec();
                cand.push(sample);
                if registry.validate_call(method_name, &cand).is_ok() {
                    return Ok(());
                }
            }
        }
    }
    Err(EvalError::CallFailed(first_err))
}
