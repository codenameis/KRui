//! Element attribute parsing (`ParsedElementAttrs`, `parse_element_attributes`) for `.krui` nodes.

use crate::control_attrs::{
    apply_control_or_state_attr, apply_input_type_attr, ExtractedSelectSpec,
};
use crate::expr::{parse_template_expr, TemplateExpr};
use crate::html::{AttrSyntax, RawAttr, RawHtmlNode};
use crate::interpolation::{
    ensure_no_pure_braced_in_quotes, is_valid_rust_ident, parse_event_or_closure_expr,
    parse_interpolated_text_strict, require_unquoted_braced_template_expr,
};
use crate::ir::{
    CompiledAttrBinding, CompiledDirective, CompiledDynamicSelectOption, CompiledSelectChild,
    CompiledSelectFor,
};
use crate::{
    CompileError, CompiledBoolAttr, CompiledButtonType, CompiledInputType, CompiledSelectOption,
    CompiledTextPart, HtmlTag,
};
use krui_style::UserSelect;

#[derive(Default)]
pub(crate) struct ParsedElementAttrs {
    pub(crate) id: Option<String>,
    pub(crate) classes: Vec<String>,
    pub(crate) class_parts: Vec<CompiledTextPart>,
    pub(crate) inline_style_raw: Option<(String, usize)>,
    pub(crate) on_click: Option<TemplateExpr>,
    pub(crate) on_focus: Option<TemplateExpr>,
    pub(crate) on_blur: Option<TemplateExpr>,
    pub(crate) on_pointer_down: Option<TemplateExpr>,
    pub(crate) on_pointer_up: Option<TemplateExpr>,
    pub(crate) on_pointer_move: Option<TemplateExpr>,
    pub(crate) on_context_menu: Option<TemplateExpr>,
    pub(crate) on_wheel: Option<TemplateExpr>,
    pub(crate) on_swipe: Option<TemplateExpr>,
    pub(crate) on_pinch: Option<TemplateExpr>,
    pub(crate) on_long_press: Option<TemplateExpr>,
    pub(crate) on_scroll: Option<TemplateExpr>,
    pub(crate) on_input: Option<TemplateExpr>,
    pub(crate) on_change: Option<TemplateExpr>,
    pub(crate) on_keydown: Option<TemplateExpr>,
    pub(crate) on_submit: Option<TemplateExpr>,
    pub(crate) on_reset: Option<TemplateExpr>,
    pub(crate) bind_value: Option<TemplateExpr>,
    pub(crate) canvas_draw: Option<TemplateExpr>,
    pub(crate) input_type: CompiledInputType,
    pub(crate) button_type: CompiledButtonType,
    pub(crate) is_secret_input: bool,
    pub(crate) aria_label: Option<String>,
    pub(crate) aria_label_parts: Vec<CompiledTextPart>,
    pub(crate) title_parts: Vec<CompiledTextPart>,
    pub(crate) media: crate::media_attrs::ParsedMediaAttrs,
    pub(crate) value_attr: Option<(String, usize)>,
    pub(crate) placeholder_attr: Option<(String, usize)>,
    pub(crate) disabled_attr: Option<CompiledBoolAttr>,
    pub(crate) required_attr: Option<CompiledBoolAttr>,
    pub(crate) checked_attr: Option<CompiledBoolAttr>,
    pub(crate) selected_attr: Option<bool>,
    pub(crate) bind_checked: Option<TemplateExpr>,
    pub(crate) label_for: Option<String>,
    pub(crate) control_name: Option<String>,
    pub(crate) range_min: Option<f32>,
    pub(crate) range_max: Option<f32>,
    pub(crate) range_step: Option<f32>,
    pub(crate) range_bounds: Option<(f32, f32, f32)>,
    pub(crate) selectable_attr: Option<UserSelect>,
    pub(crate) html_layout_attrs: Vec<(String, String, usize)>,
    pub(crate) style_directives: Vec<(String, String, usize)>,
    pub(crate) directives: Vec<CompiledDirective>,
    pub(crate) animate_flip: Option<usize>,
    pub(crate) static_attrs: Vec<(String, String)>,
    pub(crate) dynamic_attrs: Vec<CompiledAttrBinding>,
}

