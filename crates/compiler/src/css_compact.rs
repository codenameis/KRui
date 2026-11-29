//! Pure lexical CSS compaction for release binaries.
//!
//! Strips comments and redundant formatting whitespace outside string literals
//! and unquoted `url(...)` values without parsing/re-serializing selectors, units,
//! or duplicate fallback declarations.

/// Compacts CSS source for release builds by removing comments and redundant whitespace
/// while preserving all selectors, escapes, custom-property space toggles, units, and fallbacks.
pub fn compact_css_for_release(css: &str) -> String {
    CssCompactor::new(css).run()
}

struct CssCompactor<'a> {
    css: &'a str,
    bytes: &'a [u8],
    out: String,
    pending_space: bool,
    suppress_next_space: bool,
}

impl<'a> CssCompactor<'a> {
    fn new(css: &'a str) -> Self {
        Self {
            css,
            bytes: css.as_bytes(),
            out: String::with_capacity(css.len()),
            pending_space: false,
            suppress_next_space: false,
        }
    }

    fn run(mut self) -> String {
        let mut i = 0;
        while i < self.bytes.len() {
            let b = self.bytes[i];
            if is_css_ascii_ws(b) {
                if !self.suppress_next_space {
                    self.pending_space = true;
                }
                i += 1;
                continue;
            }
            if b == b'/' && self.bytes.get(i + 1) == Some(&b'*') {
                i = self.skip_comment(i);
                continue;
            }
            if matches!(b, b'"' | b'\'') {
                i = self.consume_string(i, b);
                continue;
            }
            if matches!(b, b'u' | b'U') && self.is_unquoted_url_start(i) {
                i = self.consume_unquoted_url(i);
                continue;
            }
            if b == b'\\' {
                i = self.consume_escape(i);
                continue;
            }
            if matches!(b, b'{' | b'}' | b';') {
                self.emit_structural(b as char);
                i += 1;
                continue;
            }
            self.flush_space();
            i = self.copy_char_at(i);
        }
        self.out
    }

    fn flush_space(&mut self) {
        if self.pending_space {
            if !self.out.is_empty() {
                self.out.push(' ');
            }
            self.pending_space = false;
        }
        self.suppress_next_space = false;
    }

    fn emit_structural(&mut self, ch: char) {
        if ch == '{' {
            self.pending_space = false;
        } else if self.pending_space {
            // Preserve custom-property space toggles such as `--tw-ring-inset: ;`.
            if self.out.as_bytes().last() == Some(&b':') {
                self.out.push(' ');
            }
            self.pending_space = false;
        }
        self.out.push(ch);
        self.suppress_next_space = true;
    }

    fn skip_comment(&mut self, i: usize) -> usize {
        let next = match self.css.get(i + 2..).and_then(|s| s.find("*/")) {
            Some(rel) => i + 4 + rel,
            None => self.bytes.len(),
        };
        if !self.pending_space && !self.suppress_next_space {
            let prev_tok = self
                .out
                .as_bytes()
                .last()
                .copied()
                .is_some_and(is_css_token_char);
            let next_tok = self.bytes.get(next).copied().is_some_and(is_css_token_char);
            if prev_tok && next_tok {
                self.pending_space = true;
            }
        }
        next
    }

    fn consume_string(&mut self, mut i: usize, quote: u8) -> usize {
        self.flush_space();
        self.out.push(quote as char);
        i += 1;
        while i < self.bytes.len() {
            let b = self.bytes[i];
            if b == b'\\' {
                i = self.copy_escaped_step(i);
                continue;
            }
            if b == quote {
                self.out.push(quote as char);
                return i + 1;
            }
            i = self.copy_char_at(i);
        }
        i
    }

    fn consume_escape(&mut self, i: usize) -> usize {
        self.flush_space();
        self.copy_escaped_step(i)
    }

    fn copy_escaped_step(&mut self, i: usize) -> usize {
        self.out.push('\\');
        let next = i + 1;
        if next >= self.bytes.len() {
            return next;
        }
        if matches!(self.bytes[next], b'\n' | b'\r' | b'\x0c') {
            return next;
        }
        self.copy_char_at(next)
    }

