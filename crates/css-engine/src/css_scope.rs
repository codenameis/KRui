//! Token-accurate CSS component scoper backed by `cssparser` (`0.38`).
//!
//! Single owner of CSS scoping for `ui-macros`:
//! - Rewrites `:host` to `[data-c-root="{tag}"]` (root-only, never descendants).
//! - Distributes multi-branch `:host(.a, .b) .child` across every selector branch.
//! - Scopes `:is(...)`, `:where(...)`, `:not(...)`, `:has(...)` and `::part(...)` recursively.
//! - Preserves escapes (`\:`), attribute strings, comments, `url(...)`, and statement at-rules.
//! - Scopes `@keyframes` names and rewrites matching `animation` / `animation-name` declarations.

mod selector;

use cssparser::{ParseError, Parser, SourcePosition, Token};
use std::collections::BTreeSet;

/// Scopes a component stylesheet to `kebab_tag` while preserving CSS syntax and `@layer`/`@import`.
pub fn scope_component_css(css: &str, kebab_tag: &str) -> Result<String, String> {
    let keyframes = collect_local_keyframes(css);
    let mut out = String::with_capacity(css.len() + 128);
    rewrite_stylesheet_block(css, kebab_tag, &keyframes, &mut out);
    Ok(out)
}

fn collect_local_keyframes(css: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    collect_keyframes_in_block(css, &mut names);
    names
}

fn collect_keyframes_in_block(css: &str, names: &mut BTreeSet<String>) {
    let mut parser = Parser::new(css);
    while let Ok(tok) = parser.next_including_whitespace_and_comments() {
        let Token::AtKeyword(at) = tok else {
            continue;
        };
        let is_kf =
            at.eq_ignore_ascii_case("keyframes") || at.eq_ignore_ascii_case("-webkit-keyframes");
        let is_group = is_grouping_at_rule(at);
        if is_kf {
            if let Some(name) = read_keyframes_name(&mut parser) {
                if !name.is_empty() && !name.eq_ignore_ascii_case("none") {
                    names.insert(name);
                }
            }
            skip_until_block_or_semi(&mut parser);
        } else if is_group {
            if let Some(body) = take_next_block_body(&mut parser) {
                collect_keyframes_in_block(body, names);
            }
        } else {
            skip_until_block_or_semi(&mut parser);
        }
    }
}

fn is_grouping_at_rule(at: &str) -> bool {
    matches!(
        at.to_ascii_lowercase().as_str(),
        "media" | "supports" | "layer" | "container" | "scope"
    )
}

fn rewrite_scope_prelude(prelude: &str, kebab_tag: &str) -> String {
    let mut parser = Parser::new(prelude);
    let mut out = String::with_capacity(prelude.len() + kebab_tag.len() * 2 + 16);
    loop {
        let before = parser.position();
        let Ok(tok) = parser.next_including_whitespace_and_comments() else {
            break;
        };
        if matches!(tok, Token::ParenthesisBlock) {
            let inner = read_block_inner_slice(&mut parser).unwrap_or("");
            out.push('(');
            out.push_str(&selector::scope_selector_list(inner.trim(), kebab_tag));
            out.push(')');
        } else {
            out.push_str(slice_between(&parser, before, parser.position()));
        }
    }
    out
}

fn read_keyframes_name(parser: &mut Parser<'_>) -> Option<String> {
    loop {
        match parser.next() {
            Ok(Token::Ident(id)) => return Some(id.as_ref().to_owned()),
            Ok(Token::QuotedString(s)) => return Some(s.as_ref().to_owned()),
            Ok(Token::CurlyBracketBlock | Token::Semicolon) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

fn skip_until_block_or_semi(parser: &mut Parser<'_>) {
    while let Ok(tok) = parser.next_including_whitespace_and_comments() {
        if matches!(tok, Token::CurlyBracketBlock | Token::Semicolon) {
            break;
        }
    }
}

fn take_next_block_body<'a>(parser: &mut Parser<'a>) -> Option<&'a str> {
    while let Ok(tok) = parser.next_including_whitespace_and_comments() {
        match tok {
            Token::Semicolon => return None,
            Token::CurlyBracketBlock => return read_block_inner_slice(parser),
            _ => {}
        }
    }
    None
}

pub(super) fn read_block_inner_slice<'a>(parser: &mut Parser<'a>) -> Option<&'a str> {
    parser
        .parse_nested_block(|nested| {
            let start = nested.position();
            while nested.next_including_whitespace_and_comments().is_ok() {}
            Ok::<&'a str, ParseError<()>>(nested.slice_from(start))
        })
        .ok()
}

