//! Zero-dependency JSON encoding for `studioSync` and decoding for `StudioCommand`.

use crate::panel_json::{finite_f32, json_escape};
use krui_preview::{BoxModelGeometry, SelectedNodeDetail, StudioCommand, StudioSnapshot};
use std::collections::HashMap;

/// Serializes [`StudioSnapshot`] into the `{"kind":"studioSync",...}` payload consumed by `webview_studio.js`.
#[must_use]
pub fn format_studio_sync_json(snap: &StudioSnapshot) -> String {
    let mut out = String::with_capacity(2048);
    out.push_str(&format!(
        concat!(
            r#"{{"kind":"studioSync","artboard":{{"preset":"{}","width":{},"height":{},"renderScale":{:.2}}},"#,
            r#""theme":"{}","resolvedTheme":{},"canvasBackground":"{}","effectiveColorScheme":"{}","isSynthetic":true,"pickMode":{},"reloadCount":{},"stylePatchCount":{},"#,
            r#""selected":"#
        ),
        json_escape(&snap.preset),
        snap.width,
        snap.height,
        finite_f32(snap.render_scale),
        json_escape(&snap.theme),
        opt_str_json(snap.resolved_theme.as_deref()),
        json_escape(&snap.canvas_background),
        json_escape(&snap.effective_color_scheme),
        snap.pick_mode,
        snap.reload_count,
        snap.style_patch_count
    ));
    match &snap.selected {
        Some(sel) => write_selected_detail(&mut out, sel),
        None => out.push_str("null"),
    }
    out.push_str(r#","visualTree":["#);
    for (idx, row) in snap.visual_tree.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let id_j = opt_str_json(row.id.as_deref());
        let comp_j = opt_str_json(row.component.as_deref());
        let call_f = opt_str_json(row.call_site_file.as_deref());
        out.push_str(&format!(
            concat!(
                r#"{{"pathKey":"{}","tag":"{}","id":{},"component":{},"depth":{},"selected":{},"#,
                r#""sourceFile":"{}","line":{},"column":{},"endLine":{},"endColumn":{},"#,
                r#""callSiteFile":{},"callSiteLine":{},"callSiteColumn":{},"callSiteEndLine":{},"callSiteEndColumn":{}}}"#
            ),
            json_escape(&row.path_key),
            json_escape(&row.tag),
            id_j,
            comp_j,
            row.depth,
            row.selected,
            json_escape(&row.source_file),
            row.line,
            row.column,
            row.end_line,
            row.end_column,
            call_f,
            row.call_site_line,
            row.call_site_column,
            row.call_site_end_line,
            row.call_site_end_column
        ));
    }
    out.push_str(r#"],"fields":["#);
    for (idx, f) in snap.fields.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let len_j = f
            .list_len
            .map_or_else(|| "null".to_string(), |n| n.to_string());
        let opts_j = f
            .options
            .iter()
            .map(|o| format!(r#""{}""#, json_escape(o)))
            .collect::<Vec<_>>()
            .join(",");
        out.push_str(&format!(
            r#"{{"name":"{}","kind":"{}","role":"{}","value":"{}","writable":{},"listLen":{len_j},"options":[{opts_j}]}}"#,
            json_escape(&f.name),
            json_escape(&f.kind),
            json_escape(&f.role),
            json_escape(&f.value),
            f.writable
        ));
    }
    out.push_str(r#"],"actions":["#);
    for (idx, act) in snap.actions.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(&format!(r#""{}""#, json_escape(act)));
    }
    let wb = &snap.workbench;
    let cw_j = wb
        .container_width
        .map_or_else(|| "null".to_string(), |w| w.to_string());
    let hosts_j = wb
        .hosts
        .iter()
        .map(|h| {
            format!(
                r#"{{"file":"{}","label":"{}","tag":"{}"}}"#,
                json_escape(&h.file),
                json_escape(&h.label),
                json_escape(&h.tag)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    out.push_str(&format!(
        concat!(
            r#"],"workbench":{{"mode":"{}","isStandalone":{},"componentTag":{},"#,
            r#""measuredWidth":{},"measuredHeight":{},"containerWidth":{},"#,
            r#""themeSplit":{},"hosts":[{}],"activeHost":{},"usageSnippet":"{}"}}}}"#
        ),
        json_escape(&wb.mode),
        wb.is_standalone,
        opt_str_json(wb.component_tag.as_deref()),
        wb.measured_width,
        wb.measured_height,
        cw_j,
        wb.theme_split,
        hosts_j,
        opt_str_json(wb.active_host.as_deref()),
        json_escape(&wb.usage_snippet)
    ));
    out
}

fn write_selected_detail(out: &mut String, sel: &SelectedNodeDetail) {
    let classes_j = sel
        .classes
        .iter()
        .map(|c| format!(r#""{}""#, json_escape(c)))
        .collect::<Vec<_>>()
        .join(",");
    let bindings_j = sel
        .bindings
        .iter()
        .map(|b| format!(r#""{}""#, json_escape(b)))
        .collect::<Vec<_>>()
        .join(",");
    out.push_str(&format!(
        concat!(
            r#"{{"pathKey":"{}","tag":"{}","id":{},"component":{},"classes":[{}],"bindings":[{}],"#,
            r#""sourceFile":"{}","line":{},"column":{},"endLine":{},"endColumn":{},"#,
            r#""callSiteFile":{},"callSiteLine":{},"callSiteColumn":{},"callSiteEndLine":{},"callSiteEndColumn":{},"#,
            r#""boxModel":"#
        ),
        json_escape(&sel.path_key),
        json_escape(&sel.tag),
        opt_str_json(sel.id.as_deref()),
        opt_str_json(sel.component.as_deref()),
        classes_j,
        bindings_j,
        json_escape(&sel.source_file),
        sel.line,
        sel.column,
        sel.end_line,
        sel.end_column,
        opt_str_json(sel.call_site_file.as_deref()),
        sel.call_site_line,
        sel.call_site_column,
        sel.call_site_end_line,
        sel.call_site_end_column
    ));
    write_box_model(out, &sel.box_model);
    out.push_str(&format!(
        r#","style":{{"display":"{}","opacity":{:.3},"fontSize":{:.1}}}}}"#,
        json_escape(&sel.display),
        finite_f32(sel.opacity),
        finite_f32(sel.font_size)
    ));
}

fn write_box_model(out: &mut String, bm: &BoxModelGeometry) {
    out.push_str(&format!(
        concat!(
            r#"{{"content":[{:.1},{:.1},{:.1},{:.1}],"padding":[{:.1},{:.1},{:.1},{:.1}],"#,
            r#""border":[{:.1},{:.1},{:.1},{:.1}],"margin":[{:.1},{:.1},{:.1},{:.1}],"#,
            r#""paddingEdges":[{:.1},{:.1},{:.1},{:.1}],"borderEdges":[{:.1},{:.1},{:.1},{:.1}],"#,
            r#""marginEdges":[{:.1},{:.1},{:.1},{:.1}]}}"#
        ),
        finite_f32(bm.content_rect.x),
        finite_f32(bm.content_rect.y),
        finite_f32(bm.content_rect.width),
        finite_f32(bm.content_rect.height),
        finite_f32(bm.padding_rect.x),
        finite_f32(bm.padding_rect.y),
        finite_f32(bm.padding_rect.width),
        finite_f32(bm.padding_rect.height),
        finite_f32(bm.border_rect.x),
        finite_f32(bm.border_rect.y),
        finite_f32(bm.border_rect.width),
        finite_f32(bm.border_rect.height),
        finite_f32(bm.margin_rect.x),
        finite_f32(bm.margin_rect.y),
        finite_f32(bm.margin_rect.width),
        finite_f32(bm.margin_rect.height),
        finite_f32(bm.padding_edges[0]),
        finite_f32(bm.padding_edges[1]),
        finite_f32(bm.padding_edges[2]),
        finite_f32(bm.padding_edges[3]),
        finite_f32(bm.border_edges[0]),
        finite_f32(bm.border_edges[1]),
        finite_f32(bm.border_edges[2]),
        finite_f32(bm.border_edges[3]),
        finite_f32(bm.margin_edges[0]),
        finite_f32(bm.margin_edges[1]),
        finite_f32(bm.margin_edges[2]),
        finite_f32(bm.margin_edges[3]),
    ));
}

fn opt_str_json(opt: Option<&str>) -> String {
    opt.map_or_else(
        || "null".to_string(),
        |s| format!(r#""{}""#, json_escape(s)),
    )
}

#[derive(Clone, Debug)]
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
            Self::Num(n) if n.is_finite() => {
                let f = *n as f32;
                f.is_finite().then_some(f)
            }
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

/// Parses a flat JSON object sent over `OP_CMD_STUDIO_JSON` into a [`StudioCommand`].
#[must_use]
pub fn parse_studio_cmd_json(raw: &str) -> Option<StudioCommand> {
    let map = parse_flat_json_object(raw)?;
    let cmd = map.get("cmd")?.as_str()?;
    match cmd {
        "setPreset" => Some(StudioCommand::SetPreset {
            slug: map.get("slug")?.as_str()?.to_string(),
        }),
        "setCustomSize" => Some(StudioCommand::SetCustomSize {
            width: map.get("width")?.as_u32()?,
            height: map.get("height")?.as_u32()?,
        }),
        "setRenderScale" => Some(StudioCommand::SetRenderScale {
            scale: map.get("scale")?.as_f32()?,
        }),
        "setTheme" => Some(StudioCommand::SetTheme {
            slug: map.get("slug")?.as_str()?.to_string(),
        }),
        "setPickMode" => Some(StudioCommand::SetPickMode {
            enabled: map.get("enabled")?.as_bool()?,
        }),
        "pickAt" => Some(StudioCommand::PickAt {
            x: map.get("x")?.as_f32()?,
            y: map.get("y")?.as_f32()?,
        }),
        "hoverAt" => Some(StudioCommand::HoverAt {
            x: map.get("x")?.as_f32()?,
            y: map.get("y")?.as_f32()?,
        }),
        "selectNode" => Some(StudioCommand::SelectNode {
            path_key: map.get("pathKey")?.as_str()?.to_string(),
        }),
        "selectAtSource" => Some(StudioCommand::SelectAtSource {
            file: map
                .get("file")
                .and_then(JsonVal::as_str)
                .unwrap_or("")
                .to_string(),
            line: map.get("line")?.as_u32()?,
            column: map.get("column").and_then(JsonVal::as_u32).unwrap_or(1),
        }),
        "mutateField" => Some(StudioCommand::MutateField {
            path: map.get("path")?.as_str()?.to_string(),
            kind: map
                .get("kind")
                .and_then(JsonVal::as_str)
                .unwrap_or("string")
                .to_string(),
            value: map
                .get("value")
                .map_or_else(String::new, json_val_to_string),
        }),
        "pushListItem" => Some(StudioCommand::PushListItem {
            path: map.get("path")?.as_str()?.to_string(),
        }),
        "popListItem" => Some(StudioCommand::PopListItem {
            path: map.get("path")?.as_str()?.to_string(),
        }),
        "invokeAction" => Some(StudioCommand::InvokeAction {
            path: map.get("path")?.as_str()?.to_string(),
        }),
        "requestSync" => Some(StudioCommand::RequestSync),
        other => parse_workbench_cmd(other, &map),
    }
}

fn parse_workbench_cmd(cmd: &str, map: &HashMap<String, JsonVal>) -> Option<StudioCommand> {
    match cmd {
        "setWorkbenchMode" => Some(StudioCommand::SetWorkbenchMode {
            mode: map.get("mode")?.as_str()?.to_string(),
        }),
        "setContainerWidth" => {
            let width = match map.get("width") {
                None | Some(JsonVal::Null) => None,
                Some(v) => Some(v.as_u32()?),
            };
            Some(StudioCommand::SetContainerWidth { width })
        }
        "setMatrixThemeSplit" => Some(StudioCommand::SetMatrixThemeSplit {
            enabled: map.get("enabled")?.as_bool()?,
        }),
        "resetState" => Some(StudioCommand::ResetState),
        "setHostPreview" => {
            let file = match map.get("file") {
                None | Some(JsonVal::Null) => None,
                Some(v) => Some(v.as_str()?.to_string()),
            };
            Some(StudioCommand::SetHostPreview { file })
        }
        "setCanvasBg" => Some(StudioCommand::SetCanvasBackground {
            bg: map.get("bg")?.as_str()?.to_string(),
        }),
        "setExternalHud" => Some(StudioCommand::SetExternalHud {
            enabled: map.get("enabled")?.as_bool()?,
        }),
        "setSystemColorScheme" => Some(StudioCommand::SetSystemColorScheme {
            dark: map.get("dark")?.as_bool()?,
        }),
        _ => None,
    }
}

fn json_val_to_string(v: &JsonVal) -> String {
    match v {
        JsonVal::Str(s) => s.clone(),
        JsonVal::Num(n) => format!("{n}"),
        JsonVal::Bool(b) => b.to_string(),
        JsonVal::Null => String::new(),
    }
}

fn parse_flat_json_object(raw: &str) -> Option<HashMap<String, JsonVal>> {
    let mut chars = raw.trim().chars().peekable();
    if chars.next()? != '{' {
        return None;
    }
    let mut map = HashMap::new();
    loop {
        skip_ws(&mut chars);
        if matches!(chars.peek(), Some('}')) {
            break;
        }
        let key = parse_json_str(&mut chars)?;
        skip_ws(&mut chars);
        if chars.next()? != ':' {
            return None;
        }
        skip_ws(&mut chars);
        let val = parse_json_val(&mut chars)?;
        map.insert(key, val);
        skip_ws(&mut chars);
        match chars.next() {
            Some(',') => continue,
            Some('}') => break,
            _ => return None,
        }
    }
    Some(map)
}

fn skip_ws(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    while chars.peek().is_some_and(|c| c.is_ascii_whitespace()) {
        let _ = chars.next();
    }
}

fn parse_json_str(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<String> {
    if chars.next()? != '"' {
        return None;
    }
    let mut out = String::new();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'b' => out.push('\u{0008}'),
                'f' => out.push('\u{000C}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let code = parse_hex_u16(chars)?;
                    if (0xD800..=0xDBFF).contains(&code) {
                        if chars.next()? != '\\' || chars.next()? != 'u' {
                            return None;
                        }
                        let low = parse_hex_u16(chars)?;
                        if !(0xDC00..=0xDFFF).contains(&low) {
                            return None;
                        }
                        let scalar = 0x1_0000
                            + ((u32::from(code) - 0xD800) << 10)
                            + (u32::from(low) - 0xDC00);
                        out.push(char::from_u32(scalar)?);
                    } else if (0xDC00..=0xDFFF).contains(&code) {
                        return None;
                    } else {
                        out.push(char::from_u32(u32::from(code))?);
                    }
                }
                _ => return None,
            },
            c => out.push(c),
        }
    }
    None
}

fn parse_hex_u16(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<u16> {
    let mut hex = String::with_capacity(4);
    for _ in 0..4 {
        hex.push(chars.next()?);
    }
    u16::from_str_radix(&hex, 16).ok()
}

fn parse_json_val(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<JsonVal> {
    match *chars.peek()? {
        '"' => parse_json_str(chars).map(JsonVal::Str),
        't' => consume_lit(chars, "true").then_some(JsonVal::Bool(true)),
        'f' => consume_lit(chars, "false").then_some(JsonVal::Bool(false)),
        'n' => consume_lit(chars, "null").then_some(JsonVal::Null),
        c if c == '-' || c.is_ascii_digit() => {
            let mut buf = String::new();
            while let Some(&ch) = chars.peek() {
                if ch.is_ascii_digit() || matches!(ch, '-' | '+' | '.' | 'e' | 'E') {
                    buf.push(ch);
                    let _ = chars.next();
                } else {
                    break;
                }
            }
            buf.parse::<f64>().ok().map(JsonVal::Num)
        }
        _ => None,
    }
}

fn consume_lit(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, lit: &str) -> bool {
    for expected in lit.chars() {
        if chars.next() != Some(expected) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_set_theme_and_select_at_source_commands() {
        assert_eq!(
            parse_studio_cmd_json(r#"{"cmd":"setTheme","slug":"liquid-glass"}"#),
            Some(StudioCommand::SetTheme {
                slug: "liquid-glass".to_string()
            })
        );
        assert_eq!(
            parse_studio_cmd_json(
                r#"{"cmd":"selectAtSource","file":"a\\b.htmlx","line":4,"column":9}"#
            ),
            Some(StudioCommand::SelectAtSource {
                file: r"a\b.htmlx".to_string(),
                line: 4,
                column: 9
            })
        );
        assert_eq!(
            parse_studio_cmd_json(r#"{"cmd":"setRenderScale","scale":1.75}"#),
            Some(StudioCommand::SetRenderScale { scale: 1.75 })
        );
        assert_eq!(
            parse_studio_cmd_json(r##"{"cmd":"setCanvasBg","bg":"#1a2b3c"}"##),
            Some(StudioCommand::SetCanvasBackground {
                bg: "#1a2b3c".to_string()
            })
        );
        assert_eq!(
            parse_studio_cmd_json(r#"{"cmd":"setExternalHud","enabled":true}"#),
            Some(StudioCommand::SetExternalHud { enabled: true })
        );
        assert_eq!(
            parse_studio_cmd_json(r#"{"cmd":"setSystemColorScheme","dark":true}"#),
            Some(StudioCommand::SetSystemColorScheme { dark: true })
        );
        let snap = StudioSnapshot {
            preset: "desktop-1280x800".to_string(),
            width: 1280,
            height: 800,
            render_scale: 1.0,
            theme: "auto".to_string(),
            resolved_theme: Some("liquid-glass".to_string()),
            canvas_background: "checker".to_string(),
            effective_color_scheme: "dark".to_string(),
            pick_mode: true,
            reload_count: 1,
            style_patch_count: 0,
            selected: None,
            visual_tree: Vec::new(),
            fields: Vec::new(),
            actions: Vec::new(),
            workbench: krui_preview::WorkbenchSnapshot {
                mode: "fit".to_string(),
                is_standalone: true,
                component_tag: None,
                measured_width: 0,
                measured_height: 0,
                container_width: None,
                theme_split: false,
                hosts: Vec::new(),
                active_host: None,
                usage_snippet: String::new(),
            },
        };
        let json = format_studio_sync_json(&snap);
        assert!(json.contains(r#""effectiveColorScheme":"dark""#), "{json}");
    }
}
