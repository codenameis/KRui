//! Character-level `.htmlx` tokenizer and recursive-descent raw element reader.

use super::rules::{RawAttr, is_void_tag};
use proc_macro2::Span;

#[derive(Clone)]
pub(super) enum RawNode {
    Element {
        tag: String,
        attrs: Vec<RawAttr>,
        children: Vec<RawNode>,
    },
    Text(String),
}

pub(super) struct HtmlxReader<'a> {
    src: &'a str,
    pos: usize,
    span: Span,
}

impl<'a> HtmlxReader<'a> {
    pub(super) fn new(src: &'a str, span: Span) -> Self {
        Self { src, pos: 0, span }
    }

    fn rest(&self) -> &str {
        self.src.get(self.pos..).unwrap_or("")
    }

    pub(super) fn parse_children(
        &mut self,
        closing_tag: Option<&str>,
    ) -> syn::Result<Vec<RawNode>> {
        let mut nodes = Vec::new();
        while self.pos < self.src.len() {
            if self.rest().starts_with("<!--") {
                self.consume_comment()?;
                continue;
            }
            if self.rest().starts_with("</") {
                let end_tag = self.parse_closing_tag()?;
                if let Some(expected) = closing_tag {
                    if end_tag != expected {
                        return Err(syn::Error::new(
                            self.span,
                            format!(
                                "mismatched closing tag `</{end_tag}>`, expected `</{expected}>`"
                            ),
                        ));
                    }
                    return Ok(nodes);
                }
                return Err(syn::Error::new(
                    self.span,
                    format!("unexpected closing tag `</{end_tag}>`"),
                ));
            }
            if self.rest().starts_with('<') {
                nodes.push(self.parse_element()?);
            } else {
                let end = find_text_end(self.rest());
                let raw = &self.rest()[..end];
                nodes.push(RawNode::Text(raw.to_string()));
                self.pos += end;
            }
        }
        if let Some(expected) = closing_tag {
            return Err(syn::Error::new(
                self.span,
                format!("unclosed tag `<{expected}>` in `.htmlx`"),
            ));
        }
        Ok(nodes)
    }

    fn consume_comment(&mut self) -> syn::Result<()> {
        let after = &self.rest()[4..];
        let Some(end) = after.find("-->") else {
            return Err(syn::Error::new(
                self.span,
                "unclosed HTML comment in `.htmlx`",
            ));
        };
        self.pos += 4 + end + 3;
        Ok(())
    }

    fn parse_closing_tag(&mut self) -> syn::Result<String> {
        self.pos += 2;
        self.skip_ws();
        let name = self.read_name()?;
        self.skip_ws();
        if !self.rest().starts_with('>') {
            return Err(syn::Error::new(
                self.span,
                "expected `>` after closing tag name",
            ));
        }
        self.pos += 1;
        Ok(name)
    }

    fn parse_element(&mut self) -> syn::Result<RawNode> {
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
                return Err(syn::Error::new(
                    self.span,
                    format!("unclosed start tag `<{tag}>`"),
                ));
            }
            attrs.push(self.read_attr()?);
        }
        let children = if self_closing || is_void_tag(&tag) {
            Vec::new()
        } else {
            self.parse_children(Some(&tag))?
        };
        Ok(RawNode::Element {
            tag,
            attrs,
            children,
        })
    }

    fn read_name(&mut self) -> syn::Result<String> {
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
            return Err(syn::Error::new(
                self.span,
                "expected tag or attribute name in `.htmlx`",
            ));
        }
        Ok(self.src[start..self.pos].to_string())
    }

    fn read_attr(&mut self) -> syn::Result<RawAttr> {
        let name = self.read_name()?;
        self.skip_ws();
        let value = if self.rest().starts_with('=') {
            self.pos += 1;
            self.skip_ws();
            Some(self.read_attr_value()?)
        } else {
            None
        };
        Ok(RawAttr { name, value })
    }

    fn read_attr_value(&mut self) -> syn::Result<String> {
        let Some(quote) = self.rest().chars().next() else {
            return Err(syn::Error::new(self.span, "expected attribute value"));
        };
        if quote != '"' && quote != '\'' {
            return Err(syn::Error::new(
                self.span,
                "attribute values in `.htmlx` must be quoted",
            ));
        }
        self.pos += 1;
        let Some(end) = self.rest().find(quote) else {
            return Err(syn::Error::new(
                self.span,
                "unterminated attribute quote in `.htmlx`",
            ));
        };
        let val = decode_html_entities(&self.rest()[..end]);
        self.pos += end + 1;
        Ok(val)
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

pub(super) fn find_interp_close(after_open: &str) -> Option<usize> {
    let bytes = after_open.as_bytes();
    let mut i = 0_usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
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
        if b == b'}' && i + 1 < bytes.len() && bytes[i + 1] == b'}' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_text_end(rest: &str) -> usize {
    let bytes = rest.as_bytes();
    let mut i = 0_usize;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            return i;
        }
        if i + 1 < bytes.len() && bytes[i] == b'{' && bytes[i + 1] == b'{' {
            let after_open = &rest[i + 2..];
            if let Some(close_rel) = find_interp_close(after_open) {
                i += 2 + close_rel + 2;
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
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';').filter(|&s| s > 0 && s <= 10) else {
            out.push('&');
            rest = after;
            continue;
        };
        let ent = &after[..semi];
        if let Some(ch) = resolve_entity(ent) {
            out.push(ch);
            rest = &after[semi + 1..];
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
        _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16)
            .ok()
            .and_then(char::from_u32),
        _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
        _ => None,
    }
}