pub(super) fn slice_between<'a>(
    parser: &Parser<'a>,
    start: SourcePosition,
    end: SourcePosition,
) -> &'a str {
    let from_start = parser.slice_from(start);
    let tail_len = parser.slice_from(end).len();
    let keep = from_start.len().saturating_sub(tail_len);
    from_start.get(..keep).unwrap_or(from_start)
}

fn rewrite_stylesheet_block(
    css: &str,
    kebab_tag: &str,
    keyframes: &BTreeSet<String>,
    out: &mut String,
) {
    let mut parser = Parser::new(css);
    loop {
        let lead_start = parser.position();
        let Ok(first) = parser.next_including_whitespace_and_comments() else {
            out.push_str(parser.slice_from(lead_start));
            break;
        };
        match first {
            Token::WhiteSpace(_) | Token::Comment(_) => {
                out.push_str(parser.slice_from(lead_start));
            }
            Token::AtKeyword(ref at) => {
                let at_name = at.as_ref().to_owned();
                rewrite_at_rule(lead_start, &at_name, &mut parser, kebab_tag, keyframes, out);
            }
            _ => {
                rewrite_qualified_rule(lead_start, &mut parser, kebab_tag, keyframes, out);
            }
        }
    }
}

fn rewrite_at_rule(
    start: SourcePosition,
    at_name: &str,
    parser: &mut Parser<'_>,
    kebab_tag: &str,
    keyframes: &BTreeSet<String>,
    out: &mut String,
) {
    let is_kf = at_name.eq_ignore_ascii_case("keyframes")
        || at_name.eq_ignore_ascii_case("-webkit-keyframes");
    let is_group = is_grouping_at_rule(at_name);
    loop {
        let before = parser.position();
        let Ok(tok) = parser.next_including_whitespace_and_comments() else {
            out.push_str(parser.slice_from(start));
            return;
        };
        match tok {
            Token::Semicolon => {
                out.push_str(parser.slice_from(start));
                return;
            }
            Token::CurlyBracketBlock => {
                let prelude = slice_between(parser, start, before);
                let body = read_block_inner_slice(parser).unwrap_or("");
                if is_kf {
                    out.push_str(&rewrite_keyframes_prelude(prelude, kebab_tag, keyframes));
                    out.push('{');
                    out.push_str(body);
                    out.push('}');
                } else if is_group {
                    if at_name.eq_ignore_ascii_case("scope") {
                        out.push_str(&rewrite_scope_prelude(prelude, kebab_tag));
                    } else {
                        out.push_str(prelude);
                    }
                    out.push('{');
                    rewrite_stylesheet_block(body, kebab_tag, keyframes, out);
                    out.push('}');
                } else {
                    out.push_str(prelude);
                    out.push('{');
                    out.push_str(body);
                    out.push('}');
                }
                return;
            }
            Token::Function(_) | Token::ParenthesisBlock | Token::SquareBracketBlock => {
                let _ = read_block_inner_slice(parser);
            }
            _ => {}
        }
    }
}

fn rewrite_qualified_rule(
    start: SourcePosition,
    parser: &mut Parser<'_>,
    kebab_tag: &str,
    keyframes: &BTreeSet<String>,
    out: &mut String,
) {
    loop {
        let before = parser.position();
        let Ok(tok) = parser.next_including_whitespace_and_comments() else {
            out.push_str(parser.slice_from(start));
            return;
        };
        match tok {
            Token::Semicolon => {
                out.push_str(parser.slice_from(start));
                return;
            }
            Token::CurlyBracketBlock => {
                let raw_sel = slice_between(parser, start, before);
                let body = read_block_inner_slice(parser).unwrap_or("");
                let scoped_sel = selector::scope_selector_list(raw_sel.trim(), kebab_tag);
                out.push_str(&scoped_sel);
                out.push_str(" {");
                rewrite_declaration_body(body, kebab_tag, keyframes, out);
                out.push('}');
                return;
            }
            Token::Function(_) | Token::ParenthesisBlock | Token::SquareBracketBlock => {
                let _ = read_block_inner_slice(parser);
            }
            _ => {}
        }
    }
}

fn scoped_kf_name(name: &str, kebab_tag: &str) -> String {
    let suffix = format!("--{kebab_tag}");
    if name.ends_with(&suffix) {
        name.to_owned()
    } else {
        format!("{name}{suffix}")
    }
}

