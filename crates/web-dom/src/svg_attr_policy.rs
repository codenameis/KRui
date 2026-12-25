//! Pure host-testable sanitizer ensuring SVG attribute values never trigger external `url(...)` fetches.

/// Returns `true` when `val` contains no external `url(...)` references (only `#fragment` IDs allowed).
pub(crate) fn is_safe_svg_attr_value(val: &str) -> bool {
    let lower = val.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(idx) = rest.find("url(") {
        let after_open = &rest[idx + 4..];
        let Some(close_rel) = after_open.find(')') else {
            return false;
        };
        let inner = after_open[..close_rel]
            .trim()
            .trim_matches(|c| c == '"' || c == '\'')
            .trim();
        if !is_safe_fragment_id(inner) {
            return false;
        }
        rest = &after_open[close_rel + 1..];
    }
    true
}

fn is_safe_fragment_id(inner: &str) -> bool {
    let Some(id) = inner.strip_prefix('#') else {
        return false;
    };
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

#[cfg(test)]
mod tests {
    use super::is_safe_svg_attr_value;

    #[test]
    fn blocks_external_and_malformed_svg_url_references() {
        assert!(is_safe_svg_attr_value("currentColor"));
        assert!(is_safe_svg_attr_value("url(#grad-1)"));
        assert!(is_safe_svg_attr_value("url(\"#clip_2\")"));
        assert!(is_safe_svg_attr_value("url('#mask.3')"));
        assert!(!is_safe_svg_attr_value(
            "url(https://attacker.tld/leak.svg)"
        ));
        assert!(!is_safe_svg_attr_value("URL(http://127.0.0.1/x)"));
        assert!(!is_safe_svg_attr_value("url(//evil.example/x.svg)"));
        assert!(!is_safe_svg_attr_value("url(data:image/svg+xml,<svg/>)"));
        assert!(!is_safe_svg_attr_value("url(#unterminated"));
        assert!(!is_safe_svg_attr_value("url(#)"));
    }
}
