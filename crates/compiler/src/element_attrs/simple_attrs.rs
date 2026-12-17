//! Standalone HTML attribute parsers (`id`, `class`, `aria-label`, bool flags, `style:*`, `use:*`,
//! `animate:flip`, `selectable`, layout dim shorthands, and interpolated-part helpers).

use crate::html::AttrSyntax;
use crate::interpolation::{
    is_valid_rust_ident, parse_interpolated_text_strict, require_unquoted_braced_template_expr,
};
use crate::ir::CompiledDirective;
use crate::{CompileError, CompiledBoolAttr, CompiledTextPart};
use krui_style::UserSelect;

pub(super) fn parse_id_attr(
    source: &str,
    v: &str,
    attr_offset: usize,
    out_id: &mut Option<String>,
) -> Result<(), CompileError> {
    if v.contains('{') || v.contains('}') {
        return Err(CompileError::at_offset(
            source,
            attr_offset,
            "`id` attribute must be a static string; dynamic `{...}` bindings are not allowed on `id`",
        ));
    }
    *out_id = Some(v.to_string());
    Ok(())
}

pub(super) fn parse_class_attr(
    source: &str,
    v: &str,
    attr_offset: usize,
    out_classes: &mut Vec<String>,
    out_class_parts: &mut Vec<CompiledTextPart>,
) -> Result<(), CompileError> {
    let parts = parse_interpolated_text_strict(source, attr_offset, v)?;
    *out_classes = collect_static_classes(&parts);
    *out_class_parts = parts;
    Ok(())
}

fn collect_static_classes(parts: &[CompiledTextPart]) -> Vec<String> {
    let mut static_classes = Vec::new();
    let mut cur = String::new();
    let mut has_dyn = false;
    for part in parts {
        match part {
            CompiledTextPart::Dynamic { .. } => {
                has_dyn = true;
                cur.clear();
            }
            CompiledTextPart::Static(s) => {
                for ch in s.chars() {
                    if ch.is_ascii_whitespace() {
                        if !has_dyn && !cur.is_empty() {
                            static_classes.push(std::mem::take(&mut cur));
                        }
                        cur.clear();
                        has_dyn = false;
                    } else if !has_dyn {
                        cur.push(ch);
                    }
                }
            }
        }
    }
    if !has_dyn && !cur.is_empty() {
        static_classes.push(cur);
    }
    static_classes
}

pub(super) fn normalize_html_dim_attr(
    k: &str,
    v: &str,
    attr_offset: usize,
    out_html_layout_attrs: &mut Vec<(String, String, usize)>,
) {
    let raw_v = v.trim();
    let normalized = if raw_v != "0" && raw_v.parse::<f32>().is_ok() {
        format!("{raw_v}px")
    } else {
        raw_v.to_string()
    };
    out_html_layout_attrs.push((k.to_string(), normalized, attr_offset));
}

pub(super) fn parse_style_directive_attr(
    source: &str,
    k: &str,
    v: &str,
    syntax: AttrSyntax,
    attr_offset: usize,
    out_style_directives: &mut Vec<(String, String, usize)>,
) -> Result<bool, CompileError> {
    let Some(raw_prop) = k.strip_prefix("style:") else {
        return Ok(false);
    };
    let valid_prop = !raw_prop.is_empty()
        && raw_prop
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !valid_prop {
        return Err(CompileError::at_offset(
            source,
            attr_offset,
            format!("Invalid CSS property name in style directive `{k}`"),
        ));
    }
    let _ = require_unquoted_braced_template_expr(source, attr_offset, k, v, syntax)?;
    out_style_directives.push((
        raw_prop.to_ascii_lowercase(),
        v.trim().to_string(),
        attr_offset,
    ));
    Ok(true)
}

pub(super) fn parse_use_directive_attr(
    source: &str,
    k: &str,
    v: &str,
    syntax: AttrSyntax,
    attr_offset: usize,
) -> Result<Option<CompiledDirective>, CompileError> {
    let Some(action_name) = k.strip_prefix("use:") else {
        return Ok(None);
    };
    if !is_valid_rust_ident(action_name) {
        return Err(CompileError::at_offset(
            source,
            attr_offset,
            format!("Invalid directive action name in `{k}`; expected a Rust identifier"),
        ));
    }
    let directive = match syntax {
        AttrSyntax::BareBool => CompiledDirective {
            name: action_name.to_string(),
            raw_expr: None,
            expr: None,
        },
        AttrSyntax::Braced => {
            let (raw, expr) =
                require_unquoted_braced_template_expr(source, attr_offset, k, v, syntax)?;
            CompiledDirective {
                name: action_name.to_string(),
                raw_expr: Some(raw),
                expr: Some(expr),
            }
        }
        AttrSyntax::Quoted => {
            return Err(CompileError::at_offset(
                source,
                attr_offset,
                format!(
                    "Directive `{k}` cannot use a quoted string value; use `{k}` or `{k}={{expr}}`"
                ),
            ));
        }
    };
    Ok(Some(directive))
}

