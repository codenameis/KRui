//! Lightweight Rust source scanners for `#[derive(Widget/View)]` structs, `#[ui(...)]` attrs,
//! cross-file field declarations, and default seed literals.

use super::{UiPropAttrMeta, strip_literal_quotes};
use crate::workspace_index::SeedLiteral;
use std::collections::BTreeMap;

pub(crate) fn extract_ui_prop_attrs(rs_src: &str) -> BTreeMap<String, UiPropAttrMeta> {
    let mut out = BTreeMap::new();
    let Some(body) = find_component_struct_body(rs_src) else {
        return out;
    };
    let mut pending = UiPropAttrMeta::default();
    let mut in_ui_attr = String::new();
    for raw_line in body.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if !in_ui_attr.is_empty() {
            in_ui_attr.push(' ');
            in_ui_attr.push_str(trimmed);
            if let Some(after) = consume_ui_attr_prefix(&in_ui_attr, &mut pending) {
                let tail = after.trim().to_string();
                in_ui_attr.clear();
                if let Some((field, _)) = parse_struct_field_decl(&tail)
                    && (pending.default_literal.is_some() || pending.two_way_emit.is_some())
                {
                    out.insert(field.to_string(), std::mem::take(&mut pending));
                }
            }
            continue;
        }
        if trimmed.starts_with("#[") {
            let mut rest = trimmed;
            while rest.starts_with("#[") {
                if rest.starts_with("#[ui(") {
                    let Some(after) = consume_ui_attr_prefix(rest, &mut pending) else {
                        in_ui_attr.push_str(rest);
                        rest = "";
                        break;
                    };
                    rest = after.trim_start();
                } else if let Some(close) = find_attr_close_bracket(rest) {
                    rest = rest.get(close + 1..).unwrap_or("").trim_start();
                } else {
                    rest = "";
                    break;
                }
            }
            if !rest.is_empty()
                && let Some((field, _)) = parse_struct_field_decl(rest)
                && (pending.default_literal.is_some() || pending.two_way_emit.is_some())
            {
                out.insert(field.to_string(), std::mem::take(&mut pending));
            }
            continue;
        }
        if let Some((field, _)) = parse_struct_field_decl(trimmed)
            && (pending.default_literal.is_some() || pending.two_way_emit.is_some())
        {
            out.insert(field.to_string(), std::mem::take(&mut pending));
        } else {
            pending = UiPropAttrMeta::default();
        }
    }
    out
}

pub(super) fn find_component_struct_body(src: &str) -> Option<&str> {
    let mut search_from = 0_usize;
    let mut fallback: Option<&str> = None;
    while let Some(rel) = src.get(search_from..).and_then(|s| s.find("struct ")) {
        let idx = search_from + rel + "struct ".len();
        let rest = src.get(idx..).unwrap_or("");
        let name_len = rest
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        let name = rest.get(..name_len).unwrap_or("");
        let after = rest.get(name_len..).unwrap_or("").trim_start();
        if !name.is_empty()
            && after.starts_with('{')
            && let Some(brace_off) = rest.find('{')
            && let Some(body) = slice_balanced_braces(rest.get(brace_off..).unwrap_or(""))
        {
            let prefix_start = src.floor_char_boundary((search_from + rel).saturating_sub(180));
            let prefix = src.get(prefix_start..(search_from + rel)).unwrap_or("");
            if prefix.contains("derive(") && (prefix.contains("Widget") || prefix.contains("View"))
            {
                return Some(body);
            }
            fallback = Some(body);
        }
        search_from = idx + name_len;
    }
    fallback
}

pub(super) fn extract_named_struct_fields(
    src: &str,
    type_name: &str,
) -> Option<Vec<(String, String)>> {
    let needle = format!("struct {type_name}");
    let mut search = 0_usize;
    while let Some(rel) = src.get(search..).and_then(|s| s.find(&needle)) {
        let start = search + rel + needle.len();
        let rest = src.get(start..).unwrap_or("");
        let next = rest.bytes().next();
        if next.is_none_or(|b| b.is_ascii_whitespace() || b == b'{' || b == b'<')
            && let Some(brace_off) = find_struct_open_brace(rest)
            && let Some(body) = slice_balanced_braces(rest.get(brace_off..).unwrap_or(""))
        {
            let fields: Vec<(String, String)> = split_top_level_commas(body)
                .into_iter()
                .filter_map(|item| parse_struct_field_decl(item.trim()))
                .map(|(f, t)| (f.to_string(), t.to_string()))
                .collect();
            return (!fields.is_empty()).then_some(fields);
        }
        search = start;
    }
    None
}

