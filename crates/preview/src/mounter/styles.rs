//! Stylesheet discovery, 5-stage theme detection, cascade assembly, standalone stage CSS,
//! markup hashing, and static HTML5 tag table helpers for `mounter`.

use crate::panel_wire::PreviewDiagnostic;
use crate::workspace_index::{
    VirtualBufferMap, discover_shell_css_paths, extract_include_str_css_paths,
    find_enclosing_crate_root, normalize_path_key, parse_sibling_rs_meta, read_with_virtual,
};
use krui_core::ViewTree;
use krui_css_engine::css_scope::scope_component_css;
use krui_htmlx_parser::{ElementIr, TemplateNode};
use krui_ui_types::NodeId;
use krui_widgets::themes::BuiltInTheme;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

const FULL_PAGE_SHELL_CLASSES: &[&str] = &[
    "krui-shell",
    "ui-stage-backdrop",
    "m3e-page",
    "tw-page",
    "lg-stage-bg",
];

const PREVIEW_STAGE_BASE_CSS: &str = r#"
.krui-preview-stage {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 16px;
  width: 100%;
  min-height: 100%;
  padding: 32px;
  box-sizing: border-box;
  font-family: "Roboto", "Inter", "Segoe UI", "Noto Sans KR", "Malgun Gothic", sans-serif;
}
.krui-preview-stage-m3 {
  background-color: var(--surface, #fdf8fd);
  color: var(--on-surface, #1d1b20);
}
.krui-preview-stage-tw {
  background-color: var(--tw-bg, #fafafa);
  color: var(--tw-ink, #09090b);
}
.krui-preview-stage-none {
  background-color: #ffffff;
  color: #111827;
}
.krui-preview-stage-none.krui-theme-dark {
  background-color: #0f172a;
  color: #f8fafc;
}
.krui-preview-stage-lg-inner {
  position: relative;
  z-index: 1;
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 16px;
  width: 100%;
  min-height: 100%;
  padding: 32px;
  box-sizing: border-box;
}
.krui-preview-slot-placeholder {
  display: inline-flex;
  align-items: center;
  padding: 4px 10px;
  border-radius: 6px;
  border: 1px dashed rgba(128, 128, 128, 0.5);
  color: rgba(128, 128, 128, 0.85);
  font-size: 11px;
}
.krui-preview-stage-fit {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  width: 100%;
  min-height: 100%;
  padding: 32px;
  box-sizing: border-box;
}
.krui-preview-stage-fit > * {
  flex-shrink: 0;
}
.krui-wb-split {
  display: flex;
  flex-direction: row;
  width: 100%;
  min-height: 100%;
}
.krui-wb-split > .krui-wb-matrix {
  flex: 1 1 0;
  min-width: 0;
  width: auto;
}
.krui-wb-matrix {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-start;
  align-content: flex-start;
  gap: 12px;
  width: 100%;
  padding: 20px;
  box-sizing: border-box;
}
.krui-wb-cell {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 6px;
  padding: 10px 12px;
  border-radius: 8px;
  border: 1px solid rgba(128, 128, 128, 0.25);
}
.krui-wb-cell-label {
  font-size: 11px;
  color: #475569;
}
.krui-theme-dark .krui-wb-cell-label {
  color: #cbd5e1;
}
.krui-wb-context-card {
  display: flex;
  flex-direction: column;
  gap: 12px;
  width: 360px;
  padding: 20px;
  border-radius: 12px;
  border: 1px solid rgba(128, 128, 128, 0.25);
}
.krui-wb-context-form {
  display: flex;
  flex-direction: column;
  gap: 14px;
  width: 420px;
  padding: 20px;
  border-radius: 10px;
  border: 1px solid rgba(128, 128, 128, 0.25);
}
.krui-wb-context-toolbar {
  display: flex;
  flex-direction: row;
  align-items: center;
  gap: 12px;
  width: 640px;
  padding: 10px 16px;
  border-radius: 10px;
  border: 1px solid rgba(128, 128, 128, 0.25);
}
.krui-wb-heading {
  font-size: 14px;
  font-weight: 600;
}
.krui-wb-caption {
  font-size: 12px;
  opacity: 0.72;
}
"#;

/// Theme hint and user CSS files discovered by scanning enclosing crate entrypoints.
#[derive(Clone, Debug, Default)]
pub(crate) struct CrateStyleDiscovery {
    pub detected_theme: Option<BuiltInTheme>,
    pub user_css_paths: Vec<PathBuf>,
    pub scanned_rs_paths: Vec<PathBuf>,
}

/// Inputs for canonical cascade assembly (shared by initial mount and CSS-only hot-patch).
pub(crate) struct StyleCollectCtx<'a> {
    pub target_htmlx: &'a Path,
    pub vbufs: &'a VirtualBufferMap,
    pub resolved_theme: Option<BuiltInTheme>,
    pub user_css_paths: &'a [PathBuf],
    pub extra_stylesheets: &'a [PathBuf],
    pub standalone_stage: bool,
    pub mounted_components: &'a [(PathBuf, String)],
    pub tracked_files: &'a [PathBuf],
}

/// Output of CSS-only hot-patch collection including the refreshed tracked file set.
pub(crate) struct PatchedStylesheets {
    pub style_hash: u64,
    pub sheets: Vec<String>,
    pub next_tracked_files: Vec<PathBuf>,
}

/// Scans enclosing crate entrypoints (`lib.rs`, `main.rs`, `app.rs`, `theme.rs`, `themes.rs`)
/// and the sibling `.rs` file for `StylesheetSlot` theme hints and `include_str!("...css")` files.
pub(crate) fn discover_crate_styles(
    target_htmlx: &Path,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
) -> CrateStyleDiscovery {
    let mut disc = CrateStyleDiscovery::default();
    let mut seen_css = HashSet::new();
    let mut candidates = Vec::new();
    let sibling_rs = target_htmlx.with_extension("rs");
    if sibling_rs.is_file() || vbufs.contains_key(&normalize_path_key(&sibling_rs)) {
        candidates.push(sibling_rs);
    }
    if let Some(dir) = target_htmlx.parent()
        && let Some(crate_root) = find_enclosing_crate_root(dir, workspace_root)
    {
        for rel in [
            "src/lib.rs",
            "src/main.rs",
            "src/app.rs",
            "src/theme.rs",
            "src/themes.rs",
        ] {
            let p = crate_root.join(rel);
            if p.is_file() || vbufs.contains_key(&normalize_path_key(&p)) {
                candidates.push(p);
            }
        }
    }
    let mut seen_rs = HashSet::new();
    for rs_path in candidates {
        if !seen_rs.insert(normalize_path_key(&rs_path)) {
            continue;
        }
        let Ok(src) = read_with_virtual(&rs_path, vbufs) else {
            continue;
        };
        disc.scanned_rs_paths.push(rs_path.clone());
        if disc.detected_theme.is_none() {
            disc.detected_theme = parse_sibling_rs_meta(&src).detected_theme;
        }
        for css_p in extract_include_str_css_paths(&rs_path, &src, vbufs) {
            if seen_css.insert(normalize_path_key(&css_p)) {
                disc.user_css_paths.push(css_p);
            }
        }
    }
    disc
}

/// 5-stage deterministic theme auto-detection:
/// 1) sibling `.rs` slot, 2) `crates/widgets/src/*` path, 3) markup prefixes,
/// 4) enclosing crate entrypoints, 5) mounted child component hints, plus `ui-*` fallback.
pub(crate) fn resolve_auto_theme(
    target_htmlx: &Path,
    root: &ElementIr,
    rs_detected: Option<BuiltInTheme>,
    crate_detected: Option<BuiltInTheme>,
    child_detected: Option<BuiltInTheme>,
) -> Option<BuiltInTheme> {
    if rs_detected.is_some() {
        return rs_detected;
    }
    let norm = normalize_path_key(target_htmlx);
    if norm.contains("/crates/widgets/src/material3/") {
        return Some(BuiltInTheme::Material3Expressive);
    }
    if norm.contains("/crates/widgets/src/tailwind/") {
        return Some(BuiltInTheme::TailwindCss);
    }
    if norm.contains("/crates/widgets/src/liquid_glass/") {
        return Some(BuiltInTheme::LiquidGlass);
    }
    if norm.contains("/crates/widgets/src/standard/") {
        return Some(BuiltInTheme::Material3Expressive);
    }
    let mut saw_ui = false;
    if let Some(prefixed) = detect_theme_from_element(root, 0, &mut saw_ui) {
        return Some(prefixed);
    }
    if crate_detected.is_some() {
        return crate_detected;
    }
    if child_detected.is_some() {
        return child_detected;
    }
    saw_ui.then_some(BuiltInTheme::Material3Expressive)
}

fn detect_theme_from_element(
    el: &ElementIr,
    depth: usize,
    saw_ui: &mut bool,
) -> Option<BuiltInTheme> {
    for cls in &el.attrs.static_classes {
        if cls.starts_with("m3e-") {
            return Some(BuiltInTheme::Material3Expressive);
        }
        if cls.starts_with("tw-") {
            return Some(BuiltInTheme::TailwindCss);
        }
        if cls.starts_with("lg-") {
            return Some(BuiltInTheme::LiquidGlass);
        }
        if cls.starts_with("ui-") {
            *saw_ui = true;
        }
    }
    if depth >= 4 {
        return None;
    }
    for child in &el.children {
        match child {
            TemplateNode::Element(sub) => {
                if let Some(t) = detect_theme_from_element(sub, depth + 1, saw_ui) {
                    return Some(t);
                }
            }
            TemplateNode::Component(comp) => {
                if comp.kebab_tag.starts_with("m3-") {
                    return Some(BuiltInTheme::Material3Expressive);
                }
                if comp.kebab_tag.starts_with("tw-") {
                    return Some(BuiltInTheme::TailwindCss);
                }
                if comp.kebab_tag.starts_with("lg-") {
                    return Some(BuiltInTheme::LiquidGlass);
                }
                if comp.kebab_tag.starts_with("ui-") {
                    *saw_ui = true;
                }
            }
            TemplateNode::If {
                then_children,
                else_children,
                ..
            } => {
                for branch in [then_children, else_children] {
                    for sub in branch {
                        if let TemplateNode::Element(e) = sub
                            && let Some(t) = detect_theme_from_element(e, depth + 1, saw_ui)
                        {
                            return Some(t);
                        }
                    }
                }
            }
            TemplateNode::Each { children, .. } => {
                for sub in children {
                    if let TemplateNode::Element(e) = sub
                        && let Some(t) = detect_theme_from_element(e, depth + 1, saw_ui)
                    {
                        return Some(t);
                    }
                }
            }
            TemplateNode::Text(..) | TemplateNode::Slot { .. } => {}
        }
    }
    None
}

/// Returns `true` when `root` is a standalone control/widget lacking a full-page shell class.
pub(crate) fn needs_standalone_stage(root: &ElementIr) -> bool {
    !root
        .attrs
        .static_classes
        .iter()
        .any(|c| FULL_PAGE_SHELL_CLASSES.contains(&c.as_str()))
}

pub(super) fn build_stage_wrapper(
    tree: &mut ViewTree,
    standalone_stage: bool,
    prelim_resolved: Option<BuiltInTheme>,
) -> (Option<NodeId>, Option<NodeId>) {
    if !standalone_stage {
        return (None, None);
    }
    let stage_id = tree.create_html_element(None, "div");
    if prelim_resolved == Some(BuiltInTheme::LiquidGlass) {
        let orb1 = tree.create_html_element(Some(stage_id), "div");
        tree.set_element_classes(orb1, &["lg-orb", "lg-orb-1"]);
        let orb2 = tree.create_html_element(Some(stage_id), "div");
        tree.set_element_classes(orb2, &["lg-orb", "lg-orb-2"]);
        let inner_id = tree.create_html_element(Some(stage_id), "div");
        tree.set_element_classes(inner_id, &["krui-preview-stage-lg-inner"]);
        (Some(stage_id), Some(inner_id))
    } else {
        (Some(stage_id), Some(stage_id))
    }
}

pub(super) fn finalize_stage_root(
    tree: &mut ViewTree,
    stage_wrapper: Option<NodeId>,
    root_node_id: NodeId,
    resolved_theme: Option<BuiltInTheme>,
    dark_mode: bool,
) -> Option<NodeId> {
    if let Some(stage_id) = stage_wrapper {
        let classes = preview_stage_classes(resolved_theme, dark_mode);
        tree.set_element_classes(stage_id, &classes);
        return Some(stage_id);
    }
    if dark_mode {
        let mut classes = tree
            .inspect_node(root_node_id)
            .map_or_else(Vec::new, |s| s.classes);
        if !classes.iter().any(|c| c == "krui-theme-dark") {
            classes.push("krui-theme-dark".to_string());
            let refs: Vec<&str> = classes.iter().map(String::as_str).collect();
            tree.set_element_classes(root_node_id, &refs);
        }
    }
    Some(root_node_id)
}

/// Returns the CSS class list applied to the synthetic standalone preview stage wrapper.
pub(crate) fn preview_stage_classes(
    resolved_theme: Option<BuiltInTheme>,
    dark_mode: bool,
) -> Vec<&'static str> {
    let mut classes = match resolved_theme {
        Some(BuiltInTheme::LiquidGlass) => vec!["lg-stage-bg"],
        Some(BuiltInTheme::TailwindCss) => vec!["krui-preview-stage", "krui-preview-stage-tw"],
        Some(BuiltInTheme::Material3Expressive) => {
            vec!["krui-preview-stage", "krui-preview-stage-m3"]
        }
        None => vec!["krui-preview-stage", "krui-preview-stage-none"],
    };
    if dark_mode {
        classes.push("krui-theme-dark");
    }
    classes
}

pub(crate) fn preview_stage_classes_fit(
    resolved_theme: Option<BuiltInTheme>,
    dark_mode: bool,
) -> Vec<&'static str> {
    let mut classes = preview_stage_classes(resolved_theme, dark_mode);
    classes.push("krui-preview-stage-fit");
    classes
}

/// Assembles final author stylesheets in canonical cascade order:
/// theme CSS -> crate user CSS -> explicit `--css` -> shell CSS -> stage CSS -> DFS-ordered scoped component CSS.
pub(super) fn finalize_stylesheets(
    ctx: &StyleCollectCtx<'_>,
    tracked_files: &mut BTreeSet<PathBuf>,
) -> Result<(u64, Vec<String>), PreviewDiagnostic> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut sheets = Vec::new();
    if let Some(theme) = ctx.resolved_theme {
        theme.slug().hash(&mut hasher);
        let css = theme.css();
        css.hash(&mut hasher);
        sheets.push(css.to_string());
    }
    for user_css in ctx.user_css_paths {
        tracked_files.insert(user_css.clone());
        let raw = read_css_or_diag(user_css, ctx.vbufs)?;
        raw.hash(&mut hasher);
        sheets.push(raw);
    }
    for extra_css in ctx.extra_stylesheets {
        tracked_files.insert(extra_css.clone());
        let raw = read_css_or_diag(extra_css, ctx.vbufs)?;
        raw.hash(&mut hasher);
        sheets.push(raw);
    }
    let shell_paths = discover_shell_css_paths(ctx.target_htmlx);
    let shell_keys: HashSet<String> = shell_paths.iter().map(|p| normalize_path_key(p)).collect();
    for shell_css in &shell_paths {
        tracked_files.insert(shell_css.clone());
        let raw = read_css_or_diag(shell_css, ctx.vbufs)?;
        let scoped =
            scope_component_css(&raw, "main-page").map_err(|message| PreviewDiagnostic {
                file: shell_css.to_string_lossy().to_string(),
                line: 1,
                column: 1,
                message,
            })?;
        scoped.hash(&mut hasher);
        sheets.push(scoped);
    }
    if ctx.standalone_stage {
        PREVIEW_STAGE_BASE_CSS.hash(&mut hasher);
        sheets.push(PREVIEW_STAGE_BASE_CSS.to_string());
    }
    let unscoped_keys: HashSet<String> = ctx
        .user_css_paths
        .iter()
        .chain(ctx.extra_stylesheets.iter())
        .map(|p| normalize_path_key(p))
        .collect();
    for (htmlx_path, scope_tag) in ctx.mounted_components {
        let sibling_css = htmlx_path.with_extension("css");
        let key = normalize_path_key(&sibling_css);
        if shell_keys.contains(&key)
            || unscoped_keys.contains(&key)
            || !(sibling_css.is_file() || ctx.vbufs.contains_key(&key))
        {
            continue;
        }
        tracked_files.insert(sibling_css.clone());
        let raw = read_css_or_diag(&sibling_css, ctx.vbufs)?;
        let scoped = scope_component_css(&raw, scope_tag).map_err(|message| PreviewDiagnostic {
            file: sibling_css.to_string_lossy().to_string(),
            line: 1,
            column: 1,
            message,
        })?;
        scoped.hash(&mut hasher);
        sheets.push(scoped);
    }
    Ok((hasher.finish(), sheets))
}

