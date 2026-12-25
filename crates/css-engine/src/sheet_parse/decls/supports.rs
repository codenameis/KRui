//! Known CSS property registry, `var()` syntax validation, and viewport/container unit scans.

use crate::rule_index::{RawDeclaration, SheetFlags};

const KNOWN_CSS_PROPS: &[&str] = &[
    "all",
    "display",
    "position",
    "box-sizing",
    "overflow",
    "overflow-x",
    "overflow-y",
    "z-index",
    "aspect-ratio",
    "width",
    "height",
    "min-width",
    "min-height",
    "max-width",
    "max-height",
    "inline-size",
    "block-size",
    "min-inline-size",
    "min-block-size",
    "max-inline-size",
    "max-block-size",
    "top",
    "right",
    "bottom",
    "left",
    "inset",
    "inset-inline",
    "inset-inline-start",
    "inset-inline-end",
    "inset-block",
    "inset-block-start",
    "inset-block-end",
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "margin-inline",
    "margin-inline-start",
    "margin-inline-end",
    "margin-block",
    "margin-block-start",
    "margin-block-end",
    "padding",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "padding-inline",
    "padding-inline-start",
    "padding-inline-end",
    "padding-block",
    "padding-block-start",
    "padding-block-end",
    "flex",
    "flex-direction",
    "flex-wrap",
    "flex-flow",
    "flex-grow",
    "flex-shrink",
    "flex-basis",
    "justify-content",
    "align-items",
    "align-self",
    "justify-items",
    "justify-self",
    "place-items",
    "place-self",
    "gap",
    "row-gap",
    "column-gap",
    "grid-template-columns",
    "grid-template-rows",
    "grid-auto-flow",
    "grid-column",
    "grid-column-start",
    "grid-column-end",
    "grid-row",
    "grid-row-start",
    "grid-row-end",
    "color",
    "color-scheme",
    "opacity",
    "visibility",
    "pointer-events",
    "user-select",
    "cursor",
    "accent-color",
    "scrollbar-width",
    "object-fit",
    "background",
    "background-color",
    "background-image",
    "background-size",
    "background-position",
    "border",
    "border-width",
    "border-style",
    "border-color",
    "border-top",
    "border-right",
    "border-bottom",
    "border-left",
    "border-top-width",
    "border-right-width",
    "border-bottom-width",
    "border-left-width",
    "border-top-style",
    "border-right-style",
    "border-bottom-style",
    "border-left-style",
    "border-top-color",
    "border-right-color",
    "border-bottom-color",
    "border-left-color",
    "border-inline",
    "border-block",
    "border-radius",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-bottom-right-radius",
    "border-bottom-left-radius",
    "border-start-start-radius",
    "border-start-end-radius",
    "border-end-start-radius",
    "border-end-end-radius",
    "outline",
    "outline-width",
    "outline-style",
    "outline-color",
    "outline-offset",
    "box-shadow",
    "filter",
    "backdrop-filter",
    "transform",
    "transform-origin",
    "translate",
    "rotate",
    "scale",
    "clip-path",
    "transition",
    "transition-property",
    "transition-duration",
    "transition-timing-function",
    "transition-delay",
    "animation",
    "animation-name",
    "animation-duration",
    "animation-timing-function",
    "animation-delay",
    "animation-iteration-count",
    "animation-direction",
    "animation-fill-mode",
    "animation-play-state",
    "font",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "font-variation-settings",
    "line-height",
    "letter-spacing",
    "text-align",
    "direction",
    "white-space",
    "word-break",
    "overflow-wrap",
    "word-wrap",
    "text-overflow",
    "line-clamp",
    "-webkit-line-clamp",
    "text-box",
    "text-box-trim",
    "text-box-edge",
    "content",
    "container",
    "container-type",
    "container-name",
    "content-visibility",
    "contain-intrinsic-size",
];

pub(super) fn is_known_css_property(name: &str) -> bool {
    KNOWN_CSS_PROPS.contains(&name)
}

pub(super) fn has_valid_var_syntax(raw: &str) -> bool {
    if !delimiters_balanced(raw) {
        return false;
    }
    let mut parser = cssparser::Parser::new(raw);
    let mut saw_var = false;
    validate_css_tokens(&mut parser, &mut saw_var) && saw_var
}

