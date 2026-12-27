//! Shared top-level CSS tokenizers respecting brackets, quotes, escapes, and comments.

#[inline]
fn skip_escape(s: &str, i: usize) -> usize {
    let bytes = s.as_bytes();
    if bytes.get(i + 1) == Some(&b'\r') && bytes.get(i + 2) == Some(&b'\n') {
        return i + 3;
    }
    let next = s
        .get(i + 1..)
        .and_then(|rest| rest.chars().next())
        .map_or(0, char::len_utf8);
    (i + 1 + next).min(s.len())
}

#[inline]
fn is_css_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii()
}

fn skip_unquoted_url(s: &str, bytes: &[u8], i: usize, prev_ident: bool) -> Option<usize> {
    if prev_ident
        || i + 4 > bytes.len()
        || !bytes[i..i + 3].eq_ignore_ascii_case(b"url")
        || bytes[i + 3] != b'('
    {
        return None;
    }
    let mut j = i + 4;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if matches!(bytes.get(j), Some(b'"' | b'\'')) {
        return None;
    }
    while j < bytes.len() {
        if bytes[j] == b'\\' {
            j = skip_escape(s, j);
            continue;
        }
        if bytes[j] == b')' {
            return Some(j + 1);
        }
        j += 1;
    }
    Some(bytes.len())
}

#[inline]
fn skip_comment(bytes: &[u8], mut i: usize) -> usize {
    i += 2;
    while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
        i += 1;
    }
    (i + 2).min(bytes.len())
}

pub(crate) fn split_top_level_commas(s: &str) -> Vec<&str> {
    split_top_level_delim(s, b',')
}

pub(crate) fn split_top_level_slash(s: &str) -> Vec<&str> {
    split_top_level_delim(s, b'/')
}

fn split_top_level_delim(s: &str, delim: u8) -> Vec<&str> {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut start = 0_usize;
    let mut paren = 0_u32;
    let mut bracket = 0_u32;
    let mut brace = 0_u32;
    let mut quote: Option<u8> = None;
    let mut prev_ident = false;
    let mut i = 0_usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            i = skip_escape(s, i);
            prev_ident = true;
            continue;
        }
        if let Some(q) = quote {
            if b == q || matches!(b, b'\n' | b'\r' | 0x0c) {
                quote = None;
            }
            i += 1;
            prev_ident = false;
            continue;
        }
        if let Some(end) = skip_unquoted_url(s, bytes, i, prev_ident) {
            i = end;
            prev_ident = false;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i = skip_comment(bytes, i);
            prev_ident = false;
            continue;
        }
        match b {
            b'\'' | b'"' => quote = Some(b),
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            x if x == delim && paren == 0 && bracket == 0 && brace == 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
        let Some(ch) = s[i..].chars().next() else {
            break;
        };
        prev_ident = is_css_ident_char(ch);
        i += ch.len_utf8();
    }
    out.push(s[start..].trim());
    out
}

#[derive(Default)]
struct WsScanState {
    depth: u32,
    bracket: u32,
    quote: Option<u8>,
    start: Option<usize>,
    prev_ident: bool,
}

