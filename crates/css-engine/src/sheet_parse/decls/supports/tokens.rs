//! Token-accurate `cssparser` scanners for `var()`, keywords, relative colors, and syntax checks.

pub(in super::super) fn contains_css_var_function(raw: &str) -> bool {
    let mut parser = cssparser::Parser::new(raw);
    scan_tokens_for(
        &mut parser,
        &|tok, _| matches!(tok, cssparser::Token::Function(f) if f.eq_ignore_ascii_case("var")),
    )
}

pub(in super::super) fn has_css_ident_token(raw: &str, target: &str) -> bool {
    let mut parser = cssparser::Parser::new(raw);
    scan_tokens_for(
        &mut parser,
        &|tok, _| matches!(tok, cssparser::Token::Ident(id) if id.eq_ignore_ascii_case(target)),
    )
}

pub(in super::super) fn has_relative_color_from(raw: &str) -> bool {
    let mut parser = cssparser::Parser::new(raw);
    scan_relative_color_from(&mut parser)
}

fn scan_tokens_for(
    parser: &mut cssparser::Parser<'_>,
    pred: &impl Fn(&cssparser::Token<'_>, &mut cssparser::Parser<'_>) -> bool,
) -> bool {
    while let Ok(tok) = parser.next_including_whitespace_and_comments() {
        let tok_cloned = tok.clone();
        if pred(&tok_cloned, parser) {
            return true;
        }
        if matches!(
            tok_cloned,
            cssparser::Token::Function(_)
                | cssparser::Token::ParenthesisBlock
                | cssparser::Token::SquareBracketBlock
                | cssparser::Token::CurlyBracketBlock
        ) {
            let mut found = false;
            drop(parser.parse_nested_block(|nested| {
                if scan_tokens_for(nested, pred) {
                    found = true;
                }
                while nested.next_including_whitespace_and_comments().is_ok() {}
                Ok::<(), cssparser::ParseError<()>>(())
            }));
            if found {
                return true;
            }
        }
    }
    false
}

fn scan_relative_color_from(parser: &mut cssparser::Parser<'_>) -> bool {
    while let Ok(tok) = parser.next() {
        let is_non_var_fn = matches!(
            tok,
            cssparser::Token::Function(name) if !name.eq_ignore_ascii_case("var")
        );
        let is_block = matches!(
            tok,
            cssparser::Token::Function(_)
                | cssparser::Token::ParenthesisBlock
                | cssparser::Token::SquareBracketBlock
                | cssparser::Token::CurlyBracketBlock
        );
        if is_non_var_fn {
            let mut found = false;
            drop(parser.parse_nested_block(|nested| {
                let first_is_from = matches!(
                    nested.next(),
                    Ok(cssparser::Token::Ident(id)) if id.eq_ignore_ascii_case("from")
                );
                if first_is_from || scan_relative_color_from(nested) {
                    found = true;
                }
                while nested.next().is_ok() {}
                Ok::<(), cssparser::ParseError<()>>(())
            }));
            if found {
                return true;
            }
        } else if is_block {
            let mut found = false;
            drop(parser.parse_nested_block(|nested| {
                if scan_relative_color_from(nested) {
                    found = true;
                }
                while nested.next().is_ok() {}
                Ok::<(), cssparser::ParseError<()>>(())
            }));
            if found {
                return true;
            }
        }
    }
    false
}

pub(in super::super) fn has_valid_var_syntax(raw: &str) -> bool {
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
        if b == b'\\' {
            i += 2;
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
            cssparser::Token::Function(fname) if fname.eq_ignore_ascii_case("var") => {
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
        Ok(cssparser::Token::Ident(id)) if id.starts_with("--") && id.len() > 2 => {}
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
