//! Lexical path normalization, relative stylesheet/link rewriting, and HTML offset utilities.

use krui_compiler::VirtualBufferMap;
use std::path::{Component, Path, PathBuf};

const WIN_UNC_PREFIX: &str = "//?/unc/";
const WIN_VERBATIM_PREFIX: &str = "//?/";
const HTML_COMMENT_OPEN: &str = "<!--";
const HTML_COMMENT_CLOSE: &str = "-->";

pub(super) fn rewrite_href_between_dirs(from_dir: &Path, to_dir: &Path, href: &str) -> String {
    let lower = href.trim().to_ascii_lowercase();
    if lower.starts_with("pkg://")
        || lower.starts_with("krui://")
        || lower.starts_with("krui:")
        || lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("data:")
        || Path::new(href).is_absolute()
    {
        return href.to_string();
    }
    let abs_target = from_dir.join(href);
    relative_href(to_dir, &abs_target).unwrap_or_else(|| href.to_string())
}

pub(super) fn relative_href(from_dir: &Path, to_file: &Path) -> Option<String> {
    let from_clean = lexical_normalize_path(from_dir);
    let to_clean = lexical_normalize_path(to_file);
    let from_comps: Vec<Component<'_>> = from_clean.components().collect();
    let to_comps: Vec<Component<'_>> = to_clean.components().collect();
    let common = from_comps
        .iter()
        .zip(to_comps.iter())
        .take_while(|(a, b)| comp_eq(a, b))
        .count();
    if common == 0 && (from_clean.is_absolute() || to_clean.is_absolute()) {
        return Some(to_clean.to_string_lossy().replace('\\', "/"));
    }
    let mut parts = Vec::new();
    for comp in &from_comps[common..] {
        if matches!(comp, Component::Normal(_)) {
            parts.push("..".to_string());
        }
    }
    for comp in &to_comps[common..] {
        if let Component::Normal(seg) = comp {
            parts.push(seg.to_string_lossy().into_owned());
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

pub(super) fn lexical_normalize_path(path: &Path) -> PathBuf {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = resolved.to_string_lossy().replace('\\', "/");
    let stripped = if s
        .get(..WIN_UNC_PREFIX.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(WIN_UNC_PREFIX))
    {
        format!("//{}", &s[WIN_UNC_PREFIX.len()..])
    } else if s
        .get(..WIN_VERBATIM_PREFIX.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(WIN_VERBATIM_PREFIX))
    {
        s[WIN_VERBATIM_PREFIX.len()..].to_string()
    } else {
        s
    };
    let mut out = PathBuf::new();
    for comp in Path::new(&stripped).components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !matches!(
                    out.components().next_back(),
                    None | Some(Component::ParentDir | Component::RootDir | Component::Prefix(_))
                ) {
                    out.pop();
                } else {
                    out.push(comp);
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn comp_eq(a: &Component<'_>, b: &Component<'_>) -> bool {
    if cfg!(windows) {
        a.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    } else {
        a == b
    }
}

pub(super) fn paths_match_lexical(a: &Path, b: &Path) -> bool {
    let na = lexical_normalize_path(a)
        .to_string_lossy()
        .replace('\\', "/");
    let nb = lexical_normalize_path(b)
        .to_string_lossy()
        .replace('\\', "/");
    if cfg!(windows) {
        na.eq_ignore_ascii_case(&nb)
    } else {
        na == nb
    }
}

pub(super) fn push_unique_link(
    dst: &mut Vec<(String, String)>,
    existing: &[(String, String)],
    rel: &str,
    href: &str,
) {
    let norm_href = href.trim();
    if existing.iter().any(|(r, h)| r == rel && h == norm_href)
        || dst.iter().any(|(r, h)| r == rel && h == norm_href)
    {
        return;
    }
    dst.push((rel.to_string(), norm_href.to_string()));
}

pub(super) fn read_source_with_vbufs(
    path: &Path,
    vbufs: Option<&VirtualBufferMap>,
) -> Option<String> {
    if let Some(map) = vbufs {
        for (k, v) in map {
            if paths_match_lexical(k, path) {
                return Some(v.clone());
            }
        }
    }
    std::fs::read_to_string(path).ok()
}

pub(super) fn line_at_offset(source: &str, byte_offset: usize) -> u32 {
    let clamped = byte_offset.min(source.len());
    source.as_bytes()[..clamped]
        .iter()
        .filter(|&&b| b == b'\n')
        .count() as u32
        + 1
}

pub(super) fn skip_comment_or_style(source: &str, idx: usize) -> Option<usize> {
    if source[idx..].starts_with(HTML_COMMENT_OPEN) {
        let end = source[idx + HTML_COMMENT_OPEN.len()..].find(HTML_COMMENT_CLOSE)?;
        return Some(idx + HTML_COMMENT_OPEN.len() + end + HTML_COMMENT_CLOSE.len());
    }
    if source[idx..].starts_with("<style") {
        let end = source[idx..].find("</style>")?;
        return Some(idx + end + "</style>".len());
    }
    None
}

pub(super) fn is_void_tag(tag_lower: &str) -> bool {
    matches!(tag_lower, "link" | "img" | "input" | "br" | "hr" | "meta")
}
