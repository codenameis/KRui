//! Automatic host-shell & UI-kit design context inheritance, cursor-line component lookup,
//! and multi-component preview sheet synthesis for standalone `.krui` studio sessions.

use crate::synthetic_scan::list_declared_components;
use krui_compiler::VirtualBufferMap;
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

/// Virtual isolation selector value that renders every declared `<component>` in a sheet grid.
pub const ALL_COMPONENTS_ISOLATE_KEY: &str = "__all__";

const MAX_KIT_SEARCH_DEPTH: usize = 3;
const LINK_TAG_CAPACITY_HINT: usize = 64;
const HOST_MARKUP_SCORE_WEIGHT: usize = 200;
const HOST_KIT_SCORE_WEIGHT: usize = 100;
const HOST_PRESET_SCORE_WEIGHT: usize = 50;
const HOST_STYLESHEET_SCORE_WEIGHT: usize = 50;
const HOST_LINK_SCORE_CAP: usize = 32;
const SHEET_ITEM_CAPACITY_HINT: usize = 180;
const SHEET_WRAPPER_CAPACITY_HINT: usize = 160;
const WIN_UNC_PREFIX: &str = "//?/unc/";
const WIN_VERBATIM_PREFIX: &str = "//?/";
const HTML_COMMENT_OPEN: &str = "<!--";
const HTML_COMMENT_CLOSE: &str = "-->";
const SHEET_CONTAINER_STYLE: &str = "display: flex; flex-direction: column; gap: 16px; padding: 20px; width: 100%; background-color: var(--krui-bg, #fefbff); color: var(--krui-text, #1d1b20);";
const SHEET_ITEM_STYLE: &str = "display: flex; flex-direction: column; gap: 8px; padding: 12px; border: 1px solid var(--krui-border-subtle, #cac4d0); border-radius: 12px; background-color: var(--krui-card, #f8f1f6);";
const SHEET_LABEL_STYLE: &str =
    "font-size: 12px; font-weight: 700; color: var(--krui-text-secondary, #49454f);";

/// Inherited stylesheet/kit links and `:root` theme defaults resolved for a standalone `.krui` file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DesignContext {
    /// Ordered `(rel, href)` link declarations inherited from an enclosing host shell or kit.
    pub inherited_links: Vec<(String, String)>,
    /// Default `:root` `data-theme` attribute inferred from the file or host shell (e.g. `"material"`).
    pub default_theme: Option<String>,
    /// Path of the host shell `.krui` or `kit.krui` providing the inherited design context.
    pub host_shell_path: Option<PathBuf>,
}

impl DesignContext {
    /// Appends inherited `<link ... />` tags onto a trailing line after `source` so original
    /// lines `1..=N` keep identical byte offsets and line numbers while `<link>` CSS loads first.
    #[must_use]
    pub fn append_to_source(&self, source: &str) -> String {
        if self.inherited_links.is_empty() {
            return source.to_string();
        }
        let mut out = String::with_capacity(
            source.len() + self.inherited_links.len() * LINK_TAG_CAPACITY_HINT + 2,
        );
        out.push_str(source);
        if !source.ends_with('\n') {
            out.push('\n');
        }
        for (idx, (rel, href)) in self.inherited_links.iter().enumerate() {
            if idx > 0 {
                out.push(' ');
            }
            out.push_str("<link rel=\"");
            out.push_str(rel);
            out.push_str("\" href=\"");
            out.push_str(href);
            out.push_str("\" />");
        }
        out.push('\n');
        out
    }
}

