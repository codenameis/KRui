//! Low-level HTML tag/attribute scanning and `<component name="...">` discovery helpers.

pub(crate) fn skip_comment_or_raw_block(source: &str, idx: usize) -> Option<usize> {
    if source[idx..].starts_with("<!--") {
        let end = source[idx + 4..].find("-->")?;
        return Some(idx + 4 + end + 3);
    }
    if source[idx..].starts_with("<style") {
        let end = source[idx..].find("</style>")?;
        return Some(idx + end + "</style>".len());
    }
    None
}

pub(crate) fn read_tag_slice(source: &str, start: usize) -> Option<(usize, &str)> {
    let bytes = source.as_bytes();
    let (mut i, mut quote, mut brace_depth) = (start + 1, None::<u8>, 0_usize);
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'{' => brace_depth += 1,
            None if b == b'}' => brace_depth = brace_depth.saturating_sub(1),
            None if b == b'>' && brace_depth == 0 => return Some((i + 1, &source[start..=i])),
            _ => {}
        }
        i += 1;
    }
    None
}

pub(crate) fn tag_name_lower(tag_slice: &str) -> String {
    tag_slice
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim_end_matches('/')
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub(crate) fn extract_quoted_attr(tag_slice: &str, attr_name: &str) -> Option<String> {
    let pattern = format!("{attr_name}=");
    let bytes = tag_slice.as_bytes();
    for (pos, _) in tag_slice.match_indices(&pattern) {
        if pos == 0 || !bytes[pos - 1].is_ascii_whitespace() {
            continue;
        }
        let rest = tag_slice[pos + pattern.len()..].trim_start();
        let quote = rest.as_bytes().first().copied()?;
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        let after = &rest[1..];
        let end = after.find(quote as char)?;
        return Some(after[..end].to_string());
    }
    None
}

/// Lists all `<component name="...">` declarations inside `source` in declaration order.
#[must_use]
pub fn list_declared_components(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut idx = 0_usize;
    let bytes = source.as_bytes();
    while idx < bytes.len() {
        if bytes[idx] != b'<' {
            let step = source[idx..].chars().next().map_or(1, char::len_utf8);
            idx += step;
            continue;
        }
        if let Some(next) = skip_comment_or_raw_block(source, idx) {
            idx = next;
            continue;
        }
        if source[idx..].starts_with("<component")
            && bytes.get(idx + 10).is_some_and(u8::is_ascii_whitespace)
        {
            if let Some((tag_end, tag_slice)) = read_tag_slice(source, idx) {
                if let Some(name) = extract_quoted_attr(tag_slice, "name") {
                    if !out.contains(&name) {
                        out.push(name);
                    }
                }
                idx = tag_end;
                continue;
            }
        }
        idx += 1;
    }
    out
}
