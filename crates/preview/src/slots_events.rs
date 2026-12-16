//! Element event, form state, and canvas slot binding helpers for `krui-preview`.

use crate::eval::{
    eval_interpolated_parts, eval_template_expr, eval_truthy, resolve_signal_from_expr,
};
use krui_compiler::{
    CompiledBoolAttr, CompiledInputType, CompiledNode, CompiledTextPart, HtmlTag, TemplateExpr,
};
use krui_core::{NodeId, RegistryRef, Value, ViewTree};
use std::cell::Cell;
use std::rc::Rc;

fn bind_click_slot(
    tree: &mut ViewTree,
    node_id: NodeId,
    click_expr: &TemplateExpr,
    registry: &RegistryRef,
) {
    if let TemplateExpr::Path(segs) = click_expr {
        if let Value::Command(cmd) = eval_template_expr(click_expr, registry.as_ref()) {
            tree.bind_click(node_id, cmd);
            return;
        }
        if segs.len() >= 2 {
            let joined = segs.join(".");
            let reg = registry.clone();
            tree.set_on_click(node_id, move || {
                let _ = reg.call(&joined, &[]);
            });
            return;
        }
    }
    let expr = click_expr.clone();
    let reg = registry.clone();
    tree.set_on_click(node_id, move || {
        if let Value::Command(cmd) = eval_template_expr(&expr, reg.as_ref()) {
            cmd.execute();
        }
    });
}

fn bind_action_slot(
    tree: &mut ViewTree,
    node_id: NodeId,
    action_expr: &TemplateExpr,
    registry: &RegistryRef,
    attach: fn(&mut ViewTree, NodeId, krui_core::DynCommand),
) {
    if let TemplateExpr::Path(segs) = action_expr {
        if let Value::Command(cmd) = eval_template_expr(action_expr, registry.as_ref()) {
            attach(tree, node_id, cmd);
            return;
        }
        if segs.len() >= 2 {
            let joined = segs.join(".");
            let reg = registry.clone();
            let cb: Rc<dyn Fn()> = Rc::new(move || {
                let _ = reg.call(&joined, &[]);
            });
            attach(tree, node_id, krui_core::DynCommand::new(cb, None));
            return;
        }
    }
    let expr = action_expr.clone();
    let reg = registry.clone();
    let cb: Rc<dyn Fn()> = Rc::new(move || {
        if let Value::Command(cmd) = eval_template_expr(&expr, reg.as_ref()) {
            cmd.execute();
        }
    });
    attach(tree, node_id, krui_core::DynCommand::new(cb, None));
}

fn bind_pointer_slot(
    tree: &mut ViewTree,
    node_id: NodeId,
    expr: &TemplateExpr,
    registry: &RegistryRef,
    attach: fn(&mut ViewTree, NodeId, krui_core::PointerHandler),
) {
    if matches!(expr, TemplateExpr::Path(_)) {
        match eval_template_expr(expr, registry.as_ref()) {
            Value::PointerHandler(h) => {
                attach(tree, node_id, h);
                return;
            }
            Value::Command(cmd) => {
                attach(
                    tree,
                    node_id,
                    krui_core::PointerHandler::new(move |_| cmd.execute()),
                );
                return;
            }
            _ => {}
        }
    }
    let expr = expr.clone();
    let reg = registry.clone();
    attach(
        tree,
        node_id,
        krui_core::PointerHandler::new(move |_| {
            if let Value::Command(cmd) = eval_template_expr(&expr, reg.as_ref()) {
                cmd.execute();
            }
        }),
    );
}

fn bind_wheel_slot(
    tree: &mut ViewTree,
    node_id: NodeId,
    expr: &TemplateExpr,
    registry: &RegistryRef,
) {
    if matches!(expr, TemplateExpr::Path(_)) {
        match eval_template_expr(expr, registry.as_ref()) {
            Value::WheelHandler(w) => {
                tree.set_on_wheel(node_id, w);
                return;
            }
            Value::Command(cmd) => {
                tree.set_on_wheel(node_id, cmd);
                return;
            }
            _ => {}
        }
    }
    let expr = expr.clone();
    let reg = registry.clone();
    tree.set_on_wheel(
        node_id,
        krui_core::WheelHandler::new(move |_| {
            if let Value::Command(cmd) = eval_template_expr(&expr, reg.as_ref()) {
                cmd.execute();
            }
        }),
    );
}