fn push_escaped_css_string(raw: &str, out: &mut String) {
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '"' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            '\n' => out.push_str("\\a "),
            '\r' => out.push_str("\\d "),
            '\u{000C}' => out.push_str("\\c "),
            _ => out.push(ch),
        }
    }
    out.push('"');
}

fn rewrite_keyframes_prelude(
    prelude: &str,
    kebab_tag: &str,
    keyframes: &BTreeSet<String>,
) -> String {
    let mut parser = Parser::new(prelude);
    let mut out = String::with_capacity(prelude.len() + kebab_tag.len() + 4);
    let mut replaced = false;
    loop {
        let start = parser.position();
        let matched = match parser.next_including_whitespace_and_comments() {
            Ok(Token::Ident(ref id)) if !replaced && keyframes.contains(id.as_ref()) => {
                Some((id.as_ref().to_owned(), false))
            }
            Ok(Token::QuotedString(ref s)) if !replaced && keyframes.contains(s.as_ref()) => {
                Some((s.as_ref().to_owned(), true))
            }
            Ok(_) => None,
            Err(_) => break,
        };
        if let Some((name, is_quoted)) = matched {
            let scoped = scoped_kf_name(&name, kebab_tag);
            if is_quoted {
                push_escaped_css_string(&scoped, &mut out);
            } else {
                out.push_str(&scoped);
            }
            replaced = true;
        } else {
            out.push_str(parser.slice_from(start));
        }
    }
    out
}

enum DeclTok {
    Ident(String),
    QuotedString(String),
    Colon,
    Semicolon,
    Block,
    FunctionBlock,
    ParenBlock,
    SquareBlock,
    Other,
    Eof,
}

fn copy_nested_block(parser: &mut Parser<'_>, open_slice: &str, close: char, out: &mut String) {
    out.push_str(open_slice);
    if let Some(inner) = read_block_inner_slice(parser) {
        out.push_str(inner);
        out.push(close);
    }
}

