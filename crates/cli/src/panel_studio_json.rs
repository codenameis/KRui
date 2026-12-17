//! Zero-dependency JSON encoding for `studioSync` and decoding for `StudioCommand` over `OP_CMD_STUDIO_JSON`.

use crate::panel_json::json_escape;
use krui_preview::{BoxModelGeometry, SelectedNodeDetail, StudioCommand, StudioSnapshot};
use std::collections::HashMap;
use std::fmt::Write as _;

#[derive(Clone, Debug, PartialEq)]
enum JsonVal {
    Str(String),
    Num(f64),
    Bool(bool),
    Null,
}

impl JsonVal {
    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_f32(&self) -> Option<f32> {
        match self {
            Self::Num(n) if n.is_finite() => Some(*n as f32),
            Self::Str(s) => s.trim().parse::<f32>().ok().filter(|v| v.is_finite()),
            _ => None,
        }
    }

    fn as_u32(&self) -> Option<u32> {
        match self {
            Self::Num(n) if n.is_finite() && *n >= 0.0 => Some(n.round() as u32),
            Self::Str(s) => s.trim().parse::<u32>().ok(),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Str(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "1" => Some(true),
                "false" | "0" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }
}

/// Parses an inbound UTF-8 JSON object from `OP_CMD_STUDIO_JSON` into a [`StudioCommand`].
pub fn parse_studio_cmd_json(raw: &str) -> Result<StudioCommand, String> {
    let map = parse_flat_json_object(raw)?;
    let cmd = map
        .get("cmd")
        .and_then(JsonVal::as_str)
        .ok_or_else(|| "Missing `cmd` in studio JSON payload".to_string())?;
    match cmd {
        "requestSync" => Ok(StudioCommand::RequestSync),
        "setPreset" => Ok(StudioCommand::SetPreset {
            slug: req_str(&map, "slug")?,
        }),
        "setCustomSize" => Ok(StudioCommand::SetCustomSize {
            width: req_u32(&map, "width")?,
            height: req_u32(&map, "height")?,
        }),
        "setZoom" => Ok(StudioCommand::SetZoom {
            zoom: req_f32(&map, "zoom")?,
        }),
        "setRenderScale" => Ok(StudioCommand::SetRenderScale {
            scale: req_f32(&map, "scale")?,
        }),
        "pan" => Ok(StudioCommand::Pan {
            dx: req_f32(&map, "dx")?,
            dy: req_f32(&map, "dy")?,
        }),
        "resetView" => Ok(StudioCommand::ResetView),
        "isolate" => Ok(StudioCommand::IsolateComponent {
            name: map
                .get("name")
                .and_then(JsonVal::as_str)
                .map(str::to_string)
                .filter(|s| !s.is_empty()),
        }),
        other => parse_inspector_studio_cmd(other, &map),
    }
}

fn parse_inspector_studio_cmd(
    cmd: &str,
    map: &HashMap<String, JsonVal>,
) -> Result<StudioCommand, String> {
    match cmd {
        "setPickMode" => Ok(StudioCommand::SetPickMode {
            enabled: map
                .get("enabled")
                .and_then(JsonVal::as_bool)
                .unwrap_or(false),
        }),
        "hoverAt" => Ok(StudioCommand::HoverAt {
            x: req_f32(map, "x")?,
            y: req_f32(map, "y")?,
        }),
        "pickAt" => Ok(StudioCommand::PickAt {
            x: req_f32(map, "x")?,
            y: req_f32(map, "y")?,
        }),
        "selectNode" => Ok(StudioCommand::SelectNodePath {
            path_key: map
                .get("pathKey")
                .or_else(|| map.get("path"))
                .and_then(JsonVal::as_str)
                .map(str::to_string)
                .filter(|s| !s.is_empty()),
        }),
        "selectAtSource" => Ok(StudioCommand::SelectAtSource {
            file: map
                .get("file")
                .and_then(JsonVal::as_str)
                .map(str::to_string)
                .filter(|s| !s.is_empty()),
            line: req_u32(map, "line")?,
            column: map
                .get("column")
                .and_then(JsonVal::as_u32)
                .unwrap_or(1)
                .max(1),
        }),
        "mutateField" => Ok(StudioCommand::MutateField {
            path: req_str(map, "path")?,
            kind: req_str(map, "kind")?,
            value: map
                .get("value")
                .map(|v| match v {
                    JsonVal::Str(s) => s.clone(),
                    JsonVal::Num(n) => n.to_string(),
                    JsonVal::Bool(b) => b.to_string(),
                    JsonVal::Null => String::new(),
                })
                .unwrap_or_default(),
        }),
        "pushListItem" => Ok(StudioCommand::PushListItem {
            path: req_str(map, "path")?,
        }),
        "popListItem" => Ok(StudioCommand::PopListItem {
            path: req_str(map, "path")?,
        }),
        "invokeAction" => Ok(StudioCommand::InvokeAction {
            path: req_str(map, "path")?,
        }),
        other => Err(format!("Unknown studio command `{other}`")),
    }
}

/// Formats `snapshot` into `{"kind":"studioSync",...}` UTF-8 JSON for VS Code panel sync.
pub fn format_studio_sync_json(snapshot: &StudioSnapshot) -> String {
    let mut out = String::with_capacity(2048);
    let iso = snapshot.artboard.isolated_component.as_deref().map_or_else(
        || "null".to_string(),
        |s| format!(r#""{}""#, json_escape(s)),
    );
    let diag = snapshot.diagnostic.as_ref().map_or_else(
        || "null".to_string(),
        |d| {
            format!(
                r#"{{"file":"{}","line":{},"column":{},"message":"{}","recovery":{}}}"#,
                json_escape(&d.file),
                d.line,
                d.column,
                json_escape(&d.message),
                d.recovery_active
            )
        },
    );
    let _ = write!(
        out,
        r#"{{"kind":"studioSync","artboard":{{"preset":"{}","width":{},"height":{},"zoom":{:.3},"renderScale":{:.2},"panX":{:.2},"panY":{:.2},"isolated":{}}},"diagnostic":{},"pickMode":{},"reloadCount":{},"stylePatchCount":{},"isSynthetic":{},"components":["#,
        json_escape(&snapshot.artboard.preset.slug()),
        snapshot.artboard.width,
        snapshot.artboard.height,
        finite_f32(snapshot.artboard.zoom),
        finite_f32(snapshot.artboard.render_scale),
        finite_f32(snapshot.artboard.pan_x),
        finite_f32(snapshot.artboard.pan_y),
        iso,
        diag,
        snapshot.pick_mode,
        snapshot.reload_count,
        snapshot.style_patch_count,
        snapshot.is_synthetic,
    );
    append_str_array(&mut out, &snapshot.available_components);
    out.push_str(r#"],"visualTree":["#);
    append_visual_tree(&mut out, snapshot);
    out.push_str(r#"],"selected":"#);
    append_selected_detail(&mut out, snapshot.selected.as_ref());
    out.push_str(r#","fields":["#);
    append_fields(&mut out, snapshot);
    out.push_str(r#"],"actions":["#);
    append_str_array(&mut out, &snapshot.actions);
    out.push_str("]}");
    out
}

fn append_str_array(out: &mut String, items: &[String]) {
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, r#""{}""#, json_escape(item));
    }
}

fn append_call_site_fields(out: &mut String, cs: Option<&krui_compiler::SourceSpan>) {
    let (file, line, col, el, ec) = match cs {
        Some(sp) => (
            opt_str_json(sp.file.as_deref()),
            sp.start_line,
            sp.start_column,
            sp.end_line,
            sp.end_column,
        ),
        None => ("null".to_string(), 0, 0, 0, 0),
    };
    let _ = write!(
        out,
        r#","callSiteFile":{file},"callSiteLine":{line},"callSiteColumn":{col},"callSiteEndLine":{el},"callSiteEndColumn":{ec}"#,
    );
}

fn append_visual_tree(out: &mut String, snapshot: &StudioSnapshot) {
    for (i, row) in snapshot.visual_tree.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let eid = opt_str_json(row.element_id.as_deref());
        let scope = opt_str_json(row.component_scope.as_deref());
        let sfile = opt_str_json(row.source_file.as_deref());
        let _ = write!(
            out,
            r#"{{"pathKey":"{}","tag":"{}","id":{},"depth":{},"line":{},"column":{},"endLine":{},"endColumn":{},"sourceFile":{},"component":{},"selected":{},"hovered":{}"#,
            json_escape(&row.path_key),
            json_escape(&row.tag),
            eid,
            row.depth,
            row.source_line,
            row.source_column,
            row.end_line,
            row.end_column,
            sfile,
            scope,
            row.selected,
            row.hovered
        );
        append_call_site_fields(out, row.call_site.as_ref());
        out.push('}');
    }
}

fn append_selected_detail(out: &mut String, detail: Option<&SelectedNodeDetail>) {
    let Some(d) = detail else {
        out.push_str("null");
        return;
    };
    let eid = opt_str_json(d.element_id.as_deref());
    let scope = opt_str_json(d.component_scope.as_deref());
    let sfile = opt_str_json(d.source_file.as_deref());
    let bm = format_box_model_json(&d.box_model);
    let _ = write!(
        out,
        r#"{{"pathKey":"{}","tag":"{}","id":{},"line":{},"column":{},"endLine":{},"endColumn":{},"sourceFile":{},"component":{}"#,
        json_escape(&d.path_key),
        json_escape(&d.tag),
        eid,
        d.source_line,
        d.source_column,
        d.end_line,
        d.end_column,
        sfile,
        scope,
    );
    append_call_site_fields(out, d.call_site.as_ref());
    out.push_str(r#","classes":["#);
    append_str_array(out, &d.classes);
    out.push_str(r#"],"bindings":["#);
    append_str_array(out, &d.binding_paths);
    let cs = &d.computed_style;
    let _ = write!(
        out,
        r#"],"boxModel":{},"style":{{"display":"{}","flexDirection":"{}","opacity":{:.3},"backgroundRgba":[{},{},{},{}],"textRgba":[{},{},{},{}],"fontSize":{:.1}}}}}"#,
        bm,
        json_escape(&cs.display),
        json_escape(&cs.flex_direction),
        finite_f32(cs.opacity),
        cs.background_rgba[0],
        cs.background_rgba[1],
        cs.background_rgba[2],
        cs.background_rgba[3],
        cs.text_rgba[0],
        cs.text_rgba[1],
        cs.text_rgba[2],
        cs.text_rgba[3],
        finite_f32(cs.font_size),
    );
}

fn format_box_model_json(bm: &BoxModelGeometry) -> String {
    format!(
        r#"{{"content":[{:.1},{:.1},{:.1},{:.1}],"padding":[{:.1},{:.1},{:.1},{:.1}],"border":[{:.1},{:.1},{:.1},{:.1}],"margin":[{:.1},{:.1},{:.1},{:.1}],"paddingEdges":[{:.1},{:.1},{:.1},{:.1}],"borderEdges":[{:.1},{:.1},{:.1},{:.1}],"marginEdges":[{:.1},{:.1},{:.1},{:.1}]}}"#,
        finite_f32(bm.content_rect.0),
        finite_f32(bm.content_rect.1),
        finite_f32(bm.content_rect.2),
        finite_f32(bm.content_rect.3),
        finite_f32(bm.padding_rect.0),
        finite_f32(bm.padding_rect.1),
        finite_f32(bm.padding_rect.2),
        finite_f32(bm.padding_rect.3),
        finite_f32(bm.border_rect.0),
        finite_f32(bm.border_rect.1),
        finite_f32(bm.border_rect.2),
        finite_f32(bm.border_rect.3),
        finite_f32(bm.margin_rect.0),
        finite_f32(bm.margin_rect.1),
        finite_f32(bm.margin_rect.2),
        finite_f32(bm.margin_rect.3),
        finite_f32(bm.padding.0),
        finite_f32(bm.padding.1),
        finite_f32(bm.padding.2),
        finite_f32(bm.padding.3),
        finite_f32(bm.border.0),
        finite_f32(bm.border.1),
        finite_f32(bm.border.2),
        finite_f32(bm.border.3),
        finite_f32(bm.margin.0),
        finite_f32(bm.margin.1),
        finite_f32(bm.margin.2),
        finite_f32(bm.margin.3),
    )
}

fn append_fields(out: &mut String, snapshot: &StudioSnapshot) {
    for (i, f) in snapshot.fields.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let len_json = f
            .list_len
            .map_or_else(|| "null".to_string(), |n| n.to_string());
        let _ = write!(
            out,
            r#"{{"name":"{}","role":"{}","kind":"{}","writable":{},"value":"{}","listLen":{}}}"#,
            json_escape(&f.name),
            json_escape(&f.role),
            json_escape(&f.kind),
            f.writable,
            json_escape(&f.value_display),
            len_json
        );
    }
}

fn opt_str_json(opt: Option<&str>) -> String {
    opt.map_or_else(
        || "null".to_string(),
        |s| format!(r#""{}""#, json_escape(s)),
    )
}

fn req_str(map: &HashMap<String, JsonVal>, key: &str) -> Result<String, String> {
    map.get(key)
        .and_then(JsonVal::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("Missing string field `{key}`"))
}

fn req_f32(map: &HashMap<String, JsonVal>, key: &str) -> Result<f32, String> {
    map.get(key)
        .and_then(JsonVal::as_f32)
        .ok_or_else(|| format!("Missing numeric field `{key}`"))
}

fn req_u32(map: &HashMap<String, JsonVal>, key: &str) -> Result<u32, String> {
    map.get(key)
        .and_then(JsonVal::as_u32)
        .ok_or_else(|| format!("Missing unsigned field `{key}`"))
}

fn finite_f32(v: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

fn parse_flat_json_object(raw: &str) -> Result<HashMap<String, JsonVal>, String> {
    let bytes = raw.as_bytes();
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i) != Some(&b'{') {
        return Err("Expected `{` at start of JSON object".to_string());
    }
    i = skip_ws(bytes, i + 1);
    let mut out = HashMap::new();
    while i < bytes.len() && bytes[i] != b'}' {
        let (key, next_i) = parse_json_string(raw, i)?;
        i = skip_ws(bytes, next_i);
        if bytes.get(i) != Some(&b':') {
            return Err(format!("Expected `:` after key `{key}`"));
        }
        i = skip_ws(bytes, i + 1);
        let (val, after_val) = parse_json_val(raw, i)?;
        out.insert(key, val);
        i = skip_ws(bytes, after_val);
        match bytes.get(i) {
            Some(&b',') => {
                i = skip_ws(bytes, i + 1);
                if bytes.get(i) == Some(&b'}') || i >= bytes.len() {
                    return Err("Trailing `,` in JSON object".to_string());
                }
            }
            Some(&b'}') => break,
            _ => return Err(format!("Expected `,` or `}}` at byte {i}")),
        }
    }
    if bytes.get(i) != Some(&b'}') {
        return Err("Expected closing `}` in JSON object".to_string());
    }
    let end = skip_ws(bytes, i + 1);
    if end != bytes.len() {
        return Err(format!("Unexpected trailing data at byte {end}"));
    }
    Ok(out)
}

fn is_json_delim(bytes: &[u8], idx: usize) -> bool {
    bytes
        .get(idx)
        .is_none_or(|b| matches!(b, b',' | b'}' | b' ' | b'\t' | b'\r' | b'\n'))
}

fn parse_json_val(raw: &str, start: usize) -> Result<(JsonVal, usize), String> {
    let bytes = raw.as_bytes();
    match bytes.get(start) {
        Some(&b'"') => parse_json_string(raw, start).map(|(s, n)| (JsonVal::Str(s), n)),
        Some(_) if raw[start..].starts_with("true") && is_json_delim(bytes, start + 4) => {
            Ok((JsonVal::Bool(true), start + 4))
        }
        Some(_) if raw[start..].starts_with("false") && is_json_delim(bytes, start + 5) => {
            Ok((JsonVal::Bool(false), start + 5))
        }
        Some(_) if raw[start..].starts_with("null") && is_json_delim(bytes, start + 4) => {
            Ok((JsonVal::Null, start + 4))
        }
        Some(&b) if b == b'-' || b.is_ascii_digit() => {
            let mut end = start;
            while end < bytes.len() && !is_json_delim(bytes, end) {
                end += 1;
            }
            let num: f64 = raw[start..end]
                .parse()
                .ok()
                .filter(|v: &f64| v.is_finite())
                .ok_or_else(|| format!("Invalid number `{}`", &raw[start..end]))?;
            Ok((JsonVal::Num(num), end))
        }
        _ => Err(format!("Unexpected JSON token at byte {start}")),
    }
}

fn parse_json_string(raw: &str, start: usize) -> Result<(String, usize), String> {
    let bytes = raw.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return Err(format!("Expected `\"` at byte {start}"));
    }
    let mut out = String::new();
    let mut i = start + 1;
    while i < bytes.len() {
        let ch = raw[i..].chars().next().ok_or("Invalid UTF-8")?;
        if ch == '"' {
            return Ok((out, i + 1));
        }
        if ch == '\\' {
            i += 1;
            let esc = raw[i..].chars().next().ok_or("Unterminated escape")?;
            match esc {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => out.push(other),
            }
            i += esc.len_utf8();
        } else {
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    Err("Unterminated JSON string".to_string())
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_studio_json_commands() {
        assert_eq!(
            parse_studio_cmd_json(r#"{"cmd":"setPreset","slug":"hmi-800x480"}"#).ok(),
            Some(StudioCommand::SetPreset {
                slug: "hmi-800x480".to_string()
            })
        );
        assert_eq!(
            parse_studio_cmd_json(r#"{"cmd":"pickAt","x":123.5,"y":45}"#).ok(),
            Some(StudioCommand::PickAt { x: 123.5, y: 45.0 })
        );
        assert_eq!(
            parse_studio_cmd_json(
                r#"{"cmd":"mutateField","path":"vm.name","kind":"string","value":"hello\nworld"}"#
            )
            .ok(),
            Some(StudioCommand::MutateField {
                path: "vm.name".to_string(),
                kind: "string".to_string(),
                value: "hello\nworld".to_string(),
            })
        );
        assert_eq!(
            parse_studio_cmd_json(
                r#"{"cmd":"selectAtSource","file":"C:\\src\\App.krui","line":12,"column":8}"#
            )
            .ok(),
            Some(StudioCommand::SelectAtSource {
                file: Some(r"C:\src\App.krui".to_string()),
                line: 12,
                column: 8,
            })
        );
        assert_eq!(
            parse_studio_cmd_json(r#"{"cmd":"setRenderScale","scale":2.5}"#).ok(),
            Some(StudioCommand::SetRenderScale { scale: 2.5 })
        );
        assert!(parse_studio_cmd_json(r#"{"cmd":"resetView""#).is_err());
        assert!(parse_studio_cmd_json(r#"{"cmd":"resetView"} extra"#).is_err());
        assert!(parse_studio_cmd_json(r#"{"cmd":"setPickMode","enabled":trueish}"#).is_err());
        assert!(parse_studio_cmd_json(r#"{"cmd":"resetView",}"#).is_err());
    }
}
