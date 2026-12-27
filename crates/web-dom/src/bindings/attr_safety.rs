//! HTML attribute, raster `data:image/*` URI, and inline style XSS guards for `krui-web`.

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

pub(super) fn is_safe_inline_style(css_text: &str) -> bool {
    !css_text.contains('\\')
        && !crate::svg_attr_policy::contains_unsafe_css_func(css_text)
        && !css_text
            .bytes()
            .any(|b| (b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r')) || b == 0x7F)
}

/// Returns `false` for unsafe HTML attributes (`on*`, `srcdoc`) or dangerous URL schemes
/// (`javascript:`, `vbscript:`, non-raster `data:` after stripping ASCII control/whitespace).
pub(crate) fn is_safe_html_attr(name: &str, value: &str) -> bool {
    let low = name.to_ascii_lowercase();
    if low == "srcdoc" || (low.starts_with("on") && low.len() > 2) {
        return false;
    }
    if low == "style" {
        return is_safe_inline_style(value);
    }
    if matches!(
        low.as_str(),
        "href" | "src" | "action" | "formaction" | "xlink:href" | "poster" | "data"
    ) {
        let normalized: String = value
            .chars()
            .filter(|c| !c.is_ascii_control() && !c.is_ascii_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        if normalized.starts_with("javascript:")
            || normalized.starts_with("vbscript:")
            || (normalized.starts_with("data:") && !is_safe_data_image_uri(&normalized))
        {
            return false;
        }
    }
    true
}