/// Fast-path stylesheet-only collector used when `.htmlx` markup hash is unchanged.
/// Preserves DFS mount order, discovers newly created sibling `.css` files, and drops deleted ones.
pub(crate) fn collect_stylesheets_only(
    ctx: &StyleCollectCtx<'_>,
) -> Result<PatchedStylesheets, PreviewDiagnostic> {
    let mut next_tracked: BTreeSet<PathBuf> = ctx
        .tracked_files
        .iter()
        .filter(|p| {
            !p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("css"))
        })
        .cloned()
        .collect();
    let (style_hash, sheets) = finalize_stylesheets(ctx, &mut next_tracked)?;
    Ok(PatchedStylesheets {
        style_hash,
        sheets,
        next_tracked_files: next_tracked.into_iter().collect(),
    })
}

fn read_css_or_diag(path: &Path, vbufs: &VirtualBufferMap) -> Result<String, PreviewDiagnostic> {
    read_with_virtual(path, vbufs).map_err(|message| PreviewDiagnostic {
        file: path.to_string_lossy().to_string(),
        line: 1,
        column: 1,
        message,
    })
}

pub(super) fn record_markup_hash(sources: &mut BTreeMap<String, u64>, path: &Path, src: &str) {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    sources.insert(normalize_path_key(path), h.finish());
}