/// Resolves inherited CSS themes, `krui-kit` declarations, and default `data-theme` for `target_path`.
#[must_use]
pub fn resolve_design_context(
    target_path: &Path,
    source: &str,
    vbufs: Option<&VirtualBufferMap>,
) -> DesignContext {
    let own_links = scan_link_tags(source);
    let own_theme = extract_static_data_theme(source);
    let has_kit = own_links.iter().any(|(r, _)| r == "krui-kit");
    let has_preset = own_links.iter().any(|(r, _)| r == "krui-preset");
    if has_kit && has_preset {
        return DesignContext {
            inherited_links: Vec::new(),
            default_theme: own_theme.or_else(|| infer_theme_from_links(&own_links)),
            host_shell_path: None,
        };
    }

    if let Some(ctx) = resolve_kit_context(target_path, &own_links, own_theme.clone()) {
        return ctx;
    }
    if let Some(ctx) = resolve_host_shell_context(target_path, &own_links, own_theme.clone(), vbufs)
    {
        return ctx;
    }
    DesignContext {
        inherited_links: Vec::new(),
        default_theme: own_theme.or_else(|| infer_theme_from_links(&own_links)),
        host_shell_path: None,
    }
}

fn resolve_kit_context(
    target_path: &Path,
    own_links: &[(String, String)],
    own_theme: Option<String>,
) -> Option<DesignContext> {
    let target_dir = target_path.parent()?;
    let kit_path = find_enclosing_kit_file(target_path, target_dir)?;
    let kit_dir = kit_path.parent()?;
    let has_preset = own_links.iter().any(|(r, _)| r == "krui-preset");
    let has_kit = own_links.iter().any(|(r, _)| r == "krui-kit");

    let mut inherited = Vec::new();
    if !has_preset {
        inherited.push((
            "krui-preset".to_string(),
            "krui://preset/unstyled".to_string(),
        ));
    }
    if !has_kit {
        if let Some(rel_kit) = relative_href(target_dir, &kit_path) {
            inherited.push(("krui-kit".to_string(), rel_kit));
        }
    }
    collect_kit_theme_stylesheets(target_dir, kit_dir, own_links, &mut inherited);
    let default_theme = own_theme.or_else(|| infer_theme_from_links(&inherited));
    Some(DesignContext {
        inherited_links: inherited,
        default_theme,
        host_shell_path: Some(kit_path),
    })
}

fn find_enclosing_kit_file(target_path: &Path, target_dir: &Path) -> Option<PathBuf> {
    for anc in target_dir.ancestors().take(MAX_KIT_SEARCH_DEPTH) {
        let candidate = anc.join("kit.krui");
        if candidate.is_file() && !paths_match_lexical(&candidate, target_path) {
            return Some(candidate);
        }
    }
    None
}

fn collect_kit_theme_stylesheets(
    target_dir: &Path,
    kit_dir: &Path,
    own_links: &[(String, String)],
    out: &mut Vec<(String, String)>,
) {
    let themes_dir = kit_dir.join("themes");
    let Ok(entries) = std::fs::read_dir(themes_dir) else {
        return;
    };
    let mut css_files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("css"))
        .collect();
    css_files.sort_by(|a, b| {
        let a_mat = a.file_name().and_then(|n| n.to_str()) == Some("material.css");
        let b_mat = b.file_name().and_then(|n| n.to_str()) == Some("material.css");
        b_mat.cmp(&a_mat).then_with(|| a.cmp(b))
    });
    for css_path in css_files {
        if let Some(href) = relative_href(target_dir, &css_path) {
            push_unique_link(out, own_links, "stylesheet", &href);
        }
    }
}