fn rewrite_declaration_body(
    body: &str,
    kebab_tag: &str,
    keyframes: &BTreeSet<String>,
    out: &mut String,
) {
    if keyframes.is_empty() {
        out.push_str(body);
        return;
    }
    let mut parser = Parser::new(body);
    let mut cur_prop: Option<String> = None;
    let mut expect_value = false;
    loop {
        let start = parser.position();
        let kind = match parser.next_including_whitespace_and_comments() {
            Ok(Token::Ident(id)) => DeclTok::Ident(id.as_ref().to_owned()),
            Ok(Token::QuotedString(s)) => DeclTok::QuotedString(s.as_ref().to_owned()),
            Ok(Token::Colon) => DeclTok::Colon,
            Ok(Token::Semicolon) => DeclTok::Semicolon,
            Ok(Token::CurlyBracketBlock) => DeclTok::Block,
            Ok(Token::Function(_)) => DeclTok::FunctionBlock,
            Ok(Token::ParenthesisBlock) => DeclTok::ParenBlock,
            Ok(Token::SquareBracketBlock) => DeclTok::SquareBlock,
            Ok(_) => DeclTok::Other,
            Err(_) => DeclTok::Eof,
        };
        match kind {
            DeclTok::Eof => break,
            DeclTok::Ident(id) if !expect_value && cur_prop.is_none() => {
                cur_prop = Some(id.to_ascii_lowercase());
                out.push_str(parser.slice_from(start));
            }
            DeclTok::Colon if cur_prop.is_some() => {
                expect_value = true;
                out.push_str(parser.slice_from(start));
            }
            DeclTok::Semicolon => {
                cur_prop = None;
                expect_value = false;
                out.push_str(parser.slice_from(start));
            }
            DeclTok::Ident(id)
                if expect_value
                    && matches!(cur_prop.as_deref(), Some("animation" | "animation-name"))
                    && keyframes.contains(&id) =>
            {
                out.push_str(&scoped_kf_name(&id, kebab_tag));
            }
            DeclTok::QuotedString(s)
                if expect_value
                    && matches!(cur_prop.as_deref(), Some("animation" | "animation-name"))
                    && keyframes.contains(&s) =>
            {
                let scoped = scoped_kf_name(&s, kebab_tag);
                push_escaped_css_string(&scoped, out);
            }
            DeclTok::FunctionBlock => {
                let open = parser.slice_from(start);
                copy_nested_block(&mut parser, open, ')', out);
            }
            DeclTok::ParenBlock => copy_nested_block(&mut parser, "(", ')', out),
            DeclTok::SquareBlock => copy_nested_block(&mut parser, "[", ']', out),
            DeclTok::Block => {
                let inner = read_block_inner_slice(&mut parser).unwrap_or("");
                out.push('{');
                rewrite_declaration_body(inner, kebab_tag, keyframes, out);
                out.push('}');
                cur_prop = None;
                expect_value = false;
            }
            _ => out.push_str(parser.slice_from(start)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::scope_component_css;

    #[test]
    fn host_scopes_to_root_attr_and_distributes_branches() {
        let css = ":host { padding: 8px; }\n:host(.a, .b) .child { color: red; }";
        let out = scope_component_css(css, "my-card").unwrap();
        assert!(
            out.contains("[data-c-root=\"my-card\"] { padding: 8px; }"),
            "got: {out:?}"
        );
        assert!(
            out.contains(".a[data-c-root=\"my-card\"] .child[data-c=\"my-card\"]"),
            "got: {out:?}"
        );
        assert!(
            out.contains(".b[data-c-root=\"my-card\"] .child[data-c=\"my-card\"]"),
            "got: {out:?}"
        );
    }

    #[test]
    fn preserves_escapes_strings_urls_and_scopes_keyframes() {
        let css = "@layer reset, base;\n.hover\\:bg:focus { animation: pulse 1s; }\na[data-u=\"]x:y\"] { background: url(https://ex.com/a/*v1*/b.svg); }\n@keyframes pulse { from { opacity: 0; } }";
        let out = scope_component_css(css, "ko-btn").unwrap();
        assert!(out.contains("@layer reset, base;"));
        assert!(out.contains(".hover\\:bg[data-c=\"ko-btn\"]:focus"));
        assert!(out.contains("animation: pulse--ko-btn 1s;"));
        assert!(
            out.contains("@keyframes pulse--ko-btn {") || out.contains("@keyframes pulse--ko-btn{")
        );
        assert!(out.contains("url(https://ex.com/a/*v1*/b.svg)"));
        assert!(out.contains("a[data-u=\"]x:y\"][data-c=\"ko-btn\"]"));
    }

    #[test]
    fn preserves_trailing_and_nested_function_calls_with_keyframes() {
        let css = "@keyframes p { to { opacity: 1; } } .x { color: var(--fg) } .y { transform: translateX(calc(10px + var(--dx))); }";
        let out = scope_component_css(css, "c").unwrap();
        assert!(
            out.contains(".x[data-c=\"c\"] { color: var(--fg) }"),
            "got: {out:?}"
        );
        assert!(
            out.contains("transform: translateX(calc(10px + var(--dx)));"),
            "got: {out:?}"
        );
    }

    #[test]
    fn has_and_part_compose_cleanly() {
        let css = ".card:has(item-chip::part(badge)) { gap: 4px; }";
        let out = scope_component_css(css, "main-page").unwrap();
        assert!(
            out.contains("[data-tag=\"item-chip\"][data-host-c=\"main-page\"] [part~=\"badge\"]")
        );
        assert!(
            out.contains("[data-tag=\"item-chip\"][data-host-c=\"main-page\"][part~=\"badge\"]")
        );
    }

    #[test]
    fn quoted_keyframes_prelude_rewrites_with_tag_suffix() {
        let css = "@keyframes \"pulse\" { from { opacity: 0; } to { opacity: 1; } }\n.x { animation: pulse 1s; animation-name: \"pulse\"; }";
        let out = scope_component_css(css, "ko-btn").unwrap();
        assert!(
            out.contains("@keyframes \"pulse--ko-btn\""),
            "expected quoted keyframes rewrite, got: {out:?}"
        );
        assert!(
            out.contains("animation: pulse--ko-btn 1s;"),
            "expected animation ref rewrite, got: {out:?}"
        );
        assert!(
            out.contains("animation-name: \"pulse--ko-btn\";"),
            "expected quoted animation-name rewrite, got: {out:?}"
        );

        let nl_css = "@keyframes \"a\\a b\" { from { opacity: 0; } to { opacity: 1; } }\n.y { animation: \"a\\a b\" 1s; animation-name: \"a\\a b\"; }";
        let nl_out = scope_component_css(nl_css, "ko-btn").unwrap();
        assert!(
            nl_out.contains("@keyframes \"a\\a b--ko-btn\"")
                && nl_out.contains("animation: \"a\\a b--ko-btn\" 1s;")
                && nl_out.contains("animation-name: \"a\\a b--ko-btn\";")
                && !nl_out.contains("\"a\nb"),
            "expected escaped LF in quoted keyframes/animation, got: {nl_out:?}"
        );
    }
}