pub(super) fn parse_animate_directive_attr(
    source: &str,
    k: &str,
    syntax: AttrSyntax,
    attr_offset: usize,
) -> Result<Option<usize>, CompileError> {
    let Some(anim_name) = k.strip_prefix("animate:") else {
        return Ok(None);
    };
    if anim_name != "flip" {
        return Err(CompileError::at_offset(
            source,
            attr_offset,
            format!("Unsupported animation directive `{k}`; only `animate:flip` is supported"),
        ));
    }
    if syntax != AttrSyntax::BareBool {
        return Err(CompileError::at_offset(
            source,
            attr_offset,
            "`animate:flip` does not take an attribute value; write bare `animate:flip`",
        ));
    }
    Ok(Some(attr_offset))
}

pub(super) fn parse_aria_label_attr(
    source: &str,
    v: &str,
    attr_offset: usize,
    out_aria_label: &mut Option<String>,
    out_aria_label_parts: &mut Vec<CompiledTextPart>,
) -> Result<(), CompileError> {
    let parts = parse_interpolated_text_strict(source, attr_offset, v)?;
    if parts
        .iter()
        .all(|p| matches!(p, CompiledTextPart::Static(_)))
    {
        let mut combined = String::new();
        for p in &parts {
            if let CompiledTextPart::Static(s) = p {
                combined.push_str(s);
            }
        }
        *out_aria_label = Some(combined);
    }
    *out_aria_label_parts = parts;
    Ok(())
}

pub(crate) fn parse_bool_attr(
    source: &str,
    attr_offset: usize,
    attr_name: &str,
    syntax: AttrSyntax,
    v: &str,
) -> Result<CompiledBoolAttr, CompileError> {
    let trimmed = v.trim();
    match syntax {
        AttrSyntax::BareBool => Ok(CompiledBoolAttr::Static(true)),
        AttrSyntax::Braced => {
            let (raw, expr) =
                require_unquoted_braced_template_expr(source, attr_offset, attr_name, v, syntax)?;
            Ok(CompiledBoolAttr::Dynamic { raw, expr })
        }
        AttrSyntax::Quoted => {
            if trimmed.contains('{') || trimmed.contains('}') {
                return Err(CompileError::at_offset(
                    source,
                    attr_offset,
                    format!(
                        "Mixed quoted binding `{attr_name}=\"{v}\"` is forbidden; use unquoted `{attr_name}={trimmed}`"
                    ),
                ));
            }
            if trimmed.is_empty()
                || trimmed.eq_ignore_ascii_case("true")
                || trimmed.eq_ignore_ascii_case(attr_name)
            {
                Ok(CompiledBoolAttr::Static(true))
            } else if trimmed.eq_ignore_ascii_case("false") {
                Ok(CompiledBoolAttr::Static(false))
            } else {
                Err(CompileError::at_offset(
                    source,
                    attr_offset,
                    format!("Invalid `{attr_name}` attribute value `{v}`"),
                ))
            }
        }
    }
}

pub(super) fn parse_selectable_attr(
    source: &str,
    attr_offset: usize,
    v: &str,
) -> Result<UserSelect, CompileError> {
    match v.trim().to_ascii_lowercase().as_str() {
        "" | "true" | "text" => Ok(UserSelect::Text),
        "all" => Ok(UserSelect::All),
        "false" | "none" => Ok(UserSelect::None),
        other => Err(CompileError::at_offset(
            source,
            attr_offset,
            format!("Invalid `selectable` attribute value `{other}`; expected `true`, `false`, `text`, `all`, or `none`"),
        )),
    }
}

pub(super) fn collapse_static_parts(parts: &[CompiledTextPart]) -> Option<String> {
    let mut out = String::new();
    for p in parts {
        match p {
            CompiledTextPart::Static(s) => out.push_str(s),
            CompiledTextPart::Dynamic { .. } => return None,
        }
    }
    Some(out)
}