fn resolve_host_shell_context(
    target_path: &Path,
    own_links: &[(String, String)],
    own_theme: Option<String>,
    vbufs: Option<&VirtualBufferMap>,
) -> Option<DesignContext> {
    let target_dir = target_path.parent()?;
    let candidate_dirs = host_search_dirs(target_dir);
    let mut candidates = Vec::new();
    for dir in candidate_dirs {
        collect_host_krui_candidates(&dir, target_path, vbufs, &mut candidates);
    }
    let best = candidates.into_iter().max_by_key(|c| c.score)?;
    let host_dir = best.path.parent()?;
    let has_preset = own_links.iter().any(|(r, _)| r == "krui-preset");
    let has_kit = own_links.iter().any(|(r, _)| r == "krui-kit");

    let mut inherited = Vec::new();
    for (rel, href) in &best.links {
        if (rel == "krui-preset" && has_preset) || (rel == "krui-kit" && has_kit) {
            continue;
        }
        let rewritten = rewrite_href_between_dirs(host_dir, target_dir, href);
        push_unique_link(&mut inherited, own_links, rel, &rewritten);
    }
    let companion = best.path.with_extension("css");
    if companion.is_file() {
        if let Some(href) = relative_href(target_dir, &companion) {
            push_unique_link(&mut inherited, own_links, "stylesheet", &href);
        }
    }
    let default_theme = own_theme
        .or_else(|| extract_static_data_theme(&best.source))
        .or_else(|| infer_theme_from_links(&inherited))
        .or_else(|| infer_theme_from_links(own_links));
    Some(DesignContext {
        inherited_links: inherited,
        default_theme,
        host_shell_path: Some(best.path),
    })
}

fn host_search_dirs(target_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::with_capacity(2);
    let is_sub = target_dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| matches!(n, "components" | "icons" | "pages"));
    if is_sub {
        if let Some(parent) = target_dir.parent() {
            out.push(parent.to_path_buf());
        }
    }
    out.push(target_dir.to_path_buf());
    out
}

struct HostShellCandidate {
    path: PathBuf,
    source: String,
    links: Vec<(String, String)>,
    score: usize,
}

fn collect_host_krui_candidates(
    dir: &Path,
    target_path: &Path,
    vbufs: Option<&VirtualBufferMap>,
    out: &mut Vec<HostShellCandidate>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension().and_then(|e| e.to_str()) == Some("krui")
                && !paths_match_lexical(p, target_path)
        })
        .collect();
    paths.sort();
    for p in paths {
        let Some(src) = read_source_with_vbufs(&p, vbufs) else {
            continue;
        };
        let links = scan_link_tags(&src);
        if links.is_empty() {
            continue;
        }
        let has_kit = links.iter().any(|(r, _)| r == "krui-kit");
        let has_preset = links.iter().any(|(r, _)| r == "krui-preset");
        let has_stylesheet = links.iter().any(|(r, _)| r == "stylesheet");
        let has_markup = has_top_level_non_component_markup(&src);
        if !has_markup && !has_preset && !has_stylesheet {
            continue;
        }
        let score = (usize::from(has_markup) * HOST_MARKUP_SCORE_WEIGHT)
            + (usize::from(has_kit) * HOST_KIT_SCORE_WEIGHT)
            + (usize::from(has_preset) * HOST_PRESET_SCORE_WEIGHT)
            + (usize::from(has_stylesheet) * HOST_STYLESHEET_SCORE_WEIGHT)
            + links.len().min(HOST_LINK_SCORE_CAP);
        out.push(HostShellCandidate {
            path: p,
            source: src,
            links,
            score,
        });
    }
}

/// Returns the `<component name="...">` enclosing 1-based `line_1based`, if the cursor is inside one.
#[must_use]
pub fn component_at_line(source: &str, line_1based: u32) -> Option<String> {
    if line_1based == 0 {
        return None;
    }
    let ranges = scan_component_line_ranges(source);
    ranges
        .into_iter()
        .find(|r| line_1based >= r.start_line && line_1based <= r.end_line)
        .map(|r| r.name)
}

/// Returns `true` when `source` contains `<component>` definitions and no non-component root elements.
#[must_use]
pub fn has_only_component_declarations(source: &str) -> bool {
    !list_declared_components(source).is_empty() && !has_top_level_non_component_markup(source)
}