pub(crate) fn parse_element_attributes(
    source: &str,
    tag: HtmlTag,
    attributes: &[RawAttr],
) -> Result<ParsedElementAttrs, CompileError> {
    let mut out = ParsedElementAttrs::default();
    let mut explicit_value_offset: Option<usize> = None;
    for (k, v, syntax, attr_offset) in attributes {
        apply_single_element_attr(
            source,
            tag,
            k,
            v,
            *syntax,
            *attr_offset,
            &mut explicit_value_offset,
            &mut out,
        )?;
    }
    if out.bind_value.is_some() {
        if let Some(val_off) = explicit_value_offset {
            return Err(CompileError::at_offset(
                source,
                val_off,
                "Cannot specify both `bind:value` and `value` on the same `<input>` element",
            ));
        }
    }
    if out.input_type == CompiledInputType::Range
        || out.range_min.is_some()
        || out.range_max.is_some()
        || out.range_step.is_some()
    {
        let min_v = out.range_min.unwrap_or(0.0);
        let max_v = out.range_max.unwrap_or(100.0).max(min_v);
        let step_v = out.range_step.unwrap_or(1.0).max(0.000_001);
        out.range_bounds = Some((min_v, max_v, step_v));
    }
    crate::media_attrs::finalize_media_attrs(source, tag, attributes, &mut out)?;
    Ok(out)
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn apply_single_element_attr(
    source: &str,
    tag: HtmlTag,
    k: &str,
    v: &str,
    syntax: AttrSyntax,
    attr_offset: usize,
    explicit_value_offset: &mut Option<usize>,
    out: &mut ParsedElementAttrs,
) -> Result<(), CompileError> {
    if apply_event_or_binding_attr(source, k, v, syntax, attr_offset, out)?
        || apply_style_directive_attr(source, k, v, syntax, attr_offset, out)?
        || apply_use_or_animate_directive_attr(source, k, v, syntax, attr_offset, out)?
    {
        return Ok(());
    }
    ensure_no_pure_braced_in_quotes(source, attr_offset, k, v, syntax)?;
    if apply_control_or_state_attr(source, tag, k, v, syntax, attr_offset, out)?
        || crate::media_attrs::apply_media_attr(source, tag, k, v, attr_offset, out)?
    {
        return Ok(());
    }
    match k {
        "id" => apply_id_attr(source, v, attr_offset, out)?,
        "class" => apply_class_attr(source, v, attr_offset, out)?,
        "style" => out.inline_style_raw = Some((v.to_string(), attr_offset)),
        "type" => apply_input_type_attr(source, tag, v, attr_offset, out)?,
        "aria-label" => apply_aria_label_attr(source, v, attr_offset, out)?,
        "title" => {
            out.title_parts = parse_interpolated_text_strict(source, attr_offset, v)?;
        }
        "href" if tag == HtmlTag::A => {
            out.media.link_href = parse_interpolated_text_strict(source, attr_offset, v)?;
        }
        "value" => {
            *explicit_value_offset = Some(attr_offset);
            if out.value_attr.is_none() {
                out.value_attr = Some((v.to_string(), attr_offset));
            }
        }
        "placeholder" => out.placeholder_attr = Some((v.to_string(), attr_offset)),
        "selectable" => out.selectable_attr = Some(parse_selectable_attr(source, attr_offset, v)?),
        "dir" => out.html_layout_attrs.push((
            "text-direction".to_string(),
            v.trim().to_ascii_lowercase(),
            attr_offset,
        )),
        "direction" => out.html_layout_attrs.push((
            "flex-direction".to_string(),
            v.trim().to_ascii_lowercase(),
            attr_offset,
        )),
        "width" | "height" | "gap" => apply_html_dim_attr(k, v, attr_offset, out),
        other => {
            if !crate::control_attrs::apply_extra_html5_attr(
                source,
                attr_offset,
                k,
                v,
                syntax,
                out,
            )? {
                return Err(CompileError::at_offset(
                    source,
                    attr_offset,
                    format!("Unknown HTML attribute `{other}` on `<{}>`", tag.as_str()),
                ));
            }
        }
    }
    crate::control_attrs::record_static_attr_for_selector(k, v, out);
    Ok(())
}

fn apply_id_attr(
    source: &str,
    v: &str,
    attr_offset: usize,
    out: &mut ParsedElementAttrs,
) -> Result<(), CompileError> {
    if v.contains('{') || v.contains('}') {
        return Err(CompileError::at_offset(
            source,
            attr_offset,
            "`id` attribute must be a static string; dynamic `{...}` bindings are not allowed on `id`",
        ));
    }
    out.id = Some(v.to_string());
    Ok(())
}

fn apply_class_attr(
    source: &str,
    v: &str,
    attr_offset: usize,
    out: &mut ParsedElementAttrs,
) -> Result<(), CompileError> {
    let parts = parse_interpolated_text_strict(source, attr_offset, v)?;
    out.classes = collect_static_classes(&parts);
    out.class_parts = parts;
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

fn apply_html_dim_attr(k: &str, v: &str, attr_offset: usize, out: &mut ParsedElementAttrs) {
    let raw_v = v.trim();
    let normalized = if raw_v != "0" && raw_v.parse::<f32>().is_ok() {
        format!("{raw_v}px")
    } else {
        raw_v.to_string()
    };
    out.html_layout_attrs
        .push((k.to_string(), normalized, attr_offset));
}

fn apply_event_or_binding_attr(
    source: &str,
    k: &str,
    v: &str,
    syntax: AttrSyntax,
    attr_offset: usize,
    out: &mut ParsedElementAttrs,
) -> Result<bool, CompileError> {
    if k.starts_with("on:") {
        let suggested = k.strip_prefix("on:").unwrap_or("");
        return Err(CompileError::at_offset(
            source,
            attr_offset,
            format!(
                "Legacy event attribute `{k}` is removed; use lowercase `on{suggested}={{...}}`"
            ),
        ));
    }
    if matches!(
        k,
        "bind-value" | "bind_value" | "bind-checked" | "bind_checked"
    ) {
        let canonical = if k.contains("value") {
            "bind:value"
        } else {
            "bind:checked"
        };
        return Err(CompileError::at_offset(
            source,
            attr_offset,
            format!("Legacy binding syntax `{k}` is removed; use `{canonical}={{...}}`"),
        ));
    }
    if let Some(slot) = match k {
        "onclick" => Some(&mut out.on_click),
        "onfocus" => Some(&mut out.on_focus),
        "onblur" => Some(&mut out.on_blur),
        "onpointerdown" => Some(&mut out.on_pointer_down),
        "onpointerup" => Some(&mut out.on_pointer_up),
        "onpointermove" => Some(&mut out.on_pointer_move),
        "oncontextmenu" => Some(&mut out.on_context_menu),
        "onwheel" => Some(&mut out.on_wheel),
        "onswipe" => Some(&mut out.on_swipe),
        "onpinch" => Some(&mut out.on_pinch),
        "onlongpress" => Some(&mut out.on_long_press),
        "onscroll" => Some(&mut out.on_scroll),
        "oninput" => Some(&mut out.on_input),
        "onchange" => Some(&mut out.on_change),
        "onkeydown" => Some(&mut out.on_keydown),
        "onsubmit" => Some(&mut out.on_submit),
        "onreset" => Some(&mut out.on_reset),
        "ondraw" | "draw" => Some(&mut out.canvas_draw),
        _ => None,
    } {
        *slot = Some(parse_event_or_closure_expr(
            source,
            attr_offset,
            k,
            v,
            syntax,
        )?);
        return Ok(true);
    }
    match k {
        "bind:value" => {
            let (sig, ast) =
                require_unquoted_braced_template_expr(source, attr_offset, k, v, syntax)?;
            out.value_attr = Some((format!("{{{sig}}}"), attr_offset));
            out.bind_value = Some(ast);
        }
        "bind:checked" => {
            let (raw, expr) =
                require_unquoted_braced_template_expr(source, attr_offset, k, v, syntax)?;
            out.checked_attr = Some(CompiledBoolAttr::Dynamic {
                raw,
                expr: expr.clone(),
            });
            out.bind_checked = Some(expr);
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn apply_style_directive_attr(
    source: &str,
    k: &str,
    v: &str,
    syntax: AttrSyntax,
    attr_offset: usize,
    out: &mut ParsedElementAttrs,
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
    out.style_directives.push((
        raw_prop.to_ascii_lowercase(),
        v.trim().to_string(),
        attr_offset,
    ));
    Ok(true)
}

fn apply_use_or_animate_directive_attr(
    source: &str,
    k: &str,
    v: &str,
    syntax: AttrSyntax,
    attr_offset: usize,
    out: &mut ParsedElementAttrs,
) -> Result<bool, CompileError> {
    if let Some(action_name) = k.strip_prefix("use:") {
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
        out.directives.push(directive);
        return Ok(true);
    }
    if let Some(anim_name) = k.strip_prefix("animate:") {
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
        out.animate_flip = Some(attr_offset);
        return Ok(true);
    }
    Ok(false)
}

fn apply_aria_label_attr(
    source: &str,
    v: &str,
    attr_offset: usize,
    out: &mut ParsedElementAttrs,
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
        out.aria_label = Some(combined);
    }
    out.aria_label_parts = parts;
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

fn parse_selectable_attr(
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

pub(crate) fn extract_select_options(
    source: &str,
    tag: HtmlTag,
    tag_offset: usize,
    raw_children: &mut Vec<RawHtmlNode>,
) -> Result<ExtractedSelectSpec, CompileError> {
    if tag == HtmlTag::Option {
        return Err(CompileError::at_offset(
            source,
            tag_offset,
            "`<option>` is only valid as a direct child of `<select>`",
        ));
    }
    if tag != HtmlTag::Select {
        return Ok((Vec::new(), Vec::new()));
    }
    let mut static_options = Vec::with_capacity(raw_children.len());
    let mut select_children = Vec::with_capacity(raw_children.len());
    let mut has_dynamic = false;
    for ch in raw_children.drain(..) {
        if push_select_child(source, ch, &mut static_options, &mut select_children)? {
            has_dynamic = true;
        }
    }
    if !has_dynamic {
        select_children.clear();
    }
    Ok((static_options, select_children))
}

fn push_select_child(
    source: &str,
    ch: RawHtmlNode,
    static_options: &mut Vec<CompiledSelectOption>,
    select_children: &mut Vec<CompiledSelectChild>,
) -> Result<bool, CompileError> {
    match ch {
        node @ RawHtmlNode::Element {
            tag: HtmlTag::Option,
            ..
        } => {
            let (dyn_opt, static_opt) = parse_select_option_node(source, node)?;
            let is_dyn = match static_opt {
                Some(st) => {
                    static_options.push(st);
                    false
                }
                None => true,
            };
            select_children.push(CompiledSelectChild::Option(dyn_opt));
            Ok(is_dyn)
        }
        RawHtmlNode::For {
            tag_offset: for_off,
            item_var,
            list_expr,
            key_expr,
            body,
            empty_body,
            ..
        } => {
            select_children.push(CompiledSelectChild::For(parse_select_for_child(
                source,
                for_off,
                (item_var, list_expr, key_expr),
                body,
                empty_body,
            )?));
            Ok(true)
        }
        other => Err(CompileError::at_offset(
            source,
            raw_node_offset(&other),
            "`<select>` may only contain `<option>` or `<for>` elements",
        )),
    }
}

fn parse_select_for_child(
    source: &str,
    for_off: usize,
    (item_var, list_expr, key_expr): (String, String, String),
    body: Vec<RawHtmlNode>,
    empty_body: Vec<RawHtmlNode>,
) -> Result<CompiledSelectFor, CompileError> {
    if !empty_body.is_empty() {
        return Err(CompileError::at_offset(
            source,
            for_off,
            "`<empty>` is not supported inside `<select><for>`",
        ));
    }
    let list = parse_template_expr(source, for_off, &list_expr)?;
    let key = parse_template_expr(source, for_off, &key_expr)?;
    let mut options = Vec::with_capacity(body.len());
    for bnode in body {
        let (dopt, _) = parse_select_option_node(source, bnode)?;
        options.push(dopt);
    }
    Ok(CompiledSelectFor {
        item_var,
        list_expr,
        list,
        key_expr,
        key,
        options,
    })
}

fn raw_node_offset(node: &RawHtmlNode) -> usize {
    match node {
        RawHtmlNode::Element { tag_offset: o, .. }
        | RawHtmlNode::If { tag_offset: o, .. }
        | RawHtmlNode::For { tag_offset: o, .. }
        | RawHtmlNode::Slot { tag_offset: o, .. }
        | RawHtmlNode::Component { tag_offset: o, .. } => *o,
        RawHtmlNode::TextRun { offset: o, .. } => *o,
    }
}

fn parse_select_option_node(
    source: &str,
    node: RawHtmlNode,
) -> Result<(CompiledDynamicSelectOption, Option<CompiledSelectOption>), CompileError> {
    let RawHtmlNode::Element {
        tag: HtmlTag::Option,
        attributes,
        text_content,
        text_offset,
        children,
        tag_offset: opt_off,
        ..
    } = node
    else {
        return Err(CompileError::at_offset(
            source,
            raw_node_offset(&node),
            "`<for>` inside `<select>` may only contain `<option>` elements",
        ));
    };
    if !children.is_empty() {
        return Err(CompileError::at_offset(
            source,
            opt_off,
            "`<option>` may only contain plain text, not nested child elements",
        ));
    }
    let opt_attrs = parse_element_attributes(source, HtmlTag::Option, &attributes)?;
    let label_parts = parse_interpolated_text_strict(source, text_offset, text_content.trim())?;
    let value_parts = match opt_attrs.value_attr {
        Some((v, v_off)) => parse_interpolated_text_strict(source, v_off, &v)?,
        None => label_parts.clone(),
    };
    let selected = opt_attrs.selected_attr.unwrap_or(false);
    let static_opt = collapse_static_parts(&value_parts)
        .zip(collapse_static_parts(&label_parts))
        .map(|(value, label)| CompiledSelectOption {
            value,
            label,
            selected,
        });
    Ok((
        CompiledDynamicSelectOption {
            value_parts,
            label_parts,
            selected,
        },
        static_opt,
    ))
}

fn collapse_static_parts(parts: &[CompiledTextPart]) -> Option<String> {
    let mut out = String::new();
    for p in parts {
        match p {
            CompiledTextPart::Static(s) => out.push_str(s),
            CompiledTextPart::Dynamic { .. } => return None,
        }
    }
    Some(out)
}