fn delimiters_balanced(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    let mut stack: Vec<u8> = Vec::new();
    let mut in_quote: Option<u8> = None;
    let mut i = 0_usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                in_quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let Some(rel) = bytes[i + 2..].windows(2).position(|w| w == b"*/") else {
                return false;
            };
            i += 2 + rel + 2;
            continue;
        }
        match b {
            b'"' | b'\'' => in_quote = Some(b),
            b'(' => stack.push(b')'),
            b'[' => stack.push(b']'),
            b'{' => stack.push(b'}'),
            b')' | b']' | b'}' if stack.pop() != Some(b) => return false,
            _ => {}
        }
        i += 1;
    }
    in_quote.is_none() && stack.is_empty()
}

fn validate_css_tokens(parser: &mut cssparser::Parser<'_>, saw_var: &mut bool) -> bool {
    loop {
        let Ok(tok) = parser.next_including_whitespace_and_comments() else {
            return true;
        };
        match tok {
            cssparser::Token::BadString(_)
            | cssparser::Token::BadUrl(_)
            | cssparser::Token::CloseParenthesis
            | cssparser::Token::CloseSquareBracket
            | cssparser::Token::CloseCurlyBracket => return false,
            cssparser::Token::Function(ref fname) if fname.eq_ignore_ascii_case("var") => {
                *saw_var = true;
                let ok = parser
                    .parse_nested_block(|nested| validate_var_args(nested, saw_var))
                    .is_ok();
                if !ok {
                    return false;
                }
            }
            cssparser::Token::Function(_)
            | cssparser::Token::ParenthesisBlock
            | cssparser::Token::SquareBracketBlock
            | cssparser::Token::CurlyBracketBlock => {
                let ok = parser
                    .parse_nested_block(|nested| {
                        if validate_css_tokens(nested, saw_var) {
                            Ok(())
                        } else {
                            Err(cssparser::ParseError::<()>::custom(()))
                        }
                    })
                    .is_ok();
                if !ok {
                    return false;
                }
            }
            _ => {}
        }
    }
}

fn validate_var_args(
    nested: &mut cssparser::Parser<'_>,
    saw_var: &mut bool,
) -> Result<(), cssparser::ParseError<()>> {
    match nested.next() {
        Ok(cssparser::Token::Ident(ref id)) if id.starts_with("--") && id.len() > 2 => {}
        _ => return Err(cssparser::ParseError::custom(())),
    }
    match nested.next() {
        Err(_) => Ok(()),
        Ok(cssparser::Token::Comma) => {
            if validate_css_tokens(nested, saw_var) {
                Ok(())
            } else {
                Err(cssparser::ParseError::custom(()))
            }
        }
        Ok(_) => Err(cssparser::ParseError::custom(())),
    }
}

fn scan_value_unit_flags(raw: &str) -> (bool, bool, bool) {
    let bytes = raw.as_bytes();
    let (mut has_w, mut has_h, mut has_cq) = (false, false, false);
    for (i, b) in bytes.iter().enumerate() {
        if i == 0 || !bytes[i - 1].is_ascii_digit() || !b.is_ascii_alphabetic() {
            continue;
        }
        let tail = &bytes[i..];
        let unit_len = tail.iter().take_while(|c| c.is_ascii_alphabetic()).count();
        if !(2..=5).contains(&unit_len) {
            continue;
        }
        if bytes
            .get(i + unit_len)
            .is_some_and(u8::is_ascii_alphanumeric)
        {
            continue;
        }
        match tail[..unit_len].to_ascii_lowercase().as_slice() {
            b"vw" | b"dvw" | b"svw" | b"lvw" | b"vi" => has_w = true,
            b"vh" | b"dvh" | b"svh" | b"lvh" | b"vb" => has_h = true,
            b"vmin" | b"vmax" => {
                has_w = true;
                has_h = true;
            }
            b"cqw" | b"cqi" | b"cqh" | b"cqb" | b"cqmin" | b"cqmax" => has_cq = true,
            _ => {}
        }
        if has_w && has_h && has_cq {
            break;
        }
    }
    (has_w, has_h, has_cq)
}

/// Inspects a declaration list to update stylesheet metadata (`has_size_containers`, `uses_viewport_units`).
pub(crate) fn scan_block_metadata(decls: &[RawDeclaration], flags: &mut SheetFlags) {
    for d in decls {
        let (has_w, has_h, has_cq) = scan_value_unit_flags(&d.value);
        if has_w {
            flags.set_viewport_w();
        }
        if has_h {
            flags.set_viewport_h();
        }
        if has_cq {
            flags.set_container_units();
        }
        if !flags.has_size_containers()
            && (d.name == "container-type" || d.name == "container")
            && (d.value.contains("inline-size") || d.value.contains("size"))
        {
            flags.set_size_containers();
        }
    }
}
