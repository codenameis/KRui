//! Author cascade-layer ordering prelude synthesis (`@layer tokens, base, components, utilities;`).

use std::borrow::Cow;

/// Default Phase 1 author cascade layer order prelude registered before document stylesheets.
pub const AUTHOR_LAYER_ORDER_PRELUDE: &str = "@layer tokens, base, components, utilities;";

const CANONICAL_AUTHOR_LAYERS: [&str; 4] = ["tokens", "base", "components", "utilities"];

#[inline]
fn canonical_layer_index(name: &str) -> Option<usize> {
    CANONICAL_AUTHOR_LAYERS.iter().position(|&c| c == name)
}

fn skip_css_comment_or_string(bytes: &[u8], i: usize) -> Option<usize> {
    if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
        let mut j = i + 2;
        while j + 1 < bytes.len() && !(bytes[j] == b'*' && bytes[j + 1] == b'/') {
            j += 1;
        }
        return Some((j + 2).min(bytes.len()));
    }
    if bytes[i] == b'"' || bytes[i] == b'\'' {
        let q = bytes[i];
        let mut j = i + 1;
        while j < bytes.len() {
            if bytes[j] == b'\\' {
                j += 2;
            } else if bytes[j] == q {
                return Some(j + 1);
            } else {
                j += 1;
            }
        }
        return Some(bytes.len());
    }
    None
}

fn collect_top_level_layer_stmt_names(css: &str) -> Vec<&str> {
    let bytes = css.as_bytes();
    let (mut i, mut depth, mut out) = (0_usize, 0_usize, Vec::new());
    while i < bytes.len() {
        if let Some(next) = skip_css_comment_or_string(bytes, i) {
            i = next;
            continue;
        }
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            b'@' if depth == 0
                && i + 7 <= bytes.len()
                && bytes[i..i + 6].eq_ignore_ascii_case(b"@layer")
                && bytes[i + 6].is_ascii_whitespace()
                && i.checked_sub(1).is_none_or(|p| {
                    !(bytes[p].is_ascii_alphanumeric() || matches!(bytes[p], b'-' | b'_'))
                }) =>
            {
                let start = i + 6;
                let mut j = start;
                while j < bytes.len() {
                    if let Some(next) = skip_css_comment_or_string(bytes, j) {
                        j = next;
                        continue;
                    }
                    if matches!(bytes[j], b';' | b'{') {
                        break;
                    }
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b';' {
                    out.extend(parse_layer_stmt_names(css, start, j));
                    i = j + 1;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

fn parse_layer_stmt_names(css: &str, start: usize, end: usize) -> Vec<&str> {
    let bytes = css.as_bytes();
    let mut stmt_names = Vec::new();
    let mut seg_start: Option<usize> = None;
    let mut seg_done = false;
    let mut k = start;
    while k < end {
        if matches!(bytes[k], b'"' | b'\'') {
            return Vec::new();
        }
        if let Some(next) = skip_css_comment_or_string(bytes, k) {
            if let Some(s) = seg_start.take() {
                stmt_names.push(&css[s..k]);
                seg_done = true;
            }
            k = next;
            continue;
        }
        if bytes[k] == b',' {
            if let Some(s) = seg_start.take() {
                stmt_names.push(&css[s..k]);
            }
            seg_done = false;
            k += 1;
            continue;
        }
        let Some(ch) = css[k..end].chars().next() else {
            break;
        };
        if ch.is_whitespace() {
            if let Some(s) = seg_start.take() {
                stmt_names.push(&css[s..k]);
                seg_done = true;
            }
        } else if seg_done {
            return Vec::new();
        } else if seg_start.is_none() {
            seg_start = Some(k);
        }
        k += ch.len_utf8();
    }
    if let Some(s) = seg_start.take() {
        stmt_names.push(&css[s..end]);
    }
    stmt_names.into_iter().filter(|n| !n.is_empty()).collect()
}

/// Preserves `@layer tokens, base, components, utilities;` while hoisting non-canonical pre-layers
/// declared ahead of canonical layers in author `@layer ...;` statements (e.g. `@layer reset, components;`).
#[must_use]
pub fn build_effective_layer_prelude(sheets: &[&str]) -> Cow<'static, str> {
    if !sheets.iter().any(|s| {
        s.as_bytes()
            .windows(6)
            .any(|w| w.eq_ignore_ascii_case(b"@layer"))
    }) {
        return Cow::Borrowed(AUTHOR_LAYER_ORDER_PRELUDE);
    }
    let mut rev_buckets: [Vec<&str>; 4] = Default::default();
    let mut seen: Vec<&str> = CANONICAL_AUTHOR_LAYERS.to_vec();
    for s in sheets {
        let names = collect_top_level_layer_stmt_names(s);
        let mut next_canon: Option<usize> = None;
        for &name in names.iter().rev() {
            if let Some(ci) = canonical_layer_index(name) {
                next_canon = Some(ci);
            } else if let Some(ci) = next_canon
                && !seen.contains(&name)
            {
                seen.push(name);
                rev_buckets[ci].push(name);
            }
        }
    }
    if rev_buckets.iter().all(Vec::is_empty) {
        return Cow::Borrowed(AUTHOR_LAYER_ORDER_PRELUDE);
    }
    let mut ordered = Vec::with_capacity(seen.len());
    for (ci, canon) in CANONICAL_AUTHOR_LAYERS.iter().enumerate() {
        ordered.extend(rev_buckets[ci].iter().rev().copied());
        ordered.push(canon);
    }
    Cow::Owned(format!("@layer {};", ordered.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::{AUTHOR_LAYER_ORDER_PRELUDE, build_effective_layer_prelude};

    #[test]
    fn layer_prelude_hoists_author_pre_layers_only_before_canonical_layers() {
        assert_eq!(
            build_effective_layer_prelude(&[".a{}"]),
            AUTHOR_LAYER_ORDER_PRELUDE
        );
        assert_eq!(
            build_effective_layer_prelude(&["@layer reset, components;"]),
            "@layer tokens, base, reset, components, utilities;"
        );
        assert_eq!(
            build_effective_layer_prelude(&[
                "@layer properties;\n@layer theme, base, components, utilities;"
            ]),
            "@layer tokens, properties, theme, base, components, utilities;"
        );
        assert_eq!(
            build_effective_layer_prelude(&["@layer lo, hi;"]),
            AUTHOR_LAYER_ORDER_PRELUDE
        );
    }
}