pub(super) fn finalize_markup_hash(sources: &BTreeMap<String, u64>) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for (k, v) in sources {
        k.hash(&mut h);
        v.hash(&mut h);
    }
    h.finish()
}

pub(super) fn static_html_tag(tag: &str) -> &'static str {
    match tag {
        "a" => "a",
        "article" => "article",
        "aside" => "aside",
        "b" => "b",
        "br" => "br",
        "button" => "button",
        "canvas" => "canvas",
        "code" => "code",
        "dd" => "dd",
        "dialog" => "dialog",
        "div" => "div",
        "dl" => "dl",
        "dt" => "dt",
        "em" => "em",
        "fieldset" => "fieldset",
        "footer" => "footer",
        "form" => "form",
        "h1" => "h1",
        "h2" => "h2",
        "h3" => "h3",
        "h4" => "h4",
        "h5" => "h5",
        "h6" => "h6",
        "header" => "header",
        "hr" => "hr",
        "i" => "i",
        "img" => "img",
        "input" => "input",
        "label" => "label",
        "legend" => "legend",
        "li" => "li",
        "main" => "main",
        "nav" => "nav",
        "ol" => "ol",
        "option" => "option",
        "output" => "output",
        "p" => "p",
        "pre" => "pre",
        "progress" => "progress",
        "section" => "section",
        "select" => "select",
        "small" => "small",
        "span" => "span",
        "strong" => "strong",
        "summary" => "summary",
        "svg" => "svg",
        "table" => "table",
        "tbody" => "tbody",
        "td" => "td",
        "textarea" => "textarea",
        "tfoot" => "tfoot",
        "th" => "th",
        "thead" => "thead",
        "tr" => "tr",
        "ul" => "ul",
        _ => "div",
    }
}
