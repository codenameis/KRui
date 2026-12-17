//! In-memory virtual buffer lookup, lexical path normalization, and source reading helpers.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Map of workspace file paths to unsaved in-memory UTF-8 buffer contents for live preview.
pub type VirtualBufferMap = HashMap<PathBuf, String>;

pub(crate) fn lexical_clean_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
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

fn strip_windows_verbatim_prefix(s: String) -> String {
    if s.get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("//?/unc/"))
    {
        format!("//{}", &s[8..])
    } else if s.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("//?/")) {
        s[4..].to_string()
    } else {
        s
    }
}

fn fast_lexical_key(path: &Path) -> String {
    let s = strip_windows_verbatim_prefix(
        lexical_clean_path(path)
            .to_string_lossy()
            .replace('\\', "/"),
    );
    if cfg!(windows) {
        s.to_ascii_lowercase()
    } else {
        s
    }
}

pub(crate) fn normalize_virtual_key(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| lexical_clean_path(path));
    let s = strip_windows_verbatim_prefix(resolved.to_string_lossy().replace('\\', "/"));
    if cfg!(windows) {
        s.to_ascii_lowercase()
    } else {
        s
    }
}

pub(crate) fn normalize_virtual_buffers(map: &VirtualBufferMap) -> VirtualBufferMap {
    let mut out = VirtualBufferMap::with_capacity(map.len() * 2);
    for (k, v) in map {
        let norm = PathBuf::from(normalize_virtual_key(k));
        out.entry(norm).or_insert_with(|| v.clone());
        out.entry(k.clone()).or_insert_with(|| v.clone());
    }
    out
}

/// Looks up `path` inside an optional [`VirtualBufferMap`] using exact or normalized path matching.
pub(crate) fn lookup_virtual_buffer<'a>(
    virtual_buffers: Option<&'a VirtualBufferMap>,
    path: &Path,
) -> Option<&'a str> {
    let map = virtual_buffers?;
    if let Some(direct) = map.get(path) {
        return Some(direct.as_str());
    }
    let needle_norm = normalize_virtual_key(path);
    if let Some(norm_hit) = map.get(Path::new(&needle_norm)) {
        return Some(norm_hit.as_str());
    }
    let needle_lex = fast_lexical_key(path);
    for (k, v) in map {
        if fast_lexical_key(k) == needle_lex {
            return Some(v.as_str());
        }
    }
    None
}

/// Resolves `path` to canonical form or accepts it when an in-memory virtual buffer exists.
pub(crate) fn resolve_path_with_virtual(
    path: &Path,
    virtual_buffers: Option<&VirtualBufferMap>,
) -> Result<PathBuf, std::io::Error> {
    match std::fs::canonicalize(path) {
        Ok(canonical) => Ok(canonical),
        Err(err) => {
            if lookup_virtual_buffer(virtual_buffers, path).is_some() {
                Ok(path.to_path_buf())
            } else {
                Err(err)
            }
        }
    }
}

/// Reads UTF-8 source from `virtual_buffers` if present, otherwise from disk at `path`.
pub(crate) fn read_text_with_virtual(
    path: &Path,
    virtual_buffers: Option<&VirtualBufferMap>,
) -> Result<String, std::io::Error> {
    if let Some(buf) = lookup_virtual_buffer(virtual_buffers, path) {
        return Ok(buf.to_string());
    }
    std::fs::read_to_string(path)
}
