//! Read-only `.htmlx` expression parser and optional host-struct identifier validator.
//!
//! Permits field/loop-variable paths, literals, unary `!`, comparisons, `&&`/`||`, and parens.
//! Rejects arbitrary function/method calls, closures, indexing, and assignments.

use crate::span::{HtmlxError, SourceSpan};

/// Optional validation hook allowing `ui-macros` to enforce Rust struct field rules while
/// `krui-preview` parses standalone `.htmlx` templates without typechecking.
pub trait FieldValidator {
    fn validate_expr_root(&self, root: &str) -> Result<(), String>;
    fn validate_node_ref(&self, name: &str) -> Result<(), String>;
}

/// Parsed read-only binding expression AST.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Path(Vec<String>),
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Not(Box<Expr>),
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
}

/// Supported binary operators inside `.htmlx` expressions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Ident(String),
    Int(i64),
    Float(f64),
    Str(String),
    Dot,
    Bang,
    LParen,
    RParen,
    Op(BinOp),
}

pub fn parse_expr(
    src: &str,
    span: SourceSpan,
    loop_vars: &[String],
    validator: Option<&dyn FieldValidator>,
) -> Result<Expr, HtmlxError> {
    let trimmed = src.trim();
    if trimmed.is_empty() {
        return Err(HtmlxError::new(span, "empty `.htmlx` binding expression"));
    }
    if trimmed.starts_with('{') {
        return Err(HtmlxError::new(
            span,
            "double braces `{{ ... }}` are replaced; use single braces `{expr}`",
        ));
    }
    let tokens = tokenize(trimmed, span)?;
    let mut parser = ExprParser {
        tokens: &tokens,
        pos: 0,
        span,
    };
    let expr = parser.parse_or()?;
    if parser.pos < parser.tokens.len() {
        return Err(HtmlxError::new(
            span,
            format!("unexpected token in `.htmlx` expression `{trimmed}`"),
        ));
    }
    validate_expr_idents(&expr, span, loop_vars, validator)?;
    Ok(expr)
}

fn validate_expr_idents(
    expr: &Expr,
    span: SourceSpan,
    loop_vars: &[String],
    validator: Option<&dyn FieldValidator>,
) -> Result<(), HtmlxError> {
    match expr {
        Expr::Path(parts) => {
            let Some(root) = parts.first() else {
                return Err(HtmlxError::new(span, "empty identifier path"));
            };
            if loop_vars.iter().any(|v| v == root) {
                return Ok(());
            }
            if let Some(v) = validator {
                v.validate_expr_root(root)
                    .map_err(|msg| HtmlxError::new(span, msg))?;
            }
            Ok(())
        }
        Expr::Not(inner) => validate_expr_idents(inner, span, loop_vars, validator),
        Expr::Binary { lhs, rhs, .. } => {
            validate_expr_idents(lhs, span, loop_vars, validator)?;
            validate_expr_idents(rhs, span, loop_vars, validator)
        }
        Expr::Bool(_) | Expr::Int(_) | Expr::Float(_) | Expr::Str(_) => Ok(()),
    }
}

fn tokenize(src: &str, span: SourceSpan) -> Result<Vec<Tok>, HtmlxError> {
    let mut tokens = Vec::new();
    let mut i = 0_usize;
    while let Some(rest) = src.get(i..) {
        let Some(&b) = rest.as_bytes().first() else {
            break;
        };
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let (tok, step) = read_token(rest, src, tokens.last(), span)?;
        tokens.push(tok);
        i += step;
    }
    Ok(tokens)
}

