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
    let mut container_format = FontContainerFormat::Sfnt;
    if raw.src.to_ascii_lowercase().contains("woff2") {
        container_format = FontContainerFormat::Woff2;
    }
    for item in raw.src.split(',') {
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
    container_format: &mut FontContainerFormat,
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
        if let Some(src) = resolve_url_font_source(url, container_format, resolve_embedded) {
            sources.push(src);
        }
    }
}

fn resolve_url_font_source(
    url_str: &str,
    detected_format: &mut FontContainerFormat,
    resolve_embedded: &dyn Fn(&str) -> Option<Arc<[u8]>>,
) -> Option<FontFaceSource> {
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
    } else if let Some(embedded) = try_embedded_url(url_str, resolve_embedded) {
        embedded
    } else {
        read_local_font(url_str)?
    };
    if bytes.starts_with(b"wOF2") {
        *detected_format = FontContainerFormat::Woff2;
    } else if !is_sfnt_magic(&bytes) {
        return None;
    }
    Some(FontFaceSource::Embedded(bytes))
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

fn read_local_font(url_str: &str) -> Option<Arc<[u8]>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let raw_path = if let Some(rest) = url_str.strip_prefix("file:///") {
            let unescaped = rest.replace("%20", " ");
            if unescaped.as_bytes().get(1) == Some(&b':') {
                unescaped
            } else {
                format!("/{unescaped}")
            }
        } else {
            url_str.replace("%20", " ")
        };
        let path = std::path::Path::new(&raw_path);
        if let Ok(bytes) = std::fs::read(path) {
            return Some(Arc::from(bytes));
        }
        if path.is_relative() {
            let ws_rel = std::path::Path::new("../..").join(path);
            if let Ok(bytes) = std::fs::read(ws_rel) {
                return Some(Arc::from(bytes));
            }
        }
        None
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = url_str;
        None
    }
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

fn extract_fn_arg<'a>(s: &'a str, fn_name: &str) -> Option<&'a str> {
    let lower = s.to_ascii_lowercase();
    let needle = format!("{fn_name}(");
    let pos = lower.find(&needle)?;
    let start = pos + needle.len();
    let close = s[start..].find(')')?;
    Some(&s[start..start + close])
}