/// Appends a visual preview sheet instantiating every component in `components`.
#[must_use]
pub fn build_all_components_sheet_source(source: &str, components: &[String]) -> String {
    let slotted = find_slotted_components(source);
    let mut out = String::with_capacity(
        source.len() + components.len() * SHEET_ITEM_CAPACITY_HINT + SHEET_WRAPPER_CAPACITY_HINT,
    );
    out.push_str(source);
    if !source.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("<div class=\"krui-studio-sheet\" style=\"");
    out.push_str(SHEET_CONTAINER_STYLE);
    out.push_str("\">\n");
    for name in components {
        out.push_str("  <div class=\"krui-studio-sheet-item\" style=\"");
        out.push_str(SHEET_ITEM_STYLE);
        out.push_str("\">\n    <span style=\"");
        out.push_str(SHEET_LABEL_STYLE);
        out.push_str("\">&lt;");
        out.push_str(name);
        out.push_str(" /&gt;</span>\n    ");
        if slotted.contains(name) {
            out.push('<');
            out.push_str(name);
            out.push('>');
            out.push_str(name);
            out.push_str("</");
            out.push_str(name);
            out.push_str(">\n");
        } else {
            out.push('<');
            out.push_str(name);
            out.push_str(" />\n");
        }
        out.push_str("  </div>\n");
    }
    out.push_str("</div>\n");
    out
}

struct ComponentLineRange {
    name: String,
    start_line: u32,
    end_line: u32,
}

fn scan_component_line_ranges(source: &str) -> Vec<ComponentLineRange> {
    let mut ranges = Vec::new();
    let bytes = source.as_bytes();
    let (mut i, mut depth) = (0_usize, 0_usize);
    let mut current: Option<(String, u32)> = None;

    while i < bytes.len() {
        if let Some(next) = skip_comment_or_style(source, i) {
            i = next;
            continue;
        }
        let Some((tag_end, tag_slice)) = (bytes[i] == b'<')
            .then(|| read_tag_slice(source, i))
            .flatten()
        else {
            i += source[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        };
        let lower = tag_name_lower(tag_slice);
        let self_closing = tag_slice.trim_end().ends_with("/>");
        let is_closing = lower.starts_with('/');
        if depth == 0 && lower == "component" && !self_closing {
            if let Some(name) = extract_quoted_attr(tag_slice, "name") {
                current = Some((name, line_at_offset(source, i)));
            }
            depth = 1;
        } else if !self_closing && !is_closing && !is_void_tag(&lower) {
            depth += 1;
        } else if is_closing {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                push_closed_component(source, tag_end, &mut current, &mut ranges);
            }
        }
        i = tag_end;
    }
    push_closed_component(
        source,
        source.len().saturating_add(1),
        &mut current,
        &mut ranges,
    );
    ranges
}

fn push_closed_component(
    source: &str,
    tag_end: usize,
    current: &mut Option<(String, u32)>,
    ranges: &mut Vec<ComponentLineRange>,
) {
    let Some((name, start_line)) = current.take() else {
        return;
    };
    let end_line = line_at_offset(source, tag_end.saturating_sub(1));
    ranges.push(ComponentLineRange {
        name,
        start_line,
        end_line,
    });
}

fn find_slotted_components(source: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let ranges = scan_component_line_ranges(source);
    let lines: Vec<&str> = source.lines().collect();
    for r in ranges {
        let lo = (r.start_line as usize).saturating_sub(1);
        let hi = (r.end_line as usize).min(lines.len());
        let has_default_slot = lines[lo..hi]
            .iter()
            .any(|l| l.contains("<slot/>") || l.contains("<slot />") || l.contains("<slot>"));
        if has_default_slot {
            out.insert(r.name);
        }
    }
    out
}

