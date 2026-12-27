//! XSS attribute / URL scheme guards and design-time directive validation for `.htmlx`.

use proc_macro2::Span;

const LEGACY_LAYOUT_ATTRS: &[&str] = &[
    "gap",
    "padding",
    "margin",
    "bg",
    "background",
    "flex",
    "direction",
    "align",
    "justify",
    "radius",
    "border",
    "shadow",
    "font-size",
    "color",
    "style",
];

pub(super) fn is_legacy_layout_attr(name_low: &str) -> bool {
    LEGACY_LAYOUT_ATTRS.contains(&name_low)
}

pub(super) fn is_forbidden_raw_attr(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low == "srcdoc" || (low.starts_with("on") && low.len() > 2)
}

fn is_safe_data_image_uri(normalized: &str) -> bool {
    let Some(rest) = normalized.strip_prefix("data:image/") else {
        return false;
    };
    let mime_end = rest.find([';', ',']).unwrap_or(rest.len());
    mime_end < rest.len()
        && matches!(
            &rest[..mime_end],
            "png"
                | "jpeg"
                | "jpg"
                | "gif"
                | "webp"
                | "avif"
                | "bmp"
                | "x-icon"
                | "vnd.microsoft.icon"
        )
}

pub(super) fn is_unsafe_url_attr(name: &str, value: &str) -> bool {
    let low_name = name.to_ascii_lowercase();
    if !matches!(
        low_name.as_str(),
        "href" | "src" | "action" | "formaction" | "xlink:href" | "poster" | "data"
    ) {
        return false;
    }
    let normalized: String = value
        .chars()
        .filter(|c| !c.is_ascii_control() && !c.is_ascii_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    normalized.starts_with("javascript:")
        || normalized.starts_with("vbscript:")
        || (normalized.starts_with("data:") && !is_safe_data_image_uri(&normalized))
}

pub(in crate::htmlx_parse) fn validate_design_attr(
    name: &str,
    val: Option<&str>,
    is_each_template: bool,
    span: Span,
) -> syn::Result<()> {
    let valid = match name {
        "d:text" | "d:src" => true,
        n if n.starts_with("d:class.") && n.len() > 8 => {
            matches!(val, Some("true") | Some("false"))
        }
        "d:count" if is_each_template => val.is_some_and(|v| v.parse::<u32>().is_ok()),
        _ => false,
    };
    if !valid {
        return Err(syn::Error::new(
            span,
            format!("invalid design-time attribute `{name}`"),
        ));
    }
    Ok(())
}

pub(in crate::htmlx_parse) fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_xss_event_attrs_srcdoc_and_unsafe_url_schemes() {
        assert!(is_forbidden_raw_attr("onclick"));
        assert!(is_forbidden_raw_attr("ONERROR"));
        assert!(is_forbidden_raw_attr("srcdoc"));
        assert!(!is_forbidden_raw_attr("id"));
        assert!(is_unsafe_url_attr("href", "java\tscript:alert(1)"));
        assert!(is_unsafe_url_attr("src", "vbscript:msgbox(1)"));
        assert!(is_unsafe_url_attr("data", "data:text/html,<script>"));
        assert!(is_unsafe_url_attr(
            "src",
            "data:image/svg+xml,<svg onload=alert(1)>"
        ));
        assert!(is_unsafe_url_attr(
            "href",
            "data:image/svg+xml;base64,PHN2Zz4="
        ));
        assert!(!is_unsafe_url_attr("src", "data:image/png;base64,AAAA"));
    }
}