fn bind_swipe_slot(
    tree: &mut ViewTree,
    node_id: NodeId,
    expr: &TemplateExpr,
    registry: &RegistryRef,
) {
    if matches!(expr, TemplateExpr::Path(_)) {
        match eval_template_expr(expr, registry.as_ref()) {
            Value::SwipeHandler(h) => {
                tree.set_on_swipe(node_id, h);
                return;
            }
            Value::Command(cmd) => {
                tree.set_on_swipe(node_id, cmd);
                return;
            }
            _ => {}
        }
    }
    let expr = expr.clone();
    let reg = registry.clone();
    tree.set_on_swipe(
        node_id,
        krui_core::SwipeHandler::new(move |_| {
            if let Value::Command(cmd) = eval_template_expr(&expr, reg.as_ref()) {
                cmd.execute();
            }
        }),
    );
}

fn bind_pinch_slot(
    tree: &mut ViewTree,
    node_id: NodeId,
    expr: &TemplateExpr,
    registry: &RegistryRef,
) {
    if matches!(expr, TemplateExpr::Path(_)) {
        match eval_template_expr(expr, registry.as_ref()) {
            Value::PinchHandler(h) => {
                tree.set_on_pinch(node_id, h);
                return;
            }
            Value::Command(cmd) => {
                tree.set_on_pinch(node_id, cmd);
                return;
            }
            _ => {}
        }
    }
    let expr = expr.clone();
    let reg = registry.clone();
    tree.set_on_pinch(
        node_id,
        krui_core::PinchHandler::new(move |_| {
            if let Value::Command(cmd) = eval_template_expr(&expr, reg.as_ref()) {
                cmd.execute();
            }
        }),
    );
}

fn bind_long_press_slot(
    tree: &mut ViewTree,
    node_id: NodeId,
    expr: &TemplateExpr,
    registry: &RegistryRef,
) {
    if matches!(expr, TemplateExpr::Path(_)) {
        match eval_template_expr(expr, registry.as_ref()) {
            Value::LongPressHandler(h) => {
                tree.set_on_long_press(node_id, h);
                return;
            }
            Value::Command(cmd) => {
                tree.set_on_long_press(node_id, cmd);
                return;
            }
            _ => {}
        }
    }
    let expr = expr.clone();
    let reg = registry.clone();
    tree.set_on_long_press(
        node_id,
        krui_core::LongPressHandler::new(move |_| {
            if let Value::Command(cmd) = eval_template_expr(&expr, reg.as_ref()) {
                cmd.execute();
            }
        }),
    );
}

pub(crate) fn bind_event_slots(
    tree: &mut ViewTree,
    node_id: NodeId,
    node: &CompiledNode,
    registry: &RegistryRef,
) {
    bind_bool_state_slots(tree, node_id, node, registry);
    bind_focus_and_pointer_slots(tree, node_id, node, registry);

    let resync = build_controlled_text_resync(tree, node_id, node, registry);
    if let Some(bind_val_expr) = &node.bind_value {
        bind_two_way_value_slot(
            tree,
            node_id,
            bind_val_expr,
            node.text_parts.is_empty(),
            registry,
        );
    } else if let Some(input_expr) = &node.on_input {
        attach_controlled_string_slot(
            tree,
            node_id,
            input_expr,
            registry,
            resync.clone(),
            ViewTree::set_on_input,
        );
    } else if let Some(sync_cb) = &resync {
        tree.set_on_input(node_id, krui_core::DynInputHandler(sync_cb.clone()));
    }

    if let Some(change_expr) = &node.on_change {
        attach_controlled_string_slot(
            tree,
            node_id,
            change_expr,
            registry,
            resync,
            ViewTree::set_on_change,
        );
    } else if let Some(sync_cb) = resync {
        tree.set_on_change(node_id, krui_core::DynInputHandler(sync_cb));
    }

    if let Some(keydown_expr) = &node.on_keydown {
        attach_controlled_string_slot(
            tree,
            node_id,
            keydown_expr,
            registry,
            None,
            ViewTree::set_on_keydown,
        );
    }

    if let Some(canvas_expr) = &node.canvas_draw {
        if let Value::CanvasDraw(draw) = eval_template_expr(canvas_expr, registry.as_ref()) {
            tree.set_canvas_draw(node_id, draw);
        }
    }
}

