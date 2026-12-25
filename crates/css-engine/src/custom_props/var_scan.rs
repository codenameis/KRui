//! Escape-, quote-, comment-, and `url()`-aware scanning helpers for CSS `var(...)` evaluation.

use std::borrow::Cow;

pub(super) fn is_css_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C')
}

pub(super) fn is_css_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii()
}

pub(super) fn advance_css_ignored_span(bytes: &[u8], i: usize) -> Option<usize> {
    let &b = bytes.get(i)?;
    if b == b'"' || b == b'\'' {
        let mut j = i + 1;
        while j < bytes.len() {
            let ch = bytes[j];
            if ch == b'\\' {
                j = if bytes.get(j + 1) == Some(&b'\r') && bytes.get(j + 2) == Some(&b'\n') {
                    j + 3
                } else {
                    (j + 2).min(bytes.len())
                };
                continue;
            }
            if ch == b || matches!(ch, b'\n' | b'\r' | b'\x0C') {
                return Some(j + 1);
            }
            j += 1;
        }
        return Some(bytes.len());
    }
    if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
        let mut j = i + 2;
        while j + 1 < bytes.len() {
            if bytes[j] == b'*' && bytes[j + 1] == b'/' {
                return Some(j + 2);
            }
            j += 1;
        }
        return Some(bytes.len());
    }
    None
}

pub(super) fn advance_css_outside_escape(
    s: &str,
    bytes: &[u8],
    i: usize,
    prev_is_ident: bool,
) -> Option<(usize, bool)> {
    if bytes.get(i) == Some(&b'\\') {
        let next = s.get(i + 1..)?.chars().next()?;
        if !matches!(next, '\n' | '\r' | '\u{000C}') {
            return Some((i + 1 + next.len_utf8(), true));
        }
        return Some((i + 1, false));
    }
    if !prev_is_ident
        && i + 4 <= bytes.len()
        && bytes[i].eq_ignore_ascii_case(&b'u')
        && bytes[i + 1].eq_ignore_ascii_case(&b'r')
        && bytes[i + 2].eq_ignore_ascii_case(&b'l')
        && bytes[i + 3] == b'('
    {
        let mut j = i + 4;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if matches!(bytes.get(j), Some(b'"' | b'\'')) {
            return None;
        }
        while j < bytes.len() {
            if bytes[j] == b'\\' {
                let next_len = s
                    .get(j + 1..)
                    .and_then(|t| t.chars().next())
                    .map_or(0, char::len_utf8);
                j = (j + 1 + next_len).min(bytes.len());
                continue;
            }
            if bytes[j] == b')' {
                return Some((j + 1, false));
            }
            j += 1;
        }
        return Some((bytes.len(), false));
    }
    None
}

pub(super) fn strip_css_comments_trimmed(raw: &str) -> Cow<'_, str> {
    if !raw.contains("/*") && !raw.contains('\\') {
        return Cow::Borrowed(raw.trim_matches(is_css_ws));
    }
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0_usize;
    let mut trim_end = 0_usize;
    let mut prev_is_ident = false;
    while i < bytes.len() {
        if let Some((end, ended_ident)) = advance_css_outside_escape(raw, bytes, i, prev_is_ident) {
            out.push_str(&raw[i..end]);
            trim_end = out.len();
            i = end;
            prev_is_ident = ended_ident;
        } else if matches!(bytes[i], b'"' | b'\'') {
            let end = advance_css_ignored_span(bytes, i).unwrap_or(bytes.len());
            out.push_str(&raw[i..end]);
            trim_end = out.len();
            i = end;
            prev_is_ident = false;
        } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let end = advance_css_ignored_span(bytes, i).unwrap_or(bytes.len());
            if trim_end > 0 {
                out.push(' ');
            }
            i = end;
            prev_is_ident = false;
        } else if let Some(ch) = raw[i..].chars().next() {
            if trim_end > 0 || !is_css_ws(ch) {
                out.push(ch);
                if !is_css_ws(ch) {
                    trim_end = out.len();
                }
            }
            i += ch.len_utf8();
            prev_is_ident = is_css_ident_char(ch);
        } else {
            break;
        }
    }
    out.truncate(trim_end);
    Cow::Owned(out)
}

pub(super) fn is_valid_var_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("--") else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some(esc) if !matches!(esc, '\n' | '\r' | '\u{000C}') => continue,
                _ => return false,
            }
        }
        let ok = c.is_ascii_alphanumeric()
            || c == '-'
            || c == '_'
            || (!c.is_ascii() && !c.is_whitespace() && !c.is_control());
        if !ok {
            return false;
        }
    }
    true
}

pub(super) fn match_var_call_at(s: &str, pos: usize, prev_is_ident: bool) -> Option<usize> {
    if prev_is_ident {
        return None;
    }
    let b = s.as_bytes();
    if pos + 4 > b.len() {
        return None;
    }
    let ok = b[pos].eq_ignore_ascii_case(&b'v')
        && b[pos + 1].eq_ignore_ascii_case(&b'a')
        && b[pos + 2].eq_ignore_ascii_case(&b'r')
        && b[pos + 3] == b'(';
    ok.then_some(pos + 3)
}

pub(super) fn find_matching_paren(s: &str, open_pos: usize) -> Option<usize> {
    let mut depth = 0_u32;
    let bytes = s.as_bytes();
    let mut i = open_pos;
    let mut prev_is_ident = false;
    while i < bytes.len() {
        let adv = advance_css_outside_escape(s, bytes, i, prev_is_ident)
            .or_else(|| advance_css_ignored_span(bytes, i).map(|end| (end, false)));
        if let Some((end, ended_ident)) = adv {
            i = end;
            prev_is_ident = ended_ident;
            continue;
        }
        match bytes[i] {
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        let ch = s[i..].chars().next()?;
        prev_is_ident = is_css_ident_char(ch);
        i += ch.len_utf8();
    }
    None
}

pub(super) fn split_first_comma(s: &str) -> (&str, Option<&str>) {
    let mut depth = 0_u32;
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut prev_is_ident = false;
    while i < bytes.len() {
        let adv = advance_css_outside_escape(s, bytes, i, prev_is_ident)
            .or_else(|| advance_css_ignored_span(bytes, i).map(|end| (end, false)));
        if let Some((end, ended_ident)) = adv {
            i = end;
            prev_is_ident = ended_ident;
            continue;
        }
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => return (&s[..i], Some(&s[i + 1..])),
            _ => {}
        }
        let Some(ch) = s[i..].chars().next() else {
            break;
        };
        prev_is_ident = is_css_ident_char(ch);
        i += ch.len_utf8();
    }
    (s, None)
}