fn has_top_level_non_component_markup(source: &str) -> bool {
    let bytes = source.as_bytes();
    let (mut i, mut depth) = (0_usize, 0_usize);
    while i < bytes.len() {
        if let Some(next) = skip_comment_or_style(source, i) {
            i = next;
            continue;
        }
        if bytes[i] == b'<' {
            if let Some((tag_end, tag_slice)) = read_tag_slice(source, i) {
                let lower = tag_name_lower(tag_slice);
                let self_closing = tag_slice.trim_end().ends_with("/>");
                let is_closing = lower.starts_with('/');
                if depth == 0
                    && !is_closing
                    && !matches!(lower.as_str(), "component" | "style" | "link")
                {
                    return true;
                }
                if !self_closing && !is_closing && !is_void_tag(&lower) {
                    depth += 1;
                } else if is_closing {
                    depth = depth.saturating_sub(1);
                }
                i = tag_end;
                continue;
            }
        }
        i += source[i..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn scan_link_tags(source: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = source.as_bytes();
    let mut i = 0_usize;
    while i < bytes.len() {
        if let Some(next) = skip_comment_or_style(source, i) {
            i = next;
            continue;
        }
        if bytes[i] == b'<' {
            if let Some((tag_end, tag_slice)) = read_tag_slice(source, i) {
                if tag_name_lower(tag_slice) == "link" {
                    if let Some(href) = extract_quoted_attr(tag_slice, "href") {
                        let rel = extract_quoted_attr(tag_slice, "rel")
                            .unwrap_or_else(|| "stylesheet".to_string())
                            .to_ascii_lowercase();
                        out.push((rel, href));
                    }
                }
                i = tag_end;
                continue;
            }
        }
        i += source[i..].chars().next().map_or(1, char::len_utf8);
    }
    out
}

fn extract_static_data_theme(source: &str) -> Option<String> {
    let bytes = source.as_bytes();
    let mut i = 0_usize;
    while i < bytes.len() {
        if let Some(next) = skip_comment_or_style(source, i) {
            i = next;
            continue;
        }
        if bytes[i] == b'<' {
            if let Some((tag_end, tag_slice)) = read_tag_slice(source, i) {
                if let Some(theme) = extract_quoted_attr(tag_slice, "data-theme") {
                    if !theme.trim().is_empty() {
                        return Some(theme.trim().to_string());
                    }
                }
                i = tag_end;
                continue;
            }
        }
        i += source[i..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

fn infer_theme_from_links(links: &[(String, String)]) -> Option<String> {
    for (rel, href) in links {
        if rel != "stylesheet" {
            continue;
        }
        let norm = href.to_ascii_lowercase();
        if norm.ends_with("/material.css") || norm == "material.css" {
            return Some("material".to_string());
        }
        if norm.ends_with("/tailwind.css") || norm == "tailwind.css" {
            return Some("tailwind".to_string());
        }
        if norm.ends_with("/micl.css") || norm == "micl.css" {
            return Some("micl".to_string());
        }
    }
    None
}

fn rewrite_href_between_dirs(from_dir: &Path, to_dir: &Path, href: &str) -> String {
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

fn relative_href(from_dir: &Path, to_file: &Path) -> Option<String> {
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

fn lexical_normalize_path(path: &Path) -> PathBuf {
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

fn paths_match_lexical(a: &Path, b: &Path) -> bool {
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

fn push_unique_link(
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

fn read_source_with_vbufs(path: &Path, vbufs: Option<&VirtualBufferMap>) -> Option<String> {
    if let Some(map) = vbufs {
        for (k, v) in map {
            if paths_match_lexical(k, path) {
                return Some(v.clone());
            }
        }
    }
    std::fs::read_to_string(path).ok()
}

fn line_at_offset(source: &str, byte_offset: usize) -> u32 {
    let clamped = byte_offset.min(source.len());
    source.as_bytes()[..clamped]
        .iter()
        .filter(|&&b| b == b'\n')
        .count() as u32
        + 1
}

fn skip_comment_or_style(source: &str, idx: usize) -> Option<usize> {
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

fn is_void_tag(tag_lower: &str) -> bool {
    matches!(tag_lower, "link" | "img" | "input" | "br" | "hr" | "meta")
}