fn build_controlled_text_resync(
    tree: &ViewTree,
    node_id: NodeId,
    node: &CompiledNode,
    registry: &RegistryRef,
) -> Option<Rc<dyn Fn(String)>> {
    let controlled = matches!(
        node.tag,
        HtmlTag::Input | HtmlTag::Textarea | HtmlTag::Select
    ) && !matches!(
        node.input_type,
        CompiledInputType::Checkbox | CompiledInputType::Radio
    ) && node.bind_value.is_none()
        && node
            .text_parts
            .iter()
            .any(|p| matches!(p, CompiledTextPart::Dynamic { .. }));
    if !controlled {
        return None;
    }
    let parts = node.text_parts.clone();
    let reg = registry.clone();
    let tree_sync = tree.clone();
    Some(Rc::new(move |raw_val: String| {
        let expected =
            krui_signals::untracked(|| eval_interpolated_parts(&parts, reg.as_ref(), true));
        if expected != raw_val {
            let mut t = tree_sync.clone();
            t.set_static_text(node_id, &expected);
        }
    }))
}

fn attach_controlled_string_slot(
    tree: &mut ViewTree,
    node_id: NodeId,
    expr: &TemplateExpr,
    registry: &RegistryRef,
    resync: Option<Rc<dyn Fn(String)>>,
    attach: fn(&mut ViewTree, NodeId, krui_core::DynInputHandler),
) {
    let Some(handler) = resolve_string_handler(expr, registry) else {
        if let Some(sync_cb) = resync {
            attach(tree, node_id, krui_core::DynInputHandler(sync_cb));
        }
        return;
    };
    match resync {
        None => attach(tree, node_id, handler),
        Some(sync_cb) => attach(
            tree,
            node_id,
            krui_core::DynInputHandler(Rc::new(move |val: String| {
                (handler.0)(val.clone());
                sync_cb(val);
            })),
        ),
    }
}

fn bind_bool_state_slots(
    tree: &mut ViewTree,
    node_id: NodeId,
    node: &CompiledNode,
    registry: &RegistryRef,
) {
    match &node.disabled {
        None => {}
        Some(CompiledBoolAttr::Static(val)) => tree.set_disabled(node_id, *val),
        Some(CompiledBoolAttr::Dynamic { expr, .. }) => {
            let expr = expr.clone();
            let reg = registry.clone();
            tree.bind_disabled(node_id, move || {
                eval_truthy(&eval_template_expr(&expr, reg.as_ref()))
            });
        }
    }
    match &node.required {
        None => {}
        Some(CompiledBoolAttr::Static(val)) => tree.set_required(node_id, *val),
        Some(CompiledBoolAttr::Dynamic { expr, .. }) => {
            let expr = expr.clone();
            let reg = registry.clone();
            tree.bind_required(node_id, move || {
                eval_truthy(&eval_template_expr(&expr, reg.as_ref()))
            });
        }
    }
    match &node.checked {
        None => {}
        Some(CompiledBoolAttr::Static(val)) => tree.set_checked(node_id, *val),
        Some(CompiledBoolAttr::Dynamic { expr, .. }) => {
            let expr = expr.clone();
            let reg = registry.clone();
            tree.bind_checked(node_id, move || {
                eval_truthy(&eval_template_expr(&expr, reg.as_ref()))
            });
        }
    }
    if let Some(bind_chk_expr) = &node.bind_checked {
        if let Some(dyn_sig) = resolve_signal_from_expr(bind_chk_expr, registry.as_ref()) {
            if node.checked.is_none() {
                let sig_read = dyn_sig.clone();
                tree.bind_checked(node_id, move || eval_truthy(&sig_read.get()));
            }
            tree.set_on_checked_change(node_id, move |checked: bool| {
                let _ = dyn_sig.set(Value::Bool(checked));
            });
        }
    } else if let Some(CompiledBoolAttr::Dynamic { expr, .. }) = &node.checked {
        let expr_c = expr.clone();
        let reg = registry.clone();
        let tree_sync = tree.clone();
        let sync_guard = Rc::new(Cell::new(false));
        tree.set_on_checked_change(node_id, move |checked: bool| {
            if sync_guard.get() {
                return;
            }
            let expected =
                krui_signals::untracked(|| eval_truthy(&eval_template_expr(&expr_c, reg.as_ref())));
            if expected != checked {
                sync_guard.set(true);
                let mut t = tree_sync.clone();
                t.set_checked(node_id, expected);
                sync_guard.set(false);
            }
        });
    }
}