pub(super) fn parse_default_seed_literal(raw: &str) -> Option<SeedLiteral> {
    let clean = raw
        .trim()
        .strip_prefix("String::from(")
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(raw)
        .trim()
        .trim_end_matches(".to_string()")
        .trim_end_matches(".to_owned()")
        .trim_end_matches(".into()")
        .trim();
    if clean == "true" {
        return Some(SeedLiteral::Bool(true));
    }
    if clean == "false" {
        return Some(SeedLiteral::Bool(false));
    }
    if clean == "String::new()" {
        return Some(SeedLiteral::Str(String::new()));
    }
    if let Some(s) = strip_literal_quotes(clean) {
        let unescaped = s
            .replace("\\\"", "\"")
            .replace("\\n", "\n")
            .replace("\\r", "\r")
            .replace("\\t", "\t")
            .replace("\\\\", "\\");
        return Some(SeedLiteral::Str(unescaped));
    }
    let num_buf = clean.replace('_', "");
    let num_clean = strip_numeric_suffix(&num_buf);
    if let Ok(i) = num_clean.parse::<i64>() {
        return Some(SeedLiteral::Int(i));
    }
    if let Ok(f) = num_clean.parse::<f64>()
        && f.is_finite()
    {
        return Some(SeedLiteral::Float(f));
    }
    None
}

fn find_struct_open_brace(after_name: &str) -> Option<usize> {
    let mut angle = 0_usize;
    for (idx, b) in after_name.bytes().enumerate() {
        match b {
            b'<' => angle += 1,
            b'>' => angle = angle.saturating_sub(1),
            b';' | b'(' if angle == 0 => return None,
            b'{' if angle == 0 => return Some(idx),
            _ => {}
        }
    }
    None
}

fn find_attr_close_bracket(segment: &str) -> Option<usize> {
    let mut in_str = false;
    let mut escaped = false;
    for (idx, b) in segment.bytes().enumerate() {
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
        } else if b == b'"' {
            in_str = true;
        } else if b == b']' {
            return Some(idx);
        }
    }
    None
}

fn strip_leading_comments_and_attrs(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        if s.starts_with("//") {
            match s.find('\n') {
                Some(nl) => s = s.get(nl + 1..).unwrap_or(""),
                None => return "",
            }
        } else if s.starts_with("#[") {
            match find_attr_close_bracket(s) {
                Some(close) => s = s.get(close + 1..).unwrap_or(""),
                None => return "",
            }
        } else {
            return s;
        }
    }
}

fn parse_struct_field_decl(trimmed: &str) -> Option<(&str, &str)> {
    let clean = strip_leading_comments_and_attrs(trimmed.trim_end_matches(','));
    if clean.is_empty() {
        return None;
    }
    let (lhs, rhs) = clean.split_once(':')?;
    let field = lhs
        .trim()
        .trim_start_matches("pub(crate) ")
        .trim_start_matches("pub(super) ")
        .trim_start_matches("pub ")
        .trim();
    let ty = rhs.trim();
    (!field.is_empty()
        && field
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !ty.is_empty())
    .then_some((field, ty))
}

fn consume_ui_attr_prefix<'a>(segment: &'a str, out: &mut UiPropAttrMeta) -> Option<&'a str> {
    let open = segment.find("#[ui(")?;
    let close = find_attr_close_bracket(segment.get(open..)?)? + open;
    let inner = segment
        .get(open + "#[ui(".len()..close)?
        .trim_end()
        .strip_suffix(')')?;
    for part in split_top_level_commas(inner) {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if key == "default" {
            out.default_literal = Some(val.to_string());
        } else if key == "two_way" {
            out.two_way_emit = Some(strip_literal_quotes(val).unwrap_or(val).to_string());
        }
    }
    segment.get(close + 1..)
}

fn split_top_level_commas(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0_usize;
    let mut depth = 0_usize;
    let mut in_str = false;
    let mut prev = '\0';
    for (idx, ch) in input.char_indices() {
        if in_str {
            if ch == '"' && prev != '\\' {
                in_str = false;
            }
        } else {
            match ch {
                '"' => in_str = true,
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => {
                    if let Some(slice) = input.get(start..idx) {
                        parts.push(slice.trim());
                    }
                    start = idx + 1;
                }
                _ => {}
            }
        }
        prev = ch;
    }
    if let Some(tail) = input.get(start..)
        && !tail.trim().is_empty()
    {
        parts.push(tail.trim());
    }
    parts
}

fn strip_numeric_suffix(s: &str) -> &str {
    for suf in [
        "usize", "isize", "u128", "i128", "u64", "i64", "u32", "i32", "u16", "i16", "u8", "i8",
        "f64", "f32",
    ] {
        if let Some(head) = s.strip_suffix(suf)
            && !head.is_empty()
        {
            return head;
        }
    }
    s
}

fn slice_balanced_braces(s: &str) -> Option<&str> {
    let mut depth = 0_usize;
    let mut start = None;
    for (idx, ch) in s.char_indices() {
        match ch {
            '{' => {
                if depth == 0 {
                    start = Some(idx + 1);
                }
                depth += 1;
            }
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return s.get(start?..idx);
                }
            }
            _ => {}
        }
    }
    None
}
