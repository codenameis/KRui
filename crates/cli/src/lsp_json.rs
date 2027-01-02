//! Zero-dependency JSON-RPC 2.0 parser, `Content-Length` stdio framing, URI conversion,
//! and LSP 3.17 response serializers for `krui lsp`.

use crate::panel_json::json_escape;
use krui_preview::{
    ComponentContract, IntelCodeAction, IntelCompletion, IntelCompletionKind, IntelDefinition,
    IntelDiagnostic, IntelHover, IntelSeverity, IntelSpan, PropValueKind,
};
use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

const MAX_LSP_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_JSON_DEPTH: usize = 64;

/// Owned JSON value decoded by the lightweight LSP parser.
#[derive(Clone, Debug, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Object(map) => map.get(key),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_u32(&self) -> Option<u32> {
        match self {
            Self::Number(n) if n.is_finite() && *n >= 0.0 && *n <= f64::from(u32::MAX) => {
                // [Domain Why]: JSON-RPC line/col indices are non-negative integers.
                let truncated = n.trunc();
                let s = format!("{truncated:.0}");
                s.parse::<u32>().ok()
            }
            _ => None,
        }
    }

    #[must_use]
    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            Self::Array(arr) => Some(arr.as_slice()),
            _ => None,
        }
    }

    /// Formats a JSON-RPC `id` field verbatim (`null` if missing or unsupported).
    #[must_use]
    pub fn to_id_json(&self) -> String {
        match self {
            Self::Number(n) if n.is_finite() => {
                if n.fract() == 0.0 {
                    format!("{n:.0}")
                } else {
                    format!("{n}")
                }
            }
            Self::String(s) => format!("\"{}\"", json_escape(s)),
            _ => "null".to_string(),
        }
    }
}

/// Parses a UTF-8 JSON document into [`JsonValue`].
pub fn parse_json(input: &str) -> Result<JsonValue, String> {
    let mut parser = JsonParser {
        src: input,
        pos: 0,
        depth: 0,
    };
    parser.skip_ws();
    let val = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos != parser.src.len() {
        return Err(format!("trailing bytes at offset {}", parser.pos));
    }
    Ok(val)
}

/// Reads one `Content-Length`-framed UTF-8 LSP JSON message (`Ok(None)` on clean EOF).
pub fn read_lsp_message(reader: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut content_len: Option<usize> = None;
    let mut header = String::new();
    let mut saw_any = false;
    loop {
        header.clear();
        let n = reader.read_line(&mut header)?;
        if n == 0 {
            return if saw_any {
                Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated LSP header",
                ))
            } else {
                Ok(None)
            };
        }
        saw_any = true;
        let trimmed = header.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            let parsed = v.trim().parse::<usize>().map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "invalid Content-Length header")
            })?;
            if parsed > MAX_LSP_MESSAGE_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "LSP payload exceeds maximum allowed size",
                ));
            }
            content_len = Some(parsed);
        }
    }
    let len = content_len.ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "missing Content-Length header")
    })?;
    let mut buf = vec![0_u8; len];
    reader.read_exact(&mut buf)?;
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "LSP payload is not valid UTF-8"))
}

/// Writes one `Content-Length`-framed JSON-RPC payload and flushes immediately.
pub fn write_lsp_message(writer: &mut impl Write, json: &str) -> io::Result<()> {
    write!(writer, "Content-Length: {}\r\n\r\n{}", json.len(), json)?;
    writer.flush()
}

/// Converts a `file://` URI (including percent-encoded Windows drive letters) to a local path.
#[must_use]
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let decoded = percent_decode_utf8(rest)?;
    let path_str = if decoded.starts_with('/')
        && decoded.as_bytes().get(2) == Some(&b':')
        && decoded
            .as_bytes()
            .get(1)
            .is_some_and(u8::is_ascii_alphabetic)
    {
        decoded.get(1..).unwrap_or("")
    } else if let Some(after_host) = decoded.strip_prefix("localhost/") {
        if after_host.as_bytes().get(1) == Some(&b':') {
            after_host
        } else {
            return Some(PathBuf::from(format!("/{after_host}")));
        }
    } else {
        decoded.as_str()
    };
    Some(PathBuf::from(path_str))
}