    fn is_unquoted_url_start(&self, i: usize) -> bool {
        let Some(prefix) = self.css.get(i..i + 4) else {
            return false;
        };
        if !prefix.eq_ignore_ascii_case("url(") {
            return false;
        }
        if i > 0 && is_css_token_char(self.bytes[i - 1]) {
            return false;
        }
        let mut j = i + 4;
        while j < self.bytes.len() && is_css_ascii_ws(self.bytes[j]) {
            j += 1;
        }
        !matches!(self.bytes.get(j), Some(b'"' | b'\''))
    }

    fn consume_unquoted_url(&mut self, i: usize) -> usize {
        self.flush_space();
        if let Some(prefix) = self.css.get(i..i + 4) {
            self.out.push_str(prefix);
        }
        let (mut j, mut depth) = (i + 4, 1usize);
        while j < self.bytes.len() {
            let b = self.bytes[j];
            if b == b'\\' {
                j = self.copy_escaped_step(j);
                continue;
            }
            if b == b'(' {
                depth += 1;
                self.out.push('(');
                j += 1;
                continue;
            }
            if b == b')' {
                self.out.push(')');
                j += 1;
                depth -= 1;
                if depth == 0 {
                    return j;
                }
                continue;
            }
            j = self.copy_char_at(j);
        }
        j
    }

    fn copy_char_at(&mut self, i: usize) -> usize {
        if self.bytes[i].is_ascii() {
            self.out.push(self.bytes[i] as char);
            return i + 1;
        }
        let Some(ch) = self.css.get(i..).and_then(|s| s.chars().next()) else {
            return self.bytes.len();
        };
        self.out.push(ch);
        i + ch.len_utf8()
    }
}

fn is_css_ascii_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')
}

fn is_css_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'%' | b'\\') || b >= 0x80
}

#[cfg(test)]
mod tests {
    use super::compact_css_for_release;

    #[test]
    fn strips_comments_while_preserving_token_boundaries_and_selectors() {
        assert_eq!(
            compact_css_for_release("  /* banner */\n  .a { color: red; }\n"),
            ".a{color: red;}"
        );
        assert_eq!(
            compact_css_for_release(".a/*c*/.b { padding: 1px/*c*/solid; }"),
            ".a.b{padding: 1px solid;}"
        );
        assert_eq!(
            compact_css_for_release(".x { border: 1px/*a*//*b*/solid; }"),
            ".x{border: 1px solid;}"
        );
        assert_eq!(
            compact_css_for_release(".a { color: blue; } /* unclosed"),
            ".a{color: blue;}"
        );
    }

    #[test]
    fn preserves_fallbacks_units_calc_descendants_and_space_toggles() {
        let css = r#"
            div :hover {
                width: 100%;
                width: fit-content;
                height: calc(100% - 0px);
                --tw-ring-inset: ;
                --tw-empty: }
        "#;
        let out = compact_css_for_release(css);
        assert!(out.starts_with("div :hover{"));
        assert!(out.contains("width: 100%;width: fit-content;"));
        assert!(out.contains("height: calc(100% - 0px);"));
        assert!(out.contains("--tw-ring-inset: ;"));
        assert!(out.contains("--tw-empty: }"));
    }

    #[test]
    fn preserves_strings_unquoted_urls_escaped_selectors_and_utf8() {
        let css = r#"
            /* 한국어 주석 */
            .before\:content-\[\"hi\"\]:before {
                content: "/* literal */  spaces";
                font-family: 'Noto Sans KR', "맑은 고딕";
                background-image: URL(data:image/svg+xml;utf8,<svg>/*x*/</svg>);
            }
        "#;
        let out = compact_css_for_release(css);
        assert!(!out.contains("한국어 주석"));
        assert!(out.contains(r#".before\:content-\[\"hi\"\]:before{"#));
        assert!(out.contains(r#"content: "/* literal */  spaces";"#));
        assert!(out.contains(r#"font-family: 'Noto Sans KR', "맑은 고딕";"#));
        assert!(out.contains("URL(data:image/svg+xml;utf8,<svg>/*x*/</svg>);"));
    }

    #[test]
    fn does_not_misclassify_custom_url_functions_or_quoted_urls() {
        let css = ".x { a: my-url(  foo  ); b: url(  'a.png'  ); }";
        let out = compact_css_for_release(css);
        assert_eq!(out, ".x{a: my-url( foo );b: url( 'a.png' );}");
    }
}
