//! Lightweight standalone SVG XML attribute and tag scanner (`svg-runtime` feature).

#[derive(Debug)]
pub(crate) struct OpenTag {
    pub(crate) tag: String,
    pub(crate) attrs: Vec<(String, String)>,
    pub(crate) self_closing: bool,
}

const MAX_SKIP_DEPTH: usize = 64;

pub(crate) fn find_attr<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

pub(crate) fn skip_ws_comments_pis(src: &str, cursor: &mut usize) -> Result<(), String> {
    while *cursor < src.len() {
        let rest = &src[*cursor..];
        let trimmed = rest.trim_start();
        let skipped = rest.len() - trimmed.len();
        if skipped > 0 {
            *cursor += skipped;
            continue;
        }
        if let Some(after_cmt) = rest.strip_prefix("<!--") {
            let end = after_cmt
                .find("-->")
                .ok_or_else(|| "unclosed XML comment in SVG".to_string())?;
            *cursor += 4 + end + 3;
            continue;
        }
        if let Some(after_pi) = rest.strip_prefix("<?") {
            let end = after_pi
                .find("?>")
                .ok_or_else(|| "unclosed XML processing instruction in SVG".to_string())?;
            *cursor += 2 + end + 2;
            continue;
        }
        if let Some(after_cdata) = rest.strip_prefix("<![CDATA[") {
            let end = after_cdata
                .find("]]>")
                .ok_or_else(|| "unclosed CDATA section in SVG".to_string())?;
            *cursor += 9 + end + 3;
            continue;
        }
        if rest.starts_with("<!") {
            let end = find_xml_decl_end(rest)
                .ok_or_else(|| "unclosed XML declaration in SVG".to_string())?;
            *cursor += end + 1;
            continue;
        }
        break;
    }
    Ok(())
}

