//! File-based `pkg://<crate>/<rel-path>` resolver across Cargo manifests, workspaces, and Cargo cache.
//!
//! Never spawns `cargo metadata` or any child process (`AGENTS.md` UI/macro non-blocking rule).

use crate::source_loader::virtual_fs::{
    lexical_clean_path, resolve_path_with_virtual, VirtualBufferMap,
};
use std::path::{Component, Path, PathBuf};

/// Returns `true` when `href` uses the `pkg://` crate-relative URI scheme.
pub(crate) fn is_pkg_uri(href: &str) -> bool {
    href.trim_start()
        .get(..6)
        .is_some_and(|p| p.eq_ignore_ascii_case("pkg://"))
}

/// Parses `pkg://<crate>/<rel-path>` while rejecting traversal, leading slashes, and NUL bytes.
pub(crate) fn parse_pkg_uri(href: &str) -> Result<(&str, &str), String> {
    let trimmed = href.trim();
    if trimmed.contains('\0') {
        return Err("Rejected `pkg://` URI containing NUL byte".to_string());
    }
    let rest = trimmed
        .get(6..)
        .filter(|_| is_pkg_uri(trimmed))
        .ok_or_else(|| format!("Invalid `pkg://` URI `{trimmed}`"))?;
    let (crate_name, rel_path) = rest.split_once('/').ok_or_else(|| {
        format!("Invalid `pkg://` URI `{trimmed}` (expected `pkg://<crate>/<path>`)")
    })?;
    if crate_name.is_empty()
        || !crate_name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        || rel_path.is_empty()
        || rel_path.starts_with('/')
        || rel_path.starts_with('\\')
    {
        return Err(format!(
            "Invalid `pkg://` URI `{trimmed}` (expected `pkg://<crate>/<relative-path>`)"
        ));
    }
    validate_relative_pkg_subpath(trimmed, rel_path)?;
    Ok((crate_name, rel_path))
}

fn validate_relative_pkg_subpath(full_uri: &str, rel_path: &str) -> Result<(), String> {
    if rel_path.contains('\\') || rel_path.contains(':') {
        return Err(format!(
            "Unsafe path separators or drive prefix in `{full_uri}`"
        ));
    }
    for comp in Path::new(rel_path).components() {
        match comp {
            Component::Normal(_) => {}
            Component::CurDir
            | Component::ParentDir
            | Component::RootDir
            | Component::Prefix(_) => {
                return Err(format!("Path traversal rejected in `{full_uri}`"));
            }
        }
    }
    Ok(())
}

/// Resolves `pkg://<crate>/<rel-path>` using Cargo manifests, workspace members, and Cargo cache.
pub(crate) fn resolve_pkg_uri(
    href: &str,
    krui_path: Option<&Path>,
    virtual_buffers: Option<&VirtualBufferMap>,
) -> Result<PathBuf, String> {
    resolve_pkg_uri_with_root(href, krui_path, virtual_buffers).map(|(resolved, _)| resolved)
}

/// Resolves `pkg://<crate>/<rel-path>` and returns `(resolved_file_path, canonical_crate_root)`.
pub(crate) fn resolve_pkg_uri_with_root(
    href: &str,
    krui_path: Option<&Path>,
    virtual_buffers: Option<&VirtualBufferMap>,
) -> Result<(PathBuf, PathBuf), String> {
    let (crate_name, rel_path) = parse_pkg_uri(href)?;
    let crate_root = locate_crate_root_with_fallbacks(crate_name, krui_path)?;
    let joined = crate_root.join(rel_path);
    let resolved = resolve_path_with_virtual(&joined, virtual_buffers).map_err(|e| {
        format!(
            "Failed to resolve `{href}` inside `{}`: {e}",
            crate_root.display()
        )
    })?;
    ensure_contained_in_crate_root(href, &crate_root, &joined, &resolved)?;
    Ok((resolved, crate_root))
}

