//! Untyped loop-variable expression validation helpers shared by `preflight` and `preflight_slots`.

use crate::eval::{validate_template_expr, EvalError};
use krui_compiler::{CompileError, TemplateExpr};
use krui_core::{Registry, Value};

pub(crate) fn expr_uses_untyped_var(expr: &TemplateExpr, untyped_vars: &[&str]) -> bool {
    if untyped_vars.is_empty() {
        return false;
    }
    match expr {
        TemplateExpr::Path(segs) => segs
            .first()
            .is_some_and(|h| untyped_vars.contains(&h.as_str())),
        TemplateExpr::EnumVariant(_) | TemplateExpr::Literal(_) => false,
        TemplateExpr::Unary { expr: inner, .. } => expr_uses_untyped_var(inner, untyped_vars),
        TemplateExpr::Binary { left, right, .. } => {
            expr_uses_untyped_var(left, untyped_vars) || expr_uses_untyped_var(right, untyped_vars)
        }
        TemplateExpr::Call { receiver, args, .. } => {
            receiver
                .first()
                .is_some_and(|h| untyped_vars.contains(&h.as_str()))
                || args.iter().any(|a| expr_uses_untyped_var(a, untyped_vars))
        }
        TemplateExpr::InlineClosure { .. } => false,
    }
}

pub(crate) fn validate_outer_subexprs_when_untyped(
    expr: &TemplateExpr,
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
) -> Result<(), CompileError> {
    if !expr_uses_untyped_var(expr, untyped_vars) {
        let _ =
            validate_template_expr(expr, registry).map_err(|e| to_compile_err(e, source_path))?;
        return Ok(());
    }
    match expr {
        TemplateExpr::Unary { expr: inner, .. } => {
            validate_outer_subexprs_when_untyped(inner, registry, untyped_vars, source_path)
        }
        TemplateExpr::Binary { left, right, .. } => {
            validate_outer_subexprs_when_untyped(left, registry, untyped_vars, source_path)?;
            validate_outer_subexprs_when_untyped(right, registry, untyped_vars, source_path)
        }
        TemplateExpr::Call { args, .. } => {
            for a in args {
                validate_outer_subexprs_when_untyped(a, registry, untyped_vars, source_path)?;
            }
            Ok(())
        }
        TemplateExpr::Path(_)
        | TemplateExpr::EnumVariant(_)
        | TemplateExpr::Literal(_)
        | TemplateExpr::InlineClosure { .. } => Ok(()),
    }
}

pub(crate) fn validate_any_expr(
    expr: &TemplateExpr,
    registry: &dyn Registry,
    untyped_vars: &[&str],
    source_path: Option<&std::path::Path>,
) -> Result<Option<Value>, CompileError> {
    if expr_uses_untyped_var(expr, untyped_vars) {
        validate_outer_subexprs_when_untyped(expr, registry, untyped_vars, source_path)?;
        Ok(None)
    } else {
        validate_template_expr(expr, registry)
            .map(Some)
            .map_err(|e| to_compile_err(e, source_path))
    }
}

pub(crate) fn to_compile_err(
    err: EvalError,
    source_path: Option<&std::path::Path>,
) -> CompileError {
    let mut ce = CompileError::new(1, 1, err.to_string());
    if let Some(p) = source_path {
        ce = ce.with_file(p.to_path_buf());
    }
    ce
}
