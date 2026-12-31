//! Minimal read-only `.htmlx` expression parser and identifier validator.
//!
//! Permits only field/loop-variable paths, literals, unary `!`, comparisons, `&&`/`||`, and parens.
//! Rejects arbitrary function/method calls, closures, indexing, and assignments.

use crate::struct_analyze::{ComponentSpec, FieldRole};
use proc_macro2::Span;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Expr {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BinOp {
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

pub(crate) fn parse_expr(
    src: &str,
    span: Span,
    spec: &ComponentSpec,
    loop_vars: &[String],
) -> syn::Result<Expr> {
    let trimmed = src.trim();
    if trimmed.is_empty() {
        return Err(syn::Error::new(span, "empty `.htmlx` binding expression"));
    }
    let tokens = tokenize(trimmed, span)?;
    let mut parser = ExprParser {
        tokens: &tokens,
        pos: 0,
        span,
    };
    let expr = parser.parse_or()?;
    if parser.pos < parser.tokens.len() {
        return Err(syn::Error::new(
            span,
            format!("unexpected token in `.htmlx` expression `{trimmed}`"),
        ));
    }
    validate_expr_idents(&expr, span, spec, loop_vars)?;
    Ok(expr)
}

fn validate_expr_idents(
    expr: &Expr,
    span: Span,
    spec: &ComponentSpec,
    loop_vars: &[String],
) -> syn::Result<()> {
    match expr {
        Expr::Path(parts) => {
            let Some(root) = parts.first() else {
                return Err(syn::Error::new(span, "empty identifier path"));
            };
            if loop_vars.iter().any(|v| v == root) {
                Ok(())
            } else if let Some(field) = spec.find_field(root) {
                if matches!(field.role, FieldRole::NodeRef) {
                    Err(syn::Error::new(
                        span,
                        format!(
                            "`NodeRef` field `{root}` is a write-only command handle and cannot be read in `.htmlx` expressions"
                        ),
                    ))
                } else if matches!(field.role, FieldRole::StylesheetSlot) {
                    Err(syn::Error::new(
                        span,
                        format!(
                            "`StylesheetSlot` field `{root}` is a write-only stylesheet handle and cannot be read in `.htmlx` expressions"
                        ),
                    ))
                } else {
                    Ok(())
                }
            } else {
                Err(syn::Error::new(
                    span,
                    format!(
                        "unknown field or loop variable `{root}` in `.htmlx` expression for `{}`",
                        spec.ident
                    ),
                ))
            }
        }
        Expr::Not(inner) => validate_expr_idents(inner, span, spec, loop_vars),
        Expr::Binary { lhs, rhs, .. } => {
            validate_expr_idents(lhs, span, spec, loop_vars)?;
            validate_expr_idents(rhs, span, spec, loop_vars)
        }
        Expr::Bool(_) | Expr::Int(_) | Expr::Float(_) | Expr::Str(_) => Ok(()),
    }
}

fn tokenize(src: &str, span: Span) -> syn::Result<Vec<Tok>> {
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
    span: Span,
) -> syn::Result<(Tok, usize)> {
    let bytes = slice.as_bytes();
    let b = bytes[0];
    if b == b'\'' {
        return read_single_quoted(slice, span).map(|(s, n)| (Tok::Str(s), n));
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
    Err(syn::Error::new(
        span,
        format!("unsupported syntax in `.htmlx` expression `{full_src}`"),
    ))
}

fn match_punct_or_op(
    bytes: &[u8],
    prev: Option<&Tok>,
    full_src: &str,
    span: Span,
) -> syn::Result<Option<(Tok, usize)>> {
    let next = bytes.get(1).copied();
    let res = match (bytes[0], next) {
        (b'.', _) => Some((Tok::Dot, 1)),
        (b'(', _) => {
            if matches!(prev, Some(Tok::Ident(_))) {
                return Err(syn::Error::new(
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

fn read_single_quoted(slice: &str, span: Span) -> syn::Result<(String, usize)> {
    let mut out = String::new();
    let mut chars = slice.char_indices().skip(1);
    while let Some((idx, ch)) = chars.next() {
        if ch == '\'' {
            return Ok((out, idx + 1));
        }
        if ch == '\\' {
            let Some((_, esc)) = chars.next() else {
                return Err(syn::Error::new(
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
                    return Err(syn::Error::new(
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
    Err(syn::Error::new(
        span,
        "unterminated string literal in `.htmlx` expression",
    ))
}

fn read_number(slice: &str, span: Span) -> syn::Result<(Tok, usize)> {
    let bytes = slice.as_bytes();
    let mut i = 0_usize;
    let mut has_dot = false;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            i += 1;
        } else if bytes[i] == b'.' && !has_dot && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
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
            .map_err(|_| syn::Error::new(span, format!("invalid float literal `{lit}`")))?;
        if !v.is_finite() {
            return Err(syn::Error::new(
                span,
                format!("non-finite float literal `{lit}`"),
            ));
        }
        Ok((Tok::Float(v), i))
    } else {
        let v = lit
            .parse::<i64>()
            .map_err(|_| syn::Error::new(span, format!("invalid integer literal `{lit}`")))?;
        Ok((Tok::Int(v), i))
    }
}

struct ExprParser<'a> {
    tokens: &'a [Tok],
    pos: usize,
    span: Span,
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

    fn parse_or(&mut self) -> syn::Result<Expr> {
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

    fn parse_and(&mut self) -> syn::Result<Expr> {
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

    fn parse_cmp(&mut self) -> syn::Result<Expr> {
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

    fn parse_unary(&mut self) -> syn::Result<Expr> {
        if matches!(self.peek(), Some(Tok::Bang)) {
            self.pos += 1;
            return Ok(Expr::Not(Box::new(self.parse_unary()?)));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> syn::Result<Expr> {
        let tok = self
            .next_tok()
            .cloned()
            .ok_or_else(|| syn::Error::new(self.span, "unexpected end of `.htmlx` expression"))?;
        match tok {
            Tok::Ident(name) if name == "true" => Ok(Expr::Bool(true)),
            Tok::Ident(name) if name == "false" => Ok(Expr::Bool(false)),
            Tok::Ident(first) => {
                let mut parts = vec![first];
                while matches!(self.peek(), Some(Tok::Dot)) {
                    self.pos += 1;
                    let Some(Tok::Ident(seg)) = self.next_tok().cloned() else {
                        return Err(syn::Error::new(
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
                    return Err(syn::Error::new(
                        self.span,
                        "missing closing `)` in `.htmlx` expression",
                    ));
                }
                Ok(inner)
            }
            _ => Err(syn::Error::new(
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
        let err = read_number(&huge, Span::call_site());
        assert!(err.is_err(), "expected error on overflowing float literal");
    }
}