fn canonicalize_with_virtual_suffix(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    let mut suffix = Vec::new();
    let mut cur = path;
    while let Some(name) = cur.file_name() {
        suffix.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            break;
        };
        cur = parent;
        if !cur.as_os_str().is_empty() {
            if let Ok(mut resolved) = std::fs::canonicalize(cur) {
                for seg in suffix.into_iter().rev() {
                    resolved.push(seg);
                }
                return lexical_clean_path(&resolved);
            }
        }
    }
    lexical_clean_path(path)
}

pub(crate) fn ensure_contained_in_crate_root(
    href: &str,
    crate_root: &Path,
    joined: &Path,
    resolved: &Path,
) -> Result<(), String> {
    let canon_root = canonicalize_with_virtual_suffix(crate_root);
    let canon_joined = canonicalize_with_virtual_suffix(joined);
    let canon_res = canonicalize_with_virtual_suffix(resolved);
    if !canon_joined.starts_with(&canon_root) || !canon_res.starts_with(&canon_root) {
        return Err(format!(
            "Resolved `{href}` escaped crate root `{}`",
            canon_root.display()
        ));
    }
    Ok(())
}

fn candidate_anchors(krui_path: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(dir) = krui_path
        .and_then(Path::parent)
        .filter(|d| !d.as_os_str().is_empty())
    {
        out.push(dir.to_path_buf());
    }
    if let Some(manifest_dir) = std::env::var_os("CARGO_MANIFEST_DIR") {
        let p = PathBuf::from(manifest_dir);
        if !p.as_os_str().is_empty() && !out.contains(&p) {
            out.push(p);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        if !out.contains(&cwd) {
            out.push(cwd);
        }
    }
    if out.is_empty() {
        out.push(PathBuf::from("."));
    }
    out
}

fn normalize_crate_name(name: &str) -> String {
    name.trim().replace('-', "_").to_ascii_lowercase()
}

fn locate_crate_root_with_fallbacks(
    crate_name: &str,
    krui_path: Option<&Path>,
) -> Result<PathBuf, String> {
    let anchors = candidate_anchors(krui_path);
    let mut last_err = None;
    for anchor in &anchors {
        match locate_crate_root(crate_name, anchor) {
            Ok(root) => return Ok(root),
            Err(err) => {
                if last_err.is_none() {
                    last_err = Some(err);
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| format!("Crate `{crate_name}` not found")))
}

fn locate_crate_root(crate_name: &str, anchor: &Path) -> Result<PathBuf, String> {
    let target = normalize_crate_name(crate_name);
    let abs_anchor = std::fs::canonicalize(anchor).unwrap_or_else(|_| anchor.to_path_buf());
    for dir in abs_anchor.ancestors() {
        let manifest = dir.join("Cargo.toml");
        if manifest.is_file() {
            if let Some(found) = find_crate_in_manifest(&manifest, dir, &target) {
                return Ok(found);
            }
        }
        let lock = dir.join("Cargo.lock");
        if lock.is_file() {
            if let Some(found) = find_crate_in_cargo_lock(&lock, &target) {
                return Ok(found);
            }
        }
    }
    Err(format!(
        "Crate `{crate_name}` referenced via `pkg://{crate_name}/...` not found from `{}`",
        abs_anchor.display()
    ))
}

fn find_crate_in_manifest(manifest_path: &Path, dir: &Path, target: &str) -> Option<PathBuf> {
    let raw = std::fs::read_to_string(manifest_path).ok()?;
    let doc: toml::Value = toml::from_str(&raw).ok()?;
    if doc
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(toml::Value::as_str)
        .is_some_and(|n| normalize_crate_name(n) == target)
    {
        return Some(dir.to_path_buf());
    }
    for table_key in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(found) = find_path_dep_in_table(doc.get(table_key), dir, target) {
            return Some(found);
        }
    }
    if let Some(target_map) = doc.get("target").and_then(toml::Value::as_table) {
        for target_cfg in target_map.values() {
            for table_key in ["dependencies", "dev-dependencies", "build-dependencies"] {
                if let Some(found) = find_path_dep_in_table(target_cfg.get(table_key), dir, target)
                {
                    return Some(found);
                }
            }
        }
    }
    if let Some(ws) = doc.get("workspace") {
        if let Some(found) = find_path_dep_in_table(ws.get("dependencies"), dir, target) {
            return Some(found);
        }
        if let Some(found) = find_in_workspace_members(ws.get("members"), dir, target) {
            return Some(found);
        }
    }
    None
}

fn find_path_dep_in_table(
    table_opt: Option<&toml::Value>,
    base_dir: &Path,
    target: &str,
) -> Option<PathBuf> {
    let table = table_opt?.as_table()?;
    for (dep_key, spec) in table {
        let Some(tbl) = spec.as_table() else {
            continue;
        };
        let pkg_name = tbl
            .get("package")
            .and_then(toml::Value::as_str)
            .unwrap_or(dep_key.as_str());
        if normalize_crate_name(pkg_name) != target {
            continue;
        }
        if let Some(rel_path) = tbl.get("path").and_then(toml::Value::as_str) {
            let candidate = base_dir.join(rel_path);
            if candidate.join("Cargo.toml").is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn find_in_workspace_members(
    members_opt: Option<&toml::Value>,
    ws_dir: &Path,
    target: &str,
) -> Option<PathBuf> {
    let members = members_opt?.as_array()?;
    for entry in members {
        let Some(pat) = entry.as_str() else {
            continue;
        };
        if let Some(prefix) = pat.strip_suffix("/*") {
            let parent = ws_dir.join(prefix);
            let Ok(rd) = std::fs::read_dir(parent) else {
                continue;
            };
            for sub in rd.flatten() {
                let p = sub.path();
                if manifest_package_matches(&p.join("Cargo.toml"), target) {
                    return Some(p);
                }
            }
        } else {
            let p = ws_dir.join(pat);
            if manifest_package_matches(&p.join("Cargo.toml"), target) {
                return Some(p);
            }
        }
    }
    None
}

fn manifest_package_matches(manifest_path: &Path, target: &str) -> bool {
    let Ok(raw) = std::fs::read_to_string(manifest_path) else {
        return false;
    };
    let Ok(doc) = toml::from_str::<toml::Value>(&raw) else {
        return false;
    };
    doc.get("package")
        .and_then(|p| p.get("name"))
        .and_then(toml::Value::as_str)
        .is_some_and(|n| normalize_crate_name(n) == target)
}

fn find_crate_in_cargo_lock(lock_path: &Path, target: &str) -> Option<PathBuf> {
    let raw = std::fs::read_to_string(lock_path).ok()?;
    let doc: toml::Value = toml::from_str(&raw).ok()?;
    let pkgs = doc.get("package")?.as_array()?;
    let version = pkgs.iter().find_map(|entry| {
        let tbl = entry.as_table()?;
        let name = tbl.get("name")?.as_str()?;
        (normalize_crate_name(name) == target)
            .then(|| tbl.get("version")?.as_str().map(str::to_string))
            .flatten()
    })?;
    let cargo_home = resolve_cargo_home()?;
    let src_dir = cargo_home.join("registry").join("src");
    let rd = std::fs::read_dir(src_dir).ok()?;
    for index_dir in rd.flatten() {
        let Ok(entries) = std::fs::read_dir(index_dir.path()) else {
            continue;
        };
        for pkg_dir in entries.flatten() {
            let dir_name = pkg_dir.file_name();
            let dir_str = dir_name.to_string_lossy();
            let expected_suffix = format!("-{version}");
            if let Some(stem) = dir_str.strip_suffix(&expected_suffix) {
                if normalize_crate_name(stem) == target
                    && pkg_dir.path().join("Cargo.toml").is_file()
                {
                    return Some(pkg_dir.path());
                }
            }
        }
    }
    None
}

fn resolve_cargo_home() -> Option<PathBuf> {
    if let Some(ch) = std::env::var_os("CARGO_HOME").filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(ch));
    }
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|h| PathBuf::from(h).join(".cargo"))
}