fn bind_focus_and_pointer_slots(
    tree: &mut ViewTree,
    node_id: NodeId,
    node: &CompiledNode,
    registry: &RegistryRef,
) {
    if let Some(click_expr) = &node.on_click {
        bind_click_slot(tree, node_id, click_expr, registry);
    }
    if let Some(expr) = &node.on_focus {
        bind_action_slot(tree, node_id, expr, registry, ViewTree::set_on_focus);
    }
    if let Some(expr) = &node.on_blur {
        bind_action_slot(tree, node_id, expr, registry, ViewTree::set_on_blur);
    }
    if let Some(expr) = &node.on_pointer_down {
        bind_pointer_slot(tree, node_id, expr, registry, ViewTree::set_on_pointer_down);
    }
    if let Some(expr) = &node.on_pointer_up {
        bind_pointer_slot(tree, node_id, expr, registry, ViewTree::set_on_pointer_up);
    }
    if let Some(expr) = &node.on_pointer_move {
        bind_pointer_slot(tree, node_id, expr, registry, ViewTree::set_on_pointer_move);
    }
    if let Some(expr) = &node.on_context_menu {
        bind_pointer_slot(tree, node_id, expr, registry, ViewTree::set_on_context_menu);
    }
    if let Some(expr) = &node.on_wheel {
        bind_wheel_slot(tree, node_id, expr, registry);
    }
    if let Some(expr) = &node.on_swipe {
        bind_swipe_slot(tree, node_id, expr, registry);
    }
    if let Some(expr) = &node.on_pinch {
        bind_pinch_slot(tree, node_id, expr, registry);
    }
    if let Some(expr) = &node.on_long_press {
        bind_long_press_slot(tree, node_id, expr, registry);
    }
    if let Some(expr) = &node.on_scroll {
        bind_action_slot(tree, node_id, expr, registry, ViewTree::set_on_scroll);
    }
    if let Some(expr) = &node.on_submit {
        bind_action_slot(tree, node_id, expr, registry, ViewTree::set_on_submit);
    }
    if let Some(expr) = &node.on_reset {
        bind_action_slot(tree, node_id, expr, registry, ViewTree::set_on_reset);
    }
}

fn bind_two_way_value_slot(
    tree: &mut ViewTree,
    node_id: NodeId,
    bind_val_expr: &TemplateExpr,
    bind_read_text: bool,
    registry: &RegistryRef,
) {
    let Some(dyn_sig) = resolve_signal_from_expr(bind_val_expr, registry.as_ref()) else {
        return;
    };
    if bind_read_text {
        let sig_read = dyn_sig.clone();
        tree.bind_dynamic_text(
            node_id,
            Box::new(move || {
                let raw = sig_read.get().to_string();
                krui_style::sanitize_untrusted_text(&raw)
            }),
        );
    }
    tree.set_on_input(node_id, move |val: String| {
        let _ = dyn_sig.set(Value::Str(val));
    });
}

fn resolve_string_handler(
    expr: &TemplateExpr,
    registry: &RegistryRef,
) -> Option<krui_core::DynInputHandler> {
    if let Value::InputHandler(handler) = eval_template_expr(expr, registry.as_ref()) {
        return Some(handler);
    }
    if let Some(dyn_sig) = resolve_signal_from_expr(expr, registry.as_ref()) {
        return Some(krui_core::DynInputHandler(Rc::new(move |val: String| {
            let _ = dyn_sig.set(Value::Str(val));
        })));
    }
    match expr {
        TemplateExpr::Path(segs) if segs.len() >= 2 => {
            let joined = segs.join(".");
            let reg = registry.clone();
            Some(krui_core::DynInputHandler(Rc::new(move |val: String| {
                call_string_method_with_fallback(reg.as_ref(), &joined, &[], val);
            })))
        }
        TemplateExpr::Call {
            receiver,
            method,
            args,
        } => {
            let mut full = receiver.join(".");
            if !full.is_empty() {
                full.push('.');
            }
            full.push_str(method);
            let args_ast = args.clone();
            let reg = registry.clone();
            Some(krui_core::DynInputHandler(Rc::new(move |val: String| {
                let prefix: Vec<Value> = args_ast
                    .iter()
                    .map(|a| eval_template_expr(a, reg.as_ref()))
                    .collect();
                call_string_method_with_fallback(reg.as_ref(), &full, &prefix, val);
            })))
        }
        _ => None,
    }
}

fn call_string_method_with_fallback(
    reg: &dyn krui_core::Registry,
    method_name: &str,
    prefix: &[Value],
    val: String,
) {
    let mut with_payload = prefix.to_vec();
    with_payload.push(Value::Str(val));
    if matches!(
        reg.call(method_name, &with_payload),
        Err(krui_core::CallError::ArityMismatch { expected, .. }) if expected == prefix.len()
    ) {
        let _ = reg.call(method_name, prefix);
    }
}
