//! Thin `syn`/`ComponentSpec` adapter over the shared `krui-htmlx-parser` crate.

use crate::struct_analyze::{ComponentSpec, FieldRole};
use proc_macro2::Span;

pub(crate) use krui_htmlx_parser::{
    BinOp, ComponentIr, ElementIr, EventArg, EventBinding, Expr, FieldValidator, ParsedTemplate,
    TemplateNode, TextPart, TwoWayBindKind, is_standard_html_tag, is_valid_custom_tag,
};

struct SpecValidator<'a> {
    spec: &'a ComponentSpec,
}

impl FieldValidator for SpecValidator<'_> {
    fn validate_expr_root(&self, root: &str) -> Result<(), String> {
        let Some(field) = self.spec.find_field(root) else {
            return Err(format!(
                "unknown field or loop variable `{root}` in `.htmlx` expression for `{}`",
                self.spec.ident
            ));
        };
        match field.role {
            FieldRole::NodeRef => Err(format!(
                "`NodeRef` field `{root}` is a write-only command handle and cannot be read in `.htmlx` expressions"
            )),
            FieldRole::StylesheetSlot => Err(format!(
                "`StylesheetSlot` field `{root}` is a write-only stylesheet handle and cannot be read in `.htmlx` expressions"
            )),
            _ => Ok(()),
        }
    }

    fn validate_node_ref(&self, name: &str) -> Result<(), String> {
        let Some(field) = self.spec.find_field(name) else {
            return Err(format!(
                "unknown field `{name}` in `ref=\"{name}\"` for `{}`",
                self.spec.ident
            ));
        };
        if !matches!(field.role, FieldRole::NodeRef) {
            return Err(format!(
                "`ref=\"{name}\"` requires `{name}` to have type `NodeRef`"
            ));
        }
        Ok(())
    }

    fn validate_bind_root(&self, bind_prop: &str, root: &str) -> Result<(), String> {
        let Some(field) = self.spec.find_field(root) else {
            return Err(format!("unknown field `{root}` in `bind:{bind_prop}`"));
        };
        if !matches!(field.role, FieldRole::Local) {
            let role_name = match field.role {
                FieldRole::Prop { .. } => "Prop",
                FieldRole::Emit { .. } => "Emit",
                FieldRole::Use { .. } => "Use",
                FieldRole::Job { .. } => "Job",
                FieldRole::NodeRef => "NodeRef",
                FieldRole::StylesheetSlot => "StylesheetSlot",
                FieldRole::Local => "Local",
            };
            return Err(format!(
                "`bind:{bind_prop}` target `{root}` must be a local field, not `{role_name}`"
            ));
        }
        Ok(())
    }
}

pub(crate) fn parse_htmlx(
    src: &str,
    span: Span,
    spec: &ComponentSpec,
) -> syn::Result<ParsedTemplate> {
    let validator = SpecValidator { spec };
    krui_htmlx_parser::parse_htmlx_with_validator(src, &validator)
        .map_err(|err| syn::Error::new(span, err.message))
}
