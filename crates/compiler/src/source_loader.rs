//! Linked/companion CSS loading and in-memory `VirtualBufferMap` overrides.

pub(crate) mod virtual_fs;

use crate::css_collect::CollectedStylesheets;
use crate::pkg_resolver::{ensure_contained_in_crate_root, is_pkg_uri, resolve_pkg_uri_with_root};
use crate::CompileError;
use std::path::{Path, PathBuf};
#[cfg(test)]
use virtual_fs::normalize_virtual_key;
pub use virtual_fs::VirtualBufferMap;
pub(crate) use virtual_fs::{
    lookup_virtual_buffer, normalize_virtual_buffers, read_text_with_virtual,
    resolve_path_with_virtual,
};

/// Returns `true` when `href` selects the minimal browser-UA unstyled preset (`krui://preset/unstyled`).
pub(crate) fn is_unstyled_preset_uri(href: &str) -> bool {
    matches!(
        href.trim().to_ascii_lowercase().as_str(),
        "krui://preset/unstyled" | "krui:unstyled" | "unstyled"
    )
}

pub(crate) fn load_linked_and_companion_css(
    source: &str,
    linked_hrefs: &[(String, usize)],
    krui_path: Option<&Path>,
    virtual_buffers: Option<&VirtualBufferMap>,
    comp_scope: Option<&str>,
    collector: &mut CollectedStylesheets,
) -> Result<(), CompileError> {
    let scope = CssLoadScope {
        krui_path,
        virtual_buffers,
        comp_scope,
    };
    for (href, link_offset) in linked_hrefs {
        load_single_linked_css(source, href, *link_offset, scope, collector)?;
    }
    if let Some(kpath) = krui_path {
        load_companion_css(kpath, virtual_buffers, comp_scope, collector)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct CssLoadScope<'a> {
    krui_path: Option<&'a Path>,
    virtual_buffers: Option<&'a VirtualBufferMap>,
    comp_scope: Option<&'a str>,
}

fn load_single_linked_css(
    source: &str,
    href: &str,
    link_offset: usize,
    scope: CssLoadScope<'_>,
    collector: &mut CollectedStylesheets,
) -> Result<(), CompileError> {
    if href.contains('\0') {
        return Err(CompileError::at_offset(
            source,
            link_offset,
            "Rejected `<link href>` containing NUL byte",
        ));
    }
    if is_unstyled_preset_uri(href) {
        collector.unstyled = true;
        return Ok(());
    }
    if href.trim().to_ascii_lowercase().starts_with("krui:") {
        return Err(CompileError::at_offset(
            source,
            link_offset,
            format!(
                "Built-in theme preset URI `{href}` was removed; use `krui://preset/unstyled` with pure CSS `[data-theme]` rules"
            ),
        ));
    }
    let canonical = resolve_link_target(
        source,
        href,
        link_offset,
        scope.krui_path,
        scope.virtual_buffers,
    )?;
    if collector.record_loaded_css_scope(&canonical, scope.comp_scope) {
        let file_css = read_text_with_virtual(&canonical, scope.virtual_buffers).map_err(|e| {
            CompileError::at_offset(
                source,
                link_offset,
                format!("Failed to read CSS file `{}`: {e}", canonical.display()),
            )
        })?;
        push_css_file_scoped(
            collector,
            &file_css,
            &canonical,
            scope.comp_scope,
            scope.virtual_buffers,
        )?;
    }
    Ok(())
}

fn push_css_file_scoped(
    collector: &mut CollectedStylesheets,
    file_css: &str,
    canonical: &Path,
    comp_scope: Option<&str>,
    virtual_buffers: Option<&VirtualBufferMap>,
) -> Result<(), CompileError> {
    let slice = crate::css_collect::CssSourceSlice {
        full_source: file_css,
        base_offset: 0,
        css: file_css,
    };
    if let Some(scope) = comp_scope {
        collector.push_component_css(slice, Some(canonical), Some(scope), virtual_buffers)
    } else {
        collector.push_author_css(file_css, 0, file_css, Some(canonical), virtual_buffers)
    }
}

pub(crate) fn resolve_link_target(
    source: &str,
    href: &str,
    link_offset: usize,
    krui_path: Option<&Path>,
    virtual_buffers: Option<&VirtualBufferMap>,
) -> Result<PathBuf, CompileError> {
    resolve_link_target_with_root(source, href, link_offset, krui_path, None, virtual_buffers)
        .map(|(resolved, _)| resolved)
}

pub(crate) fn resolve_link_target_with_root(
    source: &str,
    href: &str,
    link_offset: usize,
    krui_path: Option<&Path>,
    active_crate_root: Option<&Path>,
    virtual_buffers: Option<&VirtualBufferMap>,
) -> Result<(PathBuf, Option<PathBuf>), CompileError> {
    if href.contains('\0') {
        return Err(CompileError::at_offset(
            source,
            link_offset,
            "NUL byte rejected in `<link href>`",
        ));
    }
    if is_pkg_uri(href) {
        return resolve_pkg_uri_with_root(href, krui_path, virtual_buffers)
            .map(|(resolved, root)| (resolved, Some(root)))
            .map_err(|msg| CompileError::at_offset(source, link_offset, msg));
    }
    let Some(kpath) = krui_path else {
        return Err(CompileError::at_offset(
            source,
            link_offset,
            format!(
                "External `<link href=\"{href}\">` requires file-backed `.krui` compilation (`include_krui!`) or `pkg://` URI"
            ),
        ));
    };
    let base_dir = kpath.parent().unwrap_or(Path::new("."));
    let candidate = base_dir.join(href);
    let resolved = resolve_path_with_virtual(&candidate, virtual_buffers).map_err(|e| {
        CompileError::at_offset(
            source,
            link_offset,
            format!(
                "Failed to read linked file `{href}` (`{}`): {e}",
                candidate.display()
            ),
        )
    })?;
    if let Some(root) = active_crate_root {
        ensure_contained_in_crate_root(href, root, &candidate, &resolved)
            .map_err(|msg| CompileError::at_offset(source, link_offset, msg))?;
    }
    Ok((resolved, active_crate_root.map(Path::to_path_buf)))
}

pub(crate) fn load_kit_pack_stylesheets(
    source: &str,
    linked_css: &[(String, usize)],
    kit_file: &Path,
    crate_root: Option<&Path>,
    virtual_buffers: Option<&VirtualBufferMap>,
    collector: &mut CollectedStylesheets,
) -> Result<(), CompileError> {
    for (href, offset) in linked_css {
        let (canonical, _) = resolve_link_target_with_root(
            source,
            href,
            *offset,
            Some(kit_file),
            crate_root,
            virtual_buffers,
        )?;
        if collector.record_loaded_css_scope(&canonical, None) {
            let file_css = read_text_with_virtual(&canonical, virtual_buffers).map_err(|e| {
                CompileError::at_offset(
                    source,
                    *offset,
                    format!("Failed to read CSS file `{}`: {e}", canonical.display()),
                )
            })?;
            collector.push_component_css(
                crate::css_collect::CssSourceSlice {
                    full_source: &file_css,
                    base_offset: 0,
                    css: &file_css,
                },
                Some(&canonical),
                None,
                virtual_buffers,
            )?;
        }
    }
    Ok(())
}

fn load_companion_css(
    kpath: &Path,
    virtual_buffers: Option<&VirtualBufferMap>,
    comp_scope: Option<&str>,
    collector: &mut CollectedStylesheets,
) -> Result<(), CompileError> {
    let companion_css = kpath.with_extension("css");
    if !companion_css.exists() && lookup_virtual_buffer(virtual_buffers, &companion_css).is_none() {
        return Ok(());
    }
    let canonical_companion =
        resolve_path_with_virtual(&companion_css, virtual_buffers).map_err(|e| {
            CompileError::new(
                1,
                1,
                format!(
                    "Failed to resolve companion CSS file `{}`: {e}",
                    companion_css.display()
                ),
            )
        })?;
    if collector.record_loaded_css_scope(&canonical_companion, comp_scope) {
        let file_css =
            read_text_with_virtual(&canonical_companion, virtual_buffers).map_err(|e| {
                CompileError::new(
                    1,
                    1,
                    format!(
                        "Failed to read companion CSS file `{}`: {e}",
                        canonical_companion.display()
                    ),
                )
            })?;
        push_css_file_scoped(
            collector,
            &file_css,
            &canonical_companion,
            comp_scope,
            virtual_buffers,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_virtual_key_strips_windows_verbatim_prefix() {
        let verbatim = Path::new(r"\\?\C:\Work\demo\app.css");
        let plain = Path::new(r"C:\Work\demo\app.css");
        assert_eq!(
            normalize_virtual_key(verbatim),
            normalize_virtual_key(plain)
        );
    }
}