fn read_token(
    slice: &str,
    full_src: &str,
    prev: Option<&Tok>,
    span: SourceSpan,
) -> Result<(Tok, usize), HtmlxError> {
    let bytes = slice.as_bytes();
    let Some(&b) = bytes.first() else {
        return Err(HtmlxError::new(span, "unexpected end of expression"));
    };
    if b == b'\'' || b == b'"' {
        return read_quoted_str(slice, char::from(b), span).map(|(s, n)| (Tok::Str(s), n));
    }
    if b == b'-' && bytes.get(1).is_some_and(u8::is_ascii_digit) {
        return read_number(slice, span);
    }
    if b.is_ascii_digit() {
        return read_number(slice, span);
    }
    if b.is_ascii_alphabetic() || b == b'_' {
        let len = bytes
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
            .count();
        let ident = slice.get(..len).unwrap_or("");
        return Ok((Tok::Ident(ident.to_string()), len));
    }
    if let Some((tok, step)) = match_punct_or_op(bytes, prev, full_src, span)? {
        return Ok((tok, step));
    }
    Err(HtmlxError::new(
        span,
        format!("unsupported syntax in `.htmlx` expression `{full_src}`"),
    ))
}

fn match_punct_or_op(
    bytes: &[u8],
    prev: Option<&Tok>,
    full_src: &str,
    span: SourceSpan,
) -> Result<Option<(Tok, usize)>, HtmlxError> {
    let first = bytes.first().copied().unwrap_or(0);
    let next = bytes.get(1).copied();
    let res = match (first, next) {
        (b'.', _) => Some((Tok::Dot, 1)),
        (b'(', _) => {
            if matches!(prev, Some(Tok::Ident(_))) {
                return Err(HtmlxError::new(
                    span,
                    format!(
                        "function/method calls are forbidden in `.htmlx` expression `{full_src}`"
                    ),
                ));
            }
            Some((Tok::LParen, 1))
        }
        (b')', _) => Some((Tok::RParen, 1)),
        (b'!', Some(b'=')) => Some((Tok::Op(BinOp::Ne), 2)),
        (b'!', _) => Some((Tok::Bang, 1)),
        (b'=', Some(b'=')) => Some((Tok::Op(BinOp::Eq), 2)),
        (b'<', Some(b'=')) => Some((Tok::Op(BinOp::Le), 2)),
        (b'<', _) => Some((Tok::Op(BinOp::Lt), 1)),
        (b'>', Some(b'=')) => Some((Tok::Op(BinOp::Ge), 2)),
        (b'>', _) => Some((Tok::Op(BinOp::Gt), 1)),
        (b'&', Some(b'&')) => Some((Tok::Op(BinOp::And), 2)),
        (b'|', Some(b'|')) => Some((Tok::Op(BinOp::Or), 2)),
        _ => None,
    };
    Ok(res)
}

fn read_quoted_str(
    slice: &str,
    quote: char,
    span: SourceSpan,
) -> Result<(String, usize), HtmlxError> {
    let mut out = String::new();
    let mut chars = slice.char_indices().skip(1);
    while let Some((idx, ch)) = chars.next() {
        if ch == quote {
            return Ok((out, idx + ch.len_utf8()));
        }
        if ch == '\\' {
            let Some((_, esc)) = chars.next() else {
                return Err(HtmlxError::new(
                    span,
                    "unterminated escape in expression string",
                ));
            };
            let mapped = match esc {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                '0' => '\0',
                '\\' => '\\',
                '\'' => '\'',
                '"' => '"',
                other => {
                    return Err(HtmlxError::new(
                        span,
                        format!("unsupported escape `\\{other}` in expression string"),
                    ));
                }
            };
            out.push(mapped);
            continue;
        }
        out.push(ch);
    }
    Err(HtmlxError::new(
        span,
        "unterminated string literal in `.htmlx` expression",
    ))
}