impl WsScanState {
    fn step<'a>(&mut self, s: &'a str, i: usize, out: &mut Vec<&'a str>) -> usize {
        let bytes = s.as_bytes();
        let b = bytes[i];
        if b == b'\\' {
            self.start.get_or_insert(i);
            self.prev_ident = true;
            return skip_escape(s, i);
        }
        if let Some(q) = self.quote {
            if b == q || matches!(b, b'\n' | b'\r' | 0x0c) {
                self.quote = None;
            }
            self.prev_ident = false;
            return i + 1;
        }
        if let Some(end) = skip_unquoted_url(s, bytes, i, self.prev_ident) {
            self.start.get_or_insert(i);
            self.prev_ident = false;
            return end;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            if self.depth == 0 && self.bracket == 0 {
                if let Some(st) = self.start.take() {
                    out.push(&s[st..i]);
                }
            } else {
                self.start.get_or_insert(i);
            }
            self.prev_ident = false;
            return skip_comment(bytes, i);
        }
        if b.is_ascii_whitespace() && self.depth == 0 && self.bracket == 0 {
            if let Some(st) = self.start.take() {
                out.push(&s[st..i]);
            }
            self.prev_ident = false;
            return i + 1;
        }
        self.start.get_or_insert(i);
        match b {
            b'\'' | b'"' => self.quote = Some(b),
            b'(' => self.depth += 1,
            b')' => self.depth = self.depth.saturating_sub(1),
            b'[' => self.bracket += 1,
            b']' => self.bracket = self.bracket.saturating_sub(1),
            _ => {}
        }
        let Some(ch) = s[i..].chars().next() else {
            return s.len();
        };
        self.prev_ident = is_css_ident_char(ch);
        i + ch.len_utf8()
    }
}

pub(crate) fn split_top_level_ws(s: &str) -> Vec<&str> {
    let mut st = WsScanState::default();
    let mut out = Vec::new();
    let mut i = 0_usize;
    while i < s.len() {
        i = st.step(s, i, &mut out);
    }
    if let Some(start) = st.start {
        out.push(&s[start..]);
    }
    out
}

pub(crate) fn split_outer_function(s: &str) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    let mut quote: Option<u8> = None;
    let mut open: Option<usize> = None;
    let mut depth = 0_u32;
    let mut prev_ident = false;
    let mut i = 0_usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            i = skip_escape(s, i);
            prev_ident = true;
            continue;
        }
        if let Some(q) = quote {
            if b == q || matches!(b, b'\n' | b'\r' | 0x0c) {
                quote = None;
            }
            i += 1;
            prev_ident = false;
            continue;
        }
        if open.is_some() {
            if let Some(end) = skip_unquoted_url(s, bytes, i, prev_ident) {
                i = end;
                prev_ident = false;
                continue;
            }
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i = skip_comment(bytes, i);
            prev_ident = false;
            continue;
        }
        match b {
            b'\'' | b'"' => quote = Some(b),
            b'(' => {
                if open.is_none() {
                    open = Some(i);
                }
                depth += 1;
            }
            b')' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    let op = open?;
                    return (i + 1 == bytes.len())
                        .then(|| (s[..op].trim(), &s[op + 1..bytes.len() - 1]));
                }
            }
            _ => {}
        }
        let Some(ch) = s[i..].chars().next() else {
            break;
        };
        prev_ident = is_css_ident_char(ch);
        i += ch.len_utf8();
    }
    None
}

pub(crate) fn contains_var_ascii(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut quote: Option<u8> = None;
    let mut prev_ident = false;
    let mut i = 0_usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            let next_non_nl = s
                .get(i + 1..)
                .and_then(|rest| rest.chars().next())
                .is_some_and(|c| !matches!(c, '\n' | '\r' | '\u{000C}'));
            i = skip_escape(s, i);
            prev_ident = next_non_nl;
            continue;
        }
        if let Some(q) = quote {
            if b == q || matches!(b, b'\n' | b'\r' | 0x0c) {
                quote = None;
            }
            i += 1;
            prev_ident = false;
            continue;
        }
        if let Some(end) = skip_unquoted_url(s, bytes, i, prev_ident) {
            i = end;
            prev_ident = false;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i = skip_comment(bytes, i);
            prev_ident = false;
            continue;
        }
        if b == b'\'' || b == b'"' {
            quote = Some(b);
            i += 1;
            prev_ident = false;
            continue;
        }
        if !prev_ident
            && i + 4 <= bytes.len()
            && bytes[i..i + 3].eq_ignore_ascii_case(b"var")
            && bytes[i + 3] == b'('
        {
            return true;
        }
        let Some(ch) = s[i..].chars().next() else {
            break;
        };
        prev_ident = is_css_ident_char(ch);
        i += ch.len_utf8();
    }
    false
}

