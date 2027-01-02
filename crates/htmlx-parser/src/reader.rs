//! Character-level `.htmlx` tokenizer and recursive-descent raw element reader with byte spans.

use super::attr_safety::is_void_tag;
use super::span::{HtmlxError, LineIndex, SourceSpan};

#[derive(Clone, Debug)]
pub(super) enum RawAttrValue {
    Quoted(String),
    Braced(String),
}

impl RawAttrValue {
    pub(super) fn as_braced(&self) -> Option<&str> {
        match self {
            Self::Braced(s) => Some(s.as_str()),
            Self::Quoted(_) => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct RawAttr {
    pub(super) name: String,
    pub(super) value: Option<RawAttrValue>,
    pub(super) span: SourceSpan,
}

#[derive(Clone, Debug)]
pub(super) enum RawNode {
    Element {
        tag: String,
        attrs: Vec<RawAttr>,
        children: Vec<RawNode>,
        span: SourceSpan,
    },
    Text {
        value: String,
        span: SourceSpan,
    },
}

pub(super) struct HtmlxReader<'a> {
    src: &'a str,
    pos: usize,
    lines: &'a LineIndex<'a>,
}

impl<'a> HtmlxReader<'a> {
    pub(super) fn new(src: &'a str, lines: &'a LineIndex<'a>) -> Self {
        Self { src, pos: 0, lines }
    }

    fn rest(&self) -> &str {
        self.src.get(self.pos..).unwrap_or("")
    }

    fn point_span(&self, start: usize, end: usize) -> SourceSpan {
        self.lines.span(start, end)
    }

    pub(super) fn parse_children(
        &mut self,
        closing_tag: Option<(&str, usize)>,
    ) -> Result<Vec<RawNode>, HtmlxError> {
        let mut nodes = Vec::new();
        while self.pos < self.src.len() {
            if self.rest().starts_with("<!--") {
                self.consume_comment()?;
                continue;
            }
            if self.rest().starts_with("</") {
                let close_start = self.pos;
                let end_tag = self.parse_closing_tag()?;
                if let Some((expected, _)) = closing_tag {
                    if end_tag != expected {
                        return Err(HtmlxError::new(
                            self.point_span(close_start, self.pos),
                            format!(
                                "mismatched closing tag `</{end_tag}>`, expected `</{expected}>`"
                            ),
                        ));
                    }
                    return Ok(nodes);
                }
                return Err(HtmlxError::new(
                    self.point_span(close_start, self.pos),
                    format!("unexpected closing tag `</{end_tag}>`"),
                ));
            }
            if self.rest().starts_with('<') {
                nodes.push(self.parse_element()?);
            } else {
                let start = self.pos;
                let end = find_text_end(self.rest());
                let value = self.rest().get(..end).unwrap_or("").to_string();
                self.pos += end;
                nodes.push(RawNode::Text {
                    value,
                    span: self.point_span(start, self.pos),
                });
            }
        }
        if let Some((expected, open_start)) = closing_tag {
            return Err(HtmlxError::new(
                self.point_span(open_start, self.src.len()),
                format!("unclosed tag `<{expected}>` in `.htmlx`"),
            ));
        }
        Ok(nodes)
    }

    fn consume_comment(&mut self) -> Result<(), HtmlxError> {
        let start = self.pos;
        let after = self.rest().get(4..).unwrap_or("");
        let Some(end) = after.find("-->") else {
            return Err(HtmlxError::new(
                self.point_span(start, self.src.len()),
                "unclosed HTML comment in `.htmlx`",
            ));
        };
        self.pos += 4 + end + 3;
        Ok(())
    }

    fn parse_closing_tag(&mut self) -> Result<String, HtmlxError> {
        self.pos += 2;
        self.skip_ws();
        let name = self.read_name()?;
        self.skip_ws();
        if !self.rest().starts_with('>') {
            let end = self.pos + self.rest().chars().next().map_or(0, char::len_utf8);
            return Err(HtmlxError::new(
                self.point_span(self.pos, end),
                "expected `>` after closing tag name",
            ));
        }
        self.pos += 1;
        Ok(name)
    }

    fn parse_element(&mut self) -> Result<RawNode, HtmlxError> {
        let start = self.pos;
        self.pos += 1;
        let tag = self.read_name()?;
        let mut attrs = Vec::new();
        let mut self_closing = false;
        loop {
            self.skip_ws();
            if self.rest().starts_with("/>") {
                self.pos += 2;
                self_closing = true;
                break;
            }
            if self.rest().starts_with('>') {
                self.pos += 1;
                break;
            }
            if self.pos >= self.src.len() {
                return Err(HtmlxError::new(
                    self.point_span(start, self.pos),
                    format!("unclosed start tag `<{tag}>`"),
                ));
            }
            attrs.push(self.read_attr()?);
        }
        let children = if self_closing || is_void_tag(&tag) {
            Vec::new()
        } else {
            self.parse_children(Some((&tag, start)))?
        };
        let end = self.pos;
        Ok(RawNode::Element {
            tag,
            attrs,
            children,
            span: self.point_span(start, end),
        })
    }

    fn read_name(&mut self) -> Result<String, HtmlxError> {
        let start = self.pos;
        let mut end = start;
        for (off, ch) in self.rest().char_indices() {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ':' | '.' | '@') {
                end = start + off + ch.len_utf8();
            } else {
                break;
            }
        }
        self.pos = end;
        if self.pos == start {
            let end = start + self.rest().chars().next().map_or(0, char::len_utf8);
            return Err(HtmlxError::new(
                self.point_span(start, end),
                "expected tag or attribute name in `.htmlx`",
            ));
        }
        Ok(self.src.get(start..self.pos).unwrap_or("").to_string())
    }

    fn read_attr(&mut self) -> Result<RawAttr, HtmlxError> {
        let start = self.pos;
        let name = self.read_name()?;
        self.skip_ws();
        let value = if self.rest().starts_with('=') {
            self.pos += 1;
            self.skip_ws();
            Some(self.read_attr_value()?)
        } else {
            None
        };
        let end = self.pos;
        Ok(RawAttr {
            name,
            value,
            span: self.point_span(start, end),
        })
    }

    fn read_attr_value(&mut self) -> Result<RawAttrValue, HtmlxError> {
        let start = self.pos;
        let Some(ch) = self.rest().chars().next() else {
            return Err(HtmlxError::new(
                self.point_span(start, start),
                "expected attribute value",
            ));
        };
        if ch == '{' {
            let after_open = self.rest().get(1..).unwrap_or("");
            let Some(close_rel) = find_single_brace_close(after_open) else {
                return Err(HtmlxError::new(
                    self.point_span(start, self.src.len()),
                    "unterminated `{...}` attribute expression in `.htmlx`",
                ));
            };
            let inner = after_open.get(..close_rel).unwrap_or("").to_string();
            self.pos += 1 + close_rel + 1;
            return Ok(RawAttrValue::Braced(inner));
        }
        if ch != '"' && ch != '\'' {
            return Err(HtmlxError::new(
                self.point_span(start, start + ch.len_utf8()),
                "attribute values in `.htmlx` must be quoted (`\"...\"`) or braced (`{...}`)",
            ));
        }
        self.pos += 1;
        let Some(end) = self.rest().find(ch) else {
            return Err(HtmlxError::new(
                self.point_span(start, self.src.len()),
                "unterminated attribute quote in `.htmlx`",
            ));
        };
        let val = decode_html_entities(self.rest().get(..end).unwrap_or(""));
        self.pos += end + 1;
        Ok(RawAttrValue::Quoted(val))
    }

    fn skip_ws(&mut self) {
        let len = self
            .rest()
            .bytes()
            .take_while(u8::is_ascii_whitespace)
            .count();
        self.pos += len;
    }
}

pub(super) fn find_single_brace_close(after_open: &str) -> Option<usize> {
    let bytes = after_open.as_bytes();
    let mut i = 0_usize;
    let mut depth = 1_usize;
    let mut quote: Option<u8> = None;
    while let Some(&b) = bytes.get(i) {
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'\'' || b == b'"' {
            quote = Some(b);
            i += 1;
            continue;
        }
        if b == b'{' {
            depth += 1;
        } else if b == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn find_text_end(rest: &str) -> usize {
    let bytes = rest.as_bytes();
    let mut i = 0_usize;
    while let Some(&b) = bytes.get(i) {
        if b == b'<' {
            return i;
        }
        if b == b'{' {
            let after_open = rest.get(i + 1..).unwrap_or("");
            if let Some(close_rel) = find_single_brace_close(after_open) {
                i += 1 + close_rel + 1;
                continue;
            }
            return bytes.len();
        }
        i += 1;
    }
    bytes.len()
}

pub(super) fn decode_html_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(rest.get(..amp).unwrap_or(""));
        let after = rest.get(amp + 1..).unwrap_or("");
        let Some(semi) = after.find(';').filter(|&s| s > 0 && s <= 10) else {
            out.push('&');
            rest = after;
            continue;
        };
        let ent = after.get(..semi).unwrap_or("");
        if let Some(ch) = resolve_entity(ent) {
            out.push(ch);
            rest = after.get(semi + 1..).unwrap_or("");
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn resolve_entity(ent: &str) -> Option<char> {
    match ent {
        "lt" => Some('<'),
        "gt" => Some('>'),
        "amp" => Some('&'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "lbrace" => Some('{'),
        "rbrace" => Some('}'),
        _ => ent
            .strip_prefix("#x")
            .or_else(|| ent.strip_prefix("#X"))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .or_else(|| {
                ent.strip_prefix('#')
                    .and_then(|num| num.parse::<u32>().ok())
            })
            .and_then(char::from_u32),
    }
}
