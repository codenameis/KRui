//! `@font-face` descriptor lowering extracted from `engine.rs` for file modularity.

use crate::rule_index::RawFontFaceRule;
use krui_style::{
    FontContainerFormat, FontFaceMetricsOverride, FontFaceRule, FontFaceSource, FontStyleSlope,
    UnicodeRange,
};
use std::sync::Arc;

pub(super) fn convert_font_face(
    raw: &RawFontFaceRule,
    resolve_embedded: &dyn Fn(&str) -> Option<Arc<[u8]>>,
) -> Option<FontFaceRule> {
    if raw.family.is_empty() {
        return None;
    }
    let mut sources = Vec::new();
    let mut container_format: Option<FontContainerFormat> = None;
    for item in split_font_src_items(&raw.src) {
        collect_font_src_item(
            item.trim(),
            &mut container_format,
            resolve_embedded,
            &mut sources,
        );
    }
    if sources.is_empty() {
        return None;
    }
    let container_format = container_format.unwrap_or(FontContainerFormat::Sfnt);
    let (weight_min, weight_max) =
        FontFaceRule::parse_weight_range(&raw.weight).unwrap_or((400, 400));
    let style = FontStyleSlope::parse_css(&raw.style).unwrap_or_default();
    let unicode_ranges = UnicodeRange::parse_css_list(&raw.unicode_range).unwrap_or_default();
    let metrics_override = FontFaceMetricsOverride {
        ascent_pct: FontFaceMetricsOverride::parse_descriptor(&raw.ascent_override).flatten(),
        descent_pct: FontFaceMetricsOverride::parse_descriptor(&raw.descent_override).flatten(),
        line_gap_pct: FontFaceMetricsOverride::parse_descriptor(&raw.line_gap_override).flatten(),
    };
    Some(FontFaceRule {
        family: raw.family.clone(),
        sources,
        container_format,
        weight_min,
        weight_max,
        style,
        unicode_ranges,
        metrics_override,
    })
}

fn collect_font_src_item(
    item: &str,
    container_format: &mut Option<FontContainerFormat>,
    resolve_embedded: &dyn Fn(&str) -> Option<Arc<[u8]>>,
    sources: &mut Vec<FontFaceSource>,
) {
    if let Some(inner) = extract_fn_arg(item, "local") {
        let name = inner.trim().trim_matches(|c| c == '"' || c == '\'');
        if !name.is_empty() {
            sources.push(FontFaceSource::Local(name.to_owned()));
        }
    }
    if let Some(inner) = extract_fn_arg(item, "url") {
        let url = inner.trim().trim_matches(|c| c == '"' || c == '\'');
        let fmt_hint = extract_fn_arg(item, "format").and_then(|f| {
            let clean = f
                .trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .to_ascii_lowercase();
            match clean.as_str() {
                "woff2" => Some(FontContainerFormat::Woff2),
                "truetype" | "opentype" | "sfnt" => Some(FontContainerFormat::Sfnt),
                _ => None,
            }
        });
        if let Some((src, actual_fmt)) = resolve_url_font_source(url, fmt_hint, resolve_embedded) {
            if container_format.is_none() {
                *container_format = actual_fmt;
            }
            sources.push(src);
        }
    }
}

fn resolve_url_font_source(
    url_str: &str,
    fmt_hint: Option<FontContainerFormat>,
    resolve_embedded: &dyn Fn(&str) -> Option<Arc<[u8]>>,
) -> Option<(FontFaceSource, Option<FontContainerFormat>)> {
    if url_str.is_empty() {
        return None;
    }
    let lower = url_str.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return None;
    }
    let bytes: Arc<[u8]> = if lower.starts_with("data:") {
        let (_, b64) = url_str.split_once(";base64,")?;
        Arc::from(decode_base64(b64)?)
    } else {
        try_embedded_url(url_str, resolve_embedded)?
    };
    let actual_fmt = if bytes.starts_with(b"wOF2") {
        Some(FontContainerFormat::Woff2)
    } else if is_sfnt_magic(&bytes) {
        Some(FontContainerFormat::Sfnt)
    } else {
        return None;
    };
    let _ = fmt_hint;
    Some((FontFaceSource::Embedded(bytes), actual_fmt))
}

fn try_embedded_url(
    url_str: &str,
    resolve_embedded: &dyn Fn(&str) -> Option<Arc<[u8]>>,
) -> Option<Arc<[u8]>> {
    resolve_embedded(url_str).or_else(|| {
        url_str
            .strip_prefix("krui://inline/")
            .and_then(resolve_embedded)
    })
}

fn is_sfnt_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x00, 0x01, 0x00, 0x00])
        || bytes.starts_with(b"OTTO")
        || bytes.starts_with(b"true")
        || bytes.starts_with(b"typ1")
        || bytes.starts_with(b"ttcf")
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity((input.len() * 3) / 4);
    let mut buf = 0_u32;
    let mut bits = 0_u32;
    for &b in input.as_bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            break;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

fn split_font_src_items(src: &str) -> Vec<&str> {
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let mut start = 0_usize;
    let mut in_quote: Option<u8> = None;
    let mut escaped = false;
    let mut paren_depth = 0_u32;
    for (i, &b) in bytes.iter().enumerate() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                in_quote = None;
            }
            continue;
        }
        match b {
            b'"' | b'\'' => in_quote = Some(b),
            b'(' => paren_depth = paren_depth.saturating_add(1),
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b',' if paren_depth == 0 => {
                out.push(&src[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&src[start..]);
    out
}

fn extract_fn_arg<'a>(s: &'a str, fn_name: &str) -> Option<&'a str> {
    let bytes = s.as_bytes();
    let name_bytes = fn_name.as_bytes();
    let mut in_quote: Option<u8> = None;
    let mut escaped = false;
    let mut i = 0_usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                in_quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            in_quote = Some(b);
            i += 1;
            continue;
        }
        let boundary_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if boundary_ok
            && i + name_bytes.len() < bytes.len()
            && bytes[i..i + name_bytes.len()].eq_ignore_ascii_case(name_bytes)
            && bytes[i + name_bytes.len()] == b'('
        {
            let start = i + name_bytes.len() + 1;
            return scan_balanced_paren_arg(s, start);
        }
        i += 1;
    }
    None
}

fn scan_balanced_paren_arg(s: &str, start: usize) -> Option<&str> {
    let bytes = s.as_bytes();
    let mut in_quote: Option<u8> = None;
    let mut escaped = false;
    let mut depth = 1_u32;
    for (offset, &b) in bytes[start..].iter().enumerate() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                in_quote = None;
            }
            continue;
        }
        match b {
            b'"' | b'\'' => in_quote = Some(b),
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&s[start..start + offset]);
                }
            }
            _ => {}
        }
    }
    None
}
