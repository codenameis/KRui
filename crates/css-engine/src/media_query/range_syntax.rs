//! CSS Media Queries Level 4 range comparisons, boolean combinator splitting, and length tokens.

use super::CmpOp;
use cssparser::{Parser, Token};

pub(super) fn parse_mq_length_px(raw: &str) -> Option<f32> {
    let mut parser = Parser::new(raw.trim());
    let val = match parser.next() {
        Ok(Token::Dimension { value, unit, .. }) => {
            let u = unit.as_ref();
            if u.eq_ignore_ascii_case("px") {
                *value
            } else if u.eq_ignore_ascii_case("rem") || u.eq_ignore_ascii_case("em") {
                *value * 16.0
            } else {
                return None;
            }
        }
        Ok(Token::Number { value, .. }) if *value == 0.0 => 0.0,
        _ => return None,
    };
    parser.is_exhausted().then_some(val)
}

pub(super) fn parse_range_comparisons(raw: &str) -> Option<Vec<(&str, CmpOp, &str)>> {
    let bytes = raw.as_bytes();
    let mut tokens: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        if bytes[i] == b'<' || bytes[i] == b'>' || bytes[i] == b'=' {
            i += 1;
            if i < bytes.len() && bytes[i] == b'=' {
                i += 1;
            }
        } else {
            while i < bytes.len()
                && !bytes[i].is_ascii_whitespace()
                && !matches!(bytes[i], b'<' | b'>' | b'=')
            {
                i += 1;
            }
        }
        tokens.push((start, i));
    }
    if tokens.len() == 3 {
        let a = &raw[tokens[0].0..tokens[0].1];
        let op = parse_cmp_op(&raw[tokens[1].0..tokens[1].1])?;
        let b = &raw[tokens[2].0..tokens[2].1];
        if is_range_axis(a) {
            return Some(vec![(canonical_axis(a), op, b)]);
        }
        if is_range_axis(b) {
            return Some(vec![(canonical_axis(b), op.flip(), a)]);
        }
    } else if tokens.len() == 5 {
        let a = &raw[tokens[0].0..tokens[0].1];
        let op1 = parse_cmp_op(&raw[tokens[1].0..tokens[1].1])?;
        let axis = &raw[tokens[2].0..tokens[2].1];
        let op2 = parse_cmp_op(&raw[tokens[3].0..tokens[3].1])?;
        let b = &raw[tokens[4].0..tokens[4].1];
        if is_range_axis(axis) {
            let c_axis = canonical_axis(axis);
            return Some(vec![(c_axis, op1.flip(), a), (c_axis, op2, b)]);
        }
    }
    None
}

fn parse_cmp_op(s: &str) -> Option<CmpOp> {
    match s {
        "=" => Some(CmpOp::Eq),
        ">=" => Some(CmpOp::Ge),
        ">" => Some(CmpOp::Gt),
        "<=" => Some(CmpOp::Le),
        "<" => Some(CmpOp::Lt),
        _ => None,
    }
}

fn is_range_axis(s: &str) -> bool {
    matches!(
        s.to_ascii_lowercase().as_str(),
        "width" | "height" | "inline-size" | "block-size"
    )
}

fn canonical_axis(s: &str) -> &'static str {
    if s.eq_ignore_ascii_case("width") {
        "width"
    } else if s.eq_ignore_ascii_case("height") {
        "height"
    } else if s.eq_ignore_ascii_case("inline-size") {
        "inline-size"
    } else {
        "block-size"
    }
}

pub(super) fn split_top_level_commas(s: &str) -> Vec<&str> {
    let bytes = s.as_bytes();
    let (mut depth, mut start, mut out) = (0_u32, 0_usize, Vec::new());
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out
}

pub(super) fn split_boolean_kw<'a>(s: &'a str, kw: &str) -> Option<Vec<&'a str>> {
    let bytes = s.as_bytes();
    let kw_bytes = kw.as_bytes();
    let (mut depth, mut start, mut parts) = (0_u32, 0_usize, Vec::new());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ if depth == 0 && matches_kw_at(bytes, i, kw_bytes) => {
                parts.push(s[start..i].trim());
                i += kw_bytes.len();
                start = i;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    if parts.is_empty() {
        None
    } else {
        parts.push(s[start..].trim());
        Some(parts)
    }
}

fn matches_kw_at(bytes: &[u8], pos: usize, kw: &[u8]) -> bool {
    if pos + kw.len() > bytes.len() {
        return false;
    }
    let before_ok = pos == 0 || bytes[pos - 1].is_ascii_whitespace() || bytes[pos - 1] == b')';
    let after_ok = pos + kw.len() == bytes.len()
        || bytes[pos + kw.len()].is_ascii_whitespace()
        || bytes[pos + kw.len()] == b'(';
    before_ok && after_ok && bytes[pos..pos + kw.len()].eq_ignore_ascii_case(kw)
}

pub(super) fn strip_leading_kw<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    let t = s.trim_start();
    let rest = t.get(..kw.len())?;
    if !rest.eq_ignore_ascii_case(kw) {
        return None;
    }
    let tail = &t[kw.len()..];
    if tail.starts_with(|c: char| c.is_ascii_whitespace() || c == '(') {
        Some(tail.trim_start())
    } else {
        None
    }
}

pub(super) fn split_first_ident(s: &str) -> (&str, &str) {
    let t = s.trim_start();
    let end = t
        .find(|c: char| c.is_ascii_whitespace() || c == '(')
        .unwrap_or(t.len());
    (&t[..end], t[end..].trim_start())
}

pub(super) fn unwrap_outer_paren(s: &str) -> Option<&str> {
    let t = s.trim();
    if !(t.starts_with('(') && t.ends_with(')')) {
        return None;
    }
    let bytes = t.as_bytes();
    let mut depth = 0_u32;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 && i + 1 < bytes.len() {
                    return None;
                }
            }
            _ => {}
        }
    }
    Some(t[1..t.len() - 1].trim())
}

pub(super) fn strip_outer_parens(mut s: &str) -> &str {
    while let Some(inner) = unwrap_outer_paren(s) {
        if looks_like_boolean_group(inner) {
            s = inner;
        } else {
            break;
        }
    }
    s
}

pub(super) fn looks_like_boolean_group(inner: &str) -> bool {
    let t = inner.trim_start();
    t.starts_with('(')
        || strip_leading_kw(t, "not").is_some()
        || split_boolean_kw(t, "and").is_some()
        || split_boolean_kw(t, "or").is_some()
}

pub(super) fn find_top_level_char(s: &str, needle: u8) -> Option<usize> {
    let mut depth = 0_u32;
    for (i, &b) in s.as_bytes().iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ if b == needle && depth == 0 => return Some(i),
            _ => {}
        }
    }
    None
}