fn find_xml_decl_end(rest: &str) -> Option<usize> {
    let mut bracket_depth = 0_u32;
    let mut in_quote: Option<char> = None;
    for (idx, ch) in rest.char_indices() {
        if let Some(q) = in_quote {
            if ch == q {
                in_quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => in_quote = Some(ch),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            '>' if bracket_depth == 0 => return Some(idx),
            _ => {}
        }
    }
    None
}

pub(crate) fn parse_open_tag(src: &str, cursor: &mut usize) -> Result<OpenTag, String> {
    let mut pos = *cursor + 1;
    let rest = &src[pos..];
    let name_len = rest
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(rest.len());
    if name_len == 0 {
        return Err("empty SVG XML tag name".to_string());
    }
    let tag = rest[..name_len].to_string();
    pos += name_len;
    let attrs = parse_tag_attrs(src, &mut pos)?;
    let self_closing = src[pos..].starts_with('/');
    if self_closing {
        pos += 1;
    }
    if !src[pos..].starts_with('>') {
        return Err(format!("unclosed `<{tag}>` tag in SVG"));
    }
    pos += 1;
    *cursor = pos;
    Ok(OpenTag {
        tag,
        attrs,
        self_closing,
    })
}

fn parse_tag_attrs(src: &str, cursor: &mut usize) -> Result<Vec<(String, String)>, String> {
    let mut attrs = Vec::new();
    while *cursor < src.len() {
        let trimmed = src[*cursor..].trim_start();
        *cursor += src[*cursor..].len() - trimmed.len();
        let rest = &src[*cursor..];
        if rest.is_empty() || rest.starts_with('>') || rest.starts_with('/') {
            break;
        }
        let eq_or_end = rest
            .find(|c: char| c.is_whitespace() || c == '=' || c == '>' || c == '/')
            .unwrap_or(rest.len());
        if eq_or_end == 0 {
            *cursor += 1;
            continue;
        }
        let key = rest[..eq_or_end].to_ascii_lowercase();
        *cursor += eq_or_end;
        let ws = src[*cursor..].len() - src[*cursor..].trim_start().len();
        *cursor += ws;
        let val = if src[*cursor..].starts_with('=') {
            *cursor += 1;
            parse_attr_value(src, cursor)?
        } else {
            String::new()
        };
        attrs.push((key, val));
    }
    Ok(attrs)
}

fn parse_attr_value(src: &str, cursor: &mut usize) -> Result<String, String> {
    let ws = src[*cursor..].len() - src[*cursor..].trim_start().len();
    *cursor += ws;
    let rest = &src[*cursor..];
    let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else {
        let len = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        *cursor += len;
        return Ok(rest[..len].to_string());
    };
    *cursor += 1;
    let inner = &src[*cursor..];
    let end = inner
        .find(quote)
        .ok_or_else(|| "unterminated SVG attribute value".to_string())?;
    let val = inner[..end].to_string();
    *cursor += end + 1;
    Ok(val)
}

pub(crate) fn consume_closing_tag(src: &str, cursor: &mut usize) {
    if let Some(gt) = src[*cursor..].find('>') {
        *cursor += gt + 1;
    } else {
        *cursor = src.len();
    }
}

pub(crate) fn skip_until_closing_tag(src: &str, cursor: &mut usize, tag: &str, depth: usize) {
    if depth > MAX_SKIP_DEPTH {
        *cursor = src.len();
        return;
    }
    let raw_text_mode = tag.eq_ignore_ascii_case("script") || tag.eq_ignore_ascii_case("style");
    let needle_close = format!("</{tag}");
    let needle_open = format!("<{tag}");
    let close_bytes = needle_close.as_bytes();
    let open_bytes = needle_open.as_bytes();
    let mut nested = 1usize;
    while *cursor < src.len() {
        let Some(rest) = src.get(*cursor..) else {
            break;
        };
        let rest_bytes = rest.as_bytes();
        if !raw_text_mode && rest_bytes.starts_with(b"<!--") {
            match rest[4..].find("-->") {
                Some(rel) => *cursor += 4 + rel + 3,
                None => *cursor = src.len(),
            }
            continue;
        }
        if !raw_text_mode && rest_bytes.starts_with(b"<![CDATA[") {
            match rest[9..].find("]]>") {
                Some(rel) => *cursor += 9 + rel + 3,
                None => *cursor = src.len(),
            }
            continue;
        }
        if rest_bytes.len() >= close_bytes.len()
            && rest_bytes[..close_bytes.len()].eq_ignore_ascii_case(close_bytes)
            && rest_bytes
                .get(close_bytes.len())
                .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>')
        {
            consume_closing_tag(src, cursor);
            nested -= 1;
            if nested == 0 {
                return;
            }
            continue;
        }
        if !raw_text_mode
            && rest_bytes.len() > open_bytes.len()
            && rest_bytes[..open_bytes.len()].eq_ignore_ascii_case(open_bytes)
            && rest_bytes
                .get(open_bytes.len())
                .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/')
            && let Ok(open) = parse_open_tag(src, cursor)
        {
            if !open.self_closing {
                nested += 1;
            }
            continue;
        }
        if !raw_text_mode
            && rest_bytes.len() > 1
            && rest_bytes[0] == b'<'
            && (rest_bytes[1].is_ascii_alphabetic()
                || rest_bytes[1] == b'_'
                || rest_bytes[1] == b':')
        {
            skip_quoted_open_tag(src, cursor);
            continue;
        }
        *cursor += rest.chars().next().map_or(1, char::len_utf8);
    }
}

fn skip_quoted_open_tag(src: &str, cursor: &mut usize) {
    let bytes = src.as_bytes();
    let mut i = *cursor;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            *cursor = i + 1;
            return;
        }
        i += 1;
    }
    *cursor = bytes.len();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_scanner_handles_doctype_cdata_atomic_cursor_and_raw_script() {
        let doc = "<!DOCTYPE svg [ <!ENTITY x \">\"> ]><![CDATA[<bad/>]]><svg>";
        let mut c = 0;
        skip_ws_comments_pis(doc, &mut c).expect("skip doctype and cdata");
        assert_eq!(&doc[c..], "<svg>");

        let broken = "<rect x=\"unterminated";
        let mut bc = 0;
        let err = parse_open_tag(broken, &mut bc).expect_err("unterminated attr must fail");
        assert!(!err.is_empty());
        assert_eq!(bc, 0);

        let script = "let s = \"<!--\";</script><path/>";
        let mut sc = 0;
        skip_until_closing_tag(script, &mut sc, "script", 0);
        assert_eq!(&script[sc..], "<path/>");
    }
}
