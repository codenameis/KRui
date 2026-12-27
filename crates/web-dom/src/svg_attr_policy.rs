//! Pure host-testable sanitizer ensuring SVG attribute values never trigger external `url(...)` fetches.

#[cfg(any(target_arch = "wasm32", test))]
const ALLOWED_SVG_FUNCS: &[&str] = &[
    "url",
    "rgb",
    "rgba",
    "hsl",
    "hsla",
    "oklch",
    "oklab",
    "lab",
    "lch",
    "color-mix",
    "calc",
    "translate",
    "translatex",
    "translatey",
    "scale",
    "scalex",
    "scaley",
    "rotate",
    "skewx",
    "skewy",
    "matrix",
    "path",
    "polygon",
    "circle",
    "ellipse",
    "inset",
];

/// Returns `true` when `val` contains no CSS escapes, disallowed functions, or external `url(...)` references.
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn is_safe_svg_attr_value(val: &str) -> bool {
    if val.contains('\\') {
        return false;
    }
    let lower = val.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut depth = 0_usize;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b')' {
            if depth == 0 {
                return false;
            }
            depth -= 1;
            continue;
        }
        if b != b'(' {
            continue;
        }
        let mut start = i;
        while start > 0
            && (bytes[start - 1].is_ascii_alphanumeric()
                || bytes[start - 1] == b'-'
                || bytes[start - 1] == b'_')
        {
            start -= 1;
        }
        let fn_name = &lower[start..i];
        if fn_name.is_empty() {
            if depth == 0 {
                return false;
            }
            depth += 1;
            continue;
        }
        if !ALLOWED_SVG_FUNCS.contains(&fn_name) {
            return false;
        }
        if fn_name == "url" {
            let after_open = &lower[i + 1..];
            let Some(close_rel) = after_open.find(')') else {
                return false;
            };
            let raw_inner = after_open[..close_rel].trim();
            let inner = match (raw_inner.as_bytes().first(), raw_inner.as_bytes().last()) {
                (Some(b'"'), Some(b'"')) | (Some(b'\''), Some(b'\'')) if raw_inner.len() >= 2 => {
                    raw_inner[1..raw_inner.len() - 1].trim()
                }
                _ => raw_inner,
            };
            if !is_safe_fragment_id(inner) {
                return false;
            }
        }
        depth += 1;
    }
    depth == 0
}

/// Prefixes local `url(#id)` references in a validated SVG attribute value to prevent DOM ID collisions.
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn rewrite_svg_url_refs(val: &str, prefix: &str) -> String {
    let lower = val.to_ascii_lowercase();
    let mut out = String::with_capacity(val.len());
    let mut pos = 0_usize;
    while let Some(rel) = lower[pos..].find("url(") {
        let abs = pos + rel;
        let Some(close_rel) = lower[abs + 4..].find(')') else {
            break;
        };
        let close = abs + 4 + close_rel;
        out.push_str(&val[pos..abs + 4]);
        let inner = &val[abs + 4..close];
        if let Some(hash_rel) = inner.find('#') {
            let id_start = abs + 4 + hash_rel + 1;
            out.push_str(&val[abs + 4..id_start]);
            out.push_str(prefix);
            out.push_str(&val[id_start..close]);
        } else {
            out.push_str(inner);
        }
        out.push(')');
        pos = close + 1;
    }
    out.push_str(&val[pos..]);
    out
}

/// Returns `true` when a CSS custom property value references potentially external or executable functions.
pub(crate) fn contains_unsafe_css_func(val: &str) -> bool {
    let lower = val.to_ascii_lowercase();
    lower.contains("url(")
        || lower.contains("image-set(")
        || lower.contains("expression(")
        || lower.contains("-moz-binding")
}

#[cfg(any(target_arch = "wasm32", test))]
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
        let allowed = [
            "currentColor",
            "url(#grad-1)",
            "url(\"#clip_2\")",
            "url('#mask.3')",
            "translate(10, 20) rotate(45)",
            "calc((100% - 8px) / 2)",
        ];
        for val in allowed {
            assert!(is_safe_svg_attr_value(val), "expected safe: {val}");
        }
        let blocked = [
            "url(https://attacker.tld/leak.svg)",
            "URL(http://127.0.0.1/x)",
            "url(//evil.example/x.svg)",
            "url(data:image/svg+xml,<svg/>)",
            "url(#unterminated",
            "url(#)",
            "\\75 rl(https://attacker.tld/leak)",
            "u\\72 l(https://evil.example/x)",
            "expression(alert(1))",
            "image-set(url(#a) 1x)",
            "var(--accent)",
            "url('\"#id\")",
            "url(\"#id')",
            "(100%)",
            "((100%))",
        ];
        for val in blocked {
            assert!(!is_safe_svg_attr_value(val), "expected blocked: {val}");
        }
        assert!(super::contains_unsafe_css_func(
            "url(https://evil.example/a)"
        ));
        assert!(super::contains_unsafe_css_func("URL(data:text/plain,x)"));
        assert!(super::contains_unsafe_css_func("image-set(a 1x)"));
        assert!(super::contains_unsafe_css_func("expression(alert(1))"));
        assert!(super::contains_unsafe_css_func("-moz-binding: none"));
        assert!(!super::contains_unsafe_css_func("calc(10px + 2px)"));
        assert_eq!(
            super::rewrite_svg_url_refs("url(#grad-1) url(\"#krui-root\")", "krui-svg-7-"),
            "url(#krui-svg-7-grad-1) url(\"#krui-svg-7-krui-root\")"
        );
    }
}