fn read_number(slice: &str, span: SourceSpan) -> Result<(Tok, usize), HtmlxError> {
    let bytes = slice.as_bytes();
    let mut i = usize::from(bytes.first() == Some(&b'-'));
    let mut has_dot = false;
    while let Some(&b) = bytes.get(i) {
        if b.is_ascii_digit() {
            i += 1;
        } else if b == b'.' && !has_dot && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
            has_dot = true;
            i += 1;
        } else {
            break;
        }
    }
    let lit = slice.get(..i).unwrap_or("");
    if has_dot {
        let v = lit
            .parse::<f64>()
            .map_err(|_| HtmlxError::new(span, format!("invalid float literal `{lit}`")))?;
        if !v.is_finite() {
            return Err(HtmlxError::new(
                span,
                format!("non-finite float literal `{lit}`"),
            ));
        }
        Ok((Tok::Float(v), i))
    } else {
        let v = lit
            .parse::<i64>()
            .map_err(|_| HtmlxError::new(span, format!("invalid integer literal `{lit}`")))?;
        Ok((Tok::Int(v), i))
    }
}

struct ExprParser<'a> {
    tokens: &'a [Tok],
    pos: usize,
    span: SourceSpan,
}

impl ExprParser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.pos)
    }

    fn next_tok(&mut self) -> Option<&Tok> {
        let tok = self.tokens.get(self.pos);
        if tok.is_some() {
            self.pos += 1;
        }
        tok
    }

    fn parse_or(&mut self) -> Result<Expr, HtmlxError> {
        let mut lhs = self.parse_and()?;
        while matches!(self.peek(), Some(Tok::Op(BinOp::Or))) {
            self.pos += 1;
            let rhs = self.parse_and()?;
            lhs = Expr::Binary {
                op: BinOp::Or,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<Expr, HtmlxError> {
        let mut lhs = self.parse_cmp()?;
        while matches!(self.peek(), Some(Tok::Op(BinOp::And))) {
            self.pos += 1;
            let rhs = self.parse_cmp()?;
            lhs = Expr::Binary {
                op: BinOp::And,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_cmp(&mut self) -> Result<Expr, HtmlxError> {
        let lhs = self.parse_unary()?;
        let op = match self.peek() {
            Some(Tok::Op(
                op @ (BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge),
            )) => *op,
            _ => return Ok(lhs),
        };
        self.pos += 1;
        let rhs = self.parse_unary()?;
        Ok(Expr::Binary {
            op,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        })
    }

    fn parse_unary(&mut self) -> Result<Expr, HtmlxError> {
        if matches!(self.peek(), Some(Tok::Bang)) {
            self.pos += 1;
            return Ok(Expr::Not(Box::new(self.parse_unary()?)));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Expr, HtmlxError> {
        let tok = self
            .next_tok()
            .cloned()
            .ok_or_else(|| HtmlxError::new(self.span, "unexpected end of `.htmlx` expression"))?;
        match tok {
            Tok::Ident(name) if name == "true" => Ok(Expr::Bool(true)),
            Tok::Ident(name) if name == "false" => Ok(Expr::Bool(false)),
            Tok::Ident(first) => {
                let mut parts = vec![first];
                while matches!(self.peek(), Some(Tok::Dot)) {
                    self.pos += 1;
                    let Some(Tok::Ident(seg)) = self.next_tok().cloned() else {
                        return Err(HtmlxError::new(
                            self.span,
                            "expected field name after `.` in `.htmlx` expression",
                        ));
                    };
                    parts.push(seg);
                }
                Ok(Expr::Path(parts))
            }
            Tok::Int(v) => Ok(Expr::Int(v)),
            Tok::Float(v) => Ok(Expr::Float(v)),
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::LParen => {
                let inner = self.parse_or()?;
                if !matches!(self.next_tok(), Some(Tok::RParen)) {
                    return Err(HtmlxError::new(
                        self.span,
                        "missing closing `)` in `.htmlx` expression",
                    ));
                }
                Ok(inner)
            }
            _ => Err(HtmlxError::new(
                self.span,
                "invalid primary expression in `.htmlx`",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_number_rejects_non_finite_float_literal() {
        let huge = format!("{}.0", "9".repeat(400));
        let err = read_number(&huge, SourceSpan::empty());
        assert!(err.is_err(), "expected error on overflowing float literal");
    }
}