/// Converts a local filesystem path into a canonical `file://` URI.
#[must_use]
pub fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let normalized = raw.strip_prefix("//?/").unwrap_or(&raw);
    let mut out = String::with_capacity(normalized.len() + 16);
    out.push_str("file://");
    if !normalized.starts_with('/') {
        out.push('/');
    }
    for b in normalized.bytes() {
        let safe =
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/' | b':');
        if safe {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[must_use]
pub fn format_rpc_result(id_json: &str, result_json: &str) -> String {
    format!(r#"{{"jsonrpc":"2.0","id":{id_json},"result":{result_json}}}"#)
}

#[must_use]
pub fn format_rpc_error(id_json: &str, code: i32, message: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id_json},"error":{{"code":{code},"message":"{}"}}}}"#,
        json_escape(message)
    )
}

#[must_use]
pub fn format_initialize_result() -> String {
    concat!(
        r#"{"capabilities":{"#,
        r#""textDocumentSync":1,"#,
        r#""completionProvider":{"triggerCharacters":["<","{","@","."," ","\""]},"#,
        r#""hoverProvider":true,"#,
        r#""definitionProvider":true,"#,
        r#""codeActionProvider":true"#,
        r#"},"serverInfo":{"name":"krui-lsp","version":"0.2.0"}}"#
    )
    .to_string()
}

#[must_use]
pub fn format_publish_diagnostics(uri: &str, diags: &[IntelDiagnostic]) -> String {
    let items: Vec<String> = diags
        .iter()
        .map(|d| {
            let sev = match d.severity {
                IntelSeverity::Error => 1,
                IntelSeverity::Warning => 2,
                IntelSeverity::Information => 3,
                IntelSeverity::Hint => 4,
            };
            format!(
                r#"{{"range":{},"severity":{sev},"source":"krui","code":"{}","message":"{}"}}"#,
                format_lsp_range(d.span),
                json_escape(&d.code),
                json_escape(&d.message)
            )
        })
        .collect();
    format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{{"uri":"{}","diagnostics":[{}]}}}}"#,
        json_escape(uri),
        items.join(",")
    )
}