/// Strips CSS `/* ... */` comments outside strings, escapes, and unquoted `url(...)`.
pub(crate) fn strip_css_comments(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains("/*") {
        return std::borrow::Cow::Borrowed(s);
    }
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut quote: Option<u8> = None;
    let mut prev_ident = false;
    let mut i = 0_usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            let end = skip_escape(s, i);
            out.push_str(&s[i..end]);
            prev_ident = true;
            i = end;
            continue;
        }
        if let Some(q) = quote {
            if b == q || matches!(b, b'\n' | b'\r' | 0x0c) {
                quote = None;
            }
            let Some(ch) = s[i..].chars().next() else {
                break;
            };
            out.push(ch);
            prev_ident = false;
            i += ch.len_utf8();
            continue;
        }
        if let Some(end) = skip_unquoted_url(s, bytes, i, prev_ident) {
            out.push_str(&s[i..end]);
            prev_ident = false;
            i = end;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let end = skip_comment(bytes, i);
            let prev_non_ws = out
                .as_bytes()
                .last()
                .is_some_and(|b| !b.is_ascii_whitespace());
            let next_non_ws = bytes.get(end).is_some_and(|b| !b.is_ascii_whitespace());
            if prev_non_ws && next_non_ws {
                out.push(' ');
            }
            prev_ident = false;
            i = end;
            continue;
        }
        if b == b'\'' || b == b'"' {
            quote = Some(b);
            out.push(b as char);
            prev_ident = false;
            i += 1;
            continue;
        }
        let Some(ch) = s[i..].chars().next() else {
            break;
        };
        out.push(ch);
        prev_ident = is_css_ident_char(ch);
        i += ch.len_utf8();
    }
    std::borrow::Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_commas_ignoring_brackets_quotes_escapes_and_comments() {
        let parts =
            split_top_level_commas(r#"a(1, 2), [x, y], "p,\",q", 'r,s', /* c,d */ {m, n}, z"#);
        assert_eq!(
            parts,
            vec![
                "a(1, 2)",
                "[x, y]",
                r#""p,\",q""#,
                "'r,s'",
                "/* c,d */ {m, n}",
                "z"
            ]
        );
        assert_eq!(split_top_level_commas("a, "), vec!["a", ""]);
        assert_eq!(
            split_top_level_commas(r#"foo\,bar, baz\"qux"#),
            vec![r#"foo\,bar"#, r#"baz\"qux"#]
        );
        assert!(!contains_var_ascii(
            r#""var(--a)" /* var(--b) */ foo-var(--c)"#
        ));
        assert!(contains_var_ascii("rgb(var(--r), 0, 0)"));
        assert!(contains_var_ascii("url(a/*,b) var(--x)"));
        assert!(contains_var_ascii("가url(a var(--x))"));
        assert!(!contains_var_ascii("가var(--x)"));
        assert!(contains_var_ascii("\"unclosed\nvar(--x)"));
        assert_eq!(
            strip_css_comments("/* c */ base, theme").as_ref(),
            " base, theme"
        );
        assert_eq!(
            strip_css_comments("from /* c */, 50%").as_ref(),
            "from , 50%"
        );
        assert_eq!(strip_css_comments("foo/*c*/bar").as_ref(), "foo bar");
        assert_eq!(
            strip_css_comments("\"한글/*keep*/\" /* drop */ fade").as_ref(),
            "\"한글/*keep*/\"  fade"
        );
        assert_eq!(split_outer_function("fn(a, ')')"), Some(("fn", "a, ')'")));
    }

    #[test]
    fn handles_crlf_escape_and_comments_inside_functions() {
        assert_eq!(split_top_level_commas("\\\r\na, b"), vec!["\\\r\na", "b"]);
        assert_eq!(
            split_top_level_ws("fn(a/*c*/b) d"),
            vec!["fn(a/*c*/b)", "d"]
        );
    }
}