#[must_use]
pub fn format_completion_list(items: &[IntelCompletion]) -> String {
    let encoded: Vec<String> = items
        .iter()
        .map(|item| {
            let kind = match item.kind {
                IntelCompletionKind::Tag => 10,
                IntelCompletionKind::Component => 9,
                IntelCompletionKind::Attribute => 10,
                IntelCompletionKind::Event => 23,
                IntelCompletionKind::Field => 5,
                IntelCompletionKind::Method => 2,
                IntelCompletionKind::CssClass => 16,
                IntelCompletionKind::CssVar => 6,
                IntelCompletionKind::Snippet => 15,
                IntelCompletionKind::Keyword => 14,
            };
            let fmt = if item.is_snippet { 2 } else { 1 };
            let doc = item.documentation.as_deref().map_or_else(
                || "null".to_string(),
                |md| format!(r#"{{"kind":"markdown","value":"{}"}}"#, json_escape(md)),
            );
            let sort = item
                .sort_text
                .as_deref()
                .map_or_else(String::new, |st| format!(r#","sortText":"{}""#, json_escape(st)));
            format!(
                r#"{{"label":"{}","kind":{kind},"detail":"{}","documentation":{doc},"insertText":"{}","insertTextFormat":{fmt}{sort}}}"#,
                json_escape(&item.label),
                json_escape(&item.detail),
                json_escape(&item.insert_text)
            )
        })
        .collect();
    format!(
        r#"{{"isIncomplete":false,"items":[{}]}}"#,
        encoded.join(",")
    )
}

#[must_use]
pub fn format_hover(hover: &IntelHover) -> String {
    let range = hover
        .span
        .map_or_else(|| "null".to_string(), format_lsp_range);
    format!(
        r#"{{"contents":{{"kind":"markdown","value":"{}"}},"range":{range}}}"#,
        json_escape(&hover.markdown)
    )
}

#[must_use]
pub fn format_definition(def: &IntelDefinition) -> String {
    let uri = path_to_file_uri(&def.file_path);
    let line = def.line.saturating_sub(1);
    let col = def.column.saturating_sub(1);
    format!(
        r#"{{"uri":"{}","range":{{"start":{{"line":{line},"character":{col}}},"end":{{"line":{line},"character":{col}}}}}}}"#,
        json_escape(&uri)
    )
}

#[must_use]
pub fn format_code_actions(uri: &str, actions: &[IntelCodeAction]) -> String {
    let encoded: Vec<String> = actions
        .iter()
        .map(|act| {
            let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for e in &act.edits {
                let target_uri = e
                    .file_path
                    .as_deref()
                    .map_or_else(|| uri.to_string(), path_to_file_uri);
                grouped.entry(target_uri).or_default().push(format!(
                    r#"{{"range":{},"newText":"{}"}}"#,
                    format_lsp_range(e.span),
                    json_escape(&e.new_text)
                ));
            }
            let changes: Vec<String> = grouped
                .into_iter()
                .map(|(u, list)| format!(r#""{}":[{}]"#, json_escape(&u), list.join(",")))
                .collect();
            format!(
                r#"{{"title":"{}","kind":"quickfix","edit":{{"changes":{{{}}}}}}}"#,
                json_escape(&act.title),
                changes.join(",")
            )
        })
        .collect();
    format!("[{}]", encoded.join(","))
}

/// Serializes discovered [`ComponentContract`] entries for custom LSP request `krui/widgetCatalog`.
#[must_use]
pub fn format_widget_catalog(contracts: &[ComponentContract]) -> String {
    let entries: Vec<String> = contracts
        .iter()
        .map(|c| {
            let imp = c
                .rust_import
                .as_deref()
                .map_or_else(|| "null".to_string(), |s| format!(r#""{}""#, json_escape(s)));
            let hpath = c
                .htmlx_path
                .as_deref()
                .map_or_else(|| "null".to_string(), |s| format!(r#""{}""#, json_escape(s)));
            let props: Vec<String> = c
                .props
                .iter()
                .map(|p| {
                    let (kind_name, opts): (&str, Vec<&str>) = match &p.value_kind {
                        PropValueKind::Bool => ("bool", Vec::new()),
                        PropValueKind::StringUnion { literals, .. } => {
                            ("union", literals.iter().map(String::as_str).collect())
                        }
                        PropValueKind::IconName => ("icon", Vec::new()),
                        PropValueKind::String => ("string", Vec::new()),
                        PropValueKind::Number => ("number", Vec::new()),
                        PropValueKind::Other => ("other", Vec::new()),
                    };
                    let opts_j = opts
                        .iter()
                        .map(|o| format!(r#""{}""#, json_escape(o)))
                        .collect::<Vec<_>>()
                        .join(",");
                    let def_j = p
                        .default_literal
                        .as_deref()
                        .map_or_else(|| "null".to_string(), |d| format!(r#""{}""#, json_escape(d)));
                    let tw_j = p
                        .two_way_emit
                        .as_deref()
                        .map_or_else(|| "null".to_string(), |t| format!(r#""{}""#, json_escape(t)));
                    format!(
                        r#"{{"name":"{}","field":"{}","type":"{}","kind":"{kind_name}","staticStr":{},"default":{def_j},"twoWay":{tw_j},"options":[{opts_j}]}}"#,
                        json_escape(&p.kebab_name),
                        json_escape(&p.field_name),
                        json_escape(&p.rust_type),
                        p.accepts_static_str
                    )
                })
                .collect();
            let emits: Vec<String> = c
                .emits
                .iter()
                .map(|e| {
                    format!(
                        r#"{{"name":"{}","field":"{}","payload":"{}"}}"#,
                        json_escape(&e.kebab_name),
                        json_escape(&e.field_name),
                        json_escape(&e.payload_type)
                    )
                })
                .collect();
            let slots: Vec<String> = c
                .named_slots
                .iter()
                .map(|s| format!(r#""{}""#, json_escape(s)))
                .collect();
            let scaffold = format!("<{}", krui_preview::build_component_scaffold_snippet(c));
            format!(
                concat!(
                    r#"{{"tag":"{}","structName":"{}","group":"{}","rustImport":{},"htmlxPath":{},"#,
                    r#""props":[{}],"emits":[{}],"hasDefaultSlot":{},"namedSlots":[{}],"scaffold":"{}"}}"#
                ),
                json_escape(&c.kebab_tag),
                json_escape(&c.struct_name),
                json_escape(&c.group_label),
                imp,
                hpath,
                props.join(","),
                emits.join(","),
                c.has_default_slot,
                slots.join(","),
                json_escape(&scaffold)
            )
        })
        .collect();
    format!("[{}]", entries.join(","))
}

fn format_lsp_range(span: IntelSpan) -> String {
    let sl = span.start_line.saturating_sub(1);
    let sc = span.start_col.saturating_sub(1);
    let el = span.end_line.saturating_sub(1);
    let ec = span.end_col.saturating_sub(1);
    format!(
        r#"{{"start":{{"line":{sl},"character":{sc}}},"end":{{"line":{el},"character":{ec}}}}}"#
    )
}

fn percent_decode_utf8(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0_usize;
    while i < bytes.len() {
        let b = *bytes.get(i)?;
        if b == b'%' {
            let hex = input.get(i + 1..i + 3)?;
            let val = u8::from_str_radix(hex, 16).ok()?;
            out.push(val);
            i += 3;
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

struct JsonParser<'a> {
    src: &'a str,
    pos: usize,
    depth: usize,
}

impl JsonParser<'_> {
    fn skip_ws(&mut self) {
        while self
            .src
            .as_bytes()
            .get(self.pos)
            .is_some_and(u8::is_ascii_whitespace)
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.src.as_bytes().get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        let Some(b) = self.peek() else {
            return Err("unexpected end of JSON".to_string());
        };
        match b {
            b'"' => self.parse_string().map(JsonValue::String),
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b't' => self.consume_lit("true", JsonValue::Bool(true)),
            b'f' => self.consume_lit("false", JsonValue::Bool(false)),
            b'n' => self.consume_lit("null", JsonValue::Null),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err(format!("unexpected byte at offset {}", self.pos)),
        }
    }

    fn consume_lit(&mut self, lit: &str, val: JsonValue) -> Result<JsonValue, String> {
        if self.src.get(self.pos..).is_some_and(|s| s.starts_with(lit)) {
            self.pos += lit.len();
            Ok(val)
        } else {
            Err(format!("expected `{lit}` at offset {}", self.pos))
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, String> {
        self.enter_container()?;
        self.pos += 1;
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!("expected `:` at offset {}", self.pos));
            }
            self.pos += 1;
            let val = self.parse_value()?;
            map.insert(key, val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    self.depth -= 1;
                    return Ok(JsonValue::Object(map));
                }
                _ => return Err(format!("expected `,` or `}}` at offset {}", self.pos)),
            }
        }
    }

    fn parse_array(&mut self) -> Result<JsonValue, String> {
        self.enter_container()?;
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    self.depth -= 1;
                    return Ok(JsonValue::Array(items));
                }
                _ => return Err(format!("expected `,` or `]` at offset {}", self.pos)),
            }
        }
    }

    fn enter_container(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_JSON_DEPTH {
            return Err("JSON nesting depth exceeded".to_string());
        }
        Ok(())
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err(format!("expected `\"` at offset {}", self.pos));
        }
        self.pos += 1;
        let mut out = String::new();
        while let Some(ch) = self.src.get(self.pos..).and_then(|s| s.chars().next()) {
            self.pos += ch.len_utf8();
            match ch {
                '"' => return Ok(out),
                '\\' => out.push(self.parse_escape()?),
                c => out.push(c),
            }
        }
        Err("unterminated JSON string".to_string())
    }

    fn parse_escape(&mut self) -> Result<char, String> {
        let ch = self
            .src
            .get(self.pos..)
            .and_then(|s| s.chars().next())
            .ok_or_else(|| "unterminated escape".to_string())?;
        self.pos += ch.len_utf8();
        match ch {
            '"' => Ok('"'),
            '\\' => Ok('\\'),
            '/' => Ok('/'),
            'b' => Ok('\u{0008}'),
            'f' => Ok('\u{000C}'),
            'n' => Ok('\n'),
            'r' => Ok('\r'),
            't' => Ok('\t'),
            'u' => self.parse_unicode_escape(),
            _ => Err(format!("invalid escape `\\{ch}`")),
        }
    }

    fn parse_unicode_escape(&mut self) -> Result<char, String> {
        let unit = self.read_hex4()?;
        if (0xD800..=0xDBFF).contains(&unit) {
            if self.src.get(self.pos..self.pos + 2) != Some("\\u") {
                return Err("unpaired high UTF-16 surrogate".to_string());
            }
            self.pos += 2;
            let low = self.read_hex4()?;
            if !(0xDC00..=0xDFFF).contains(&low) {
                return Err("invalid low UTF-16 surrogate".to_string());
            }
            let code = 0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
            char::from_u32(code).ok_or_else(|| "invalid UTF-16 surrogate pair".to_string())
        } else {
            char::from_u32(u32::from(unit)).ok_or_else(|| "invalid unicode scalar".to_string())
        }
    }

    fn read_hex4(&mut self) -> Result<u16, String> {
        let hex = self
            .src
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| "truncated \\u escape".to_string())?;
        self.pos += 4;
        u16::from_str_radix(hex, 16).map_err(|_| format!("invalid hex escape `{hex}`"))
    }

    fn parse_number(&mut self) -> Result<JsonValue, String> {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|b| b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E'))
        {
            self.pos += 1;
        }
        let slice = self.src.get(start..self.pos).unwrap_or("");
        let n = slice
            .parse::<f64>()
            .map_err(|_| format!("invalid JSON number `{slice}`"))?;
        Ok(JsonValue::Number(n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_and_uri_metamorphic_matrix_handles_escapes_surrogates_and_separators() {
        let samples = [
            (r#"{"t":"a\\b\"c\n\t"}"#, "a\\b\"c\n\t"),
            (r#"{"t":"안녕 \uD83D\uDE00"}"#, "안녕 😀"),
        ];
        for (raw, expected) in samples {
            let parsed = parse_json(raw).expect("valid json");
            assert_eq!(parsed.get("t").and_then(JsonValue::as_str), Some(expected));
        }
        assert!(parse_json(r#"{"t":"\uD83D"}"#).is_err());
        assert!(parse_json(r#"{"t":"\uD83D\u0041"}"#).is_err());
        assert!(parse_json(r#"{"t":"unterminated"#).is_err());
        assert!(parse_json(r#"{"t":"\q"}"#).is_err());

        for uri in [
            "file:///tmp/my%20dir/app.htmlx",
            "file://localhost/tmp/my%20dir/app.htmlx",
        ] {
            let p = file_uri_to_path(uri).expect("decode uri");
            assert!(p.to_string_lossy().ends_with("my dir/app.htmlx"));
        }
        let win = file_uri_to_path("file:///c%3A/proj%20one/a.htmlx").expect("win uri");
        assert!(win.to_string_lossy().contains("proj one"));
        assert!(file_uri_to_path("https://example.com/a.htmlx").is_none());
        assert!(file_uri_to_path("file:///bad%ZZ.htmlx").is_none());
    }
}
