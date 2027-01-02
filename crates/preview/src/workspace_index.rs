//! Workspace `.htmlx` / `.css` / `.rs` discovery, virtual buffer overlay, and sibling Rust metadata scan.

use krui_controls::themes::BuiltInTheme;
use krui_htmlx_parser::{kebab_to_pascal, kebab_to_snake, pascal_to_kebab};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

/// Normalized unsaved editor buffer map (`normalize_path_key(path) -> UTF-8 contents`).
pub type VirtualBufferMap = HashMap<String, String>;

/// Default scalar value extracted from sibling `<stem>.rs` `Default` implementations.
#[derive(Clone, Debug, PartialEq)]
pub enum SeedLiteral {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
}

/// Derive macro role detected on a component's sibling `.rs` struct.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComponentKindMeta {
    Widget,
    View,
}

/// Extended symbol metadata used by IDE diagnostics, completions, hover, and definitions.
#[derive(Clone, Debug, Default)]
pub struct SiblingSymbolMeta {
    pub component_kind: Option<ComponentKindMeta>,
    pub emit_fields: BTreeMap<String, String>,
    pub node_ref_fields: BTreeSet<String>,
    pub non_expr_fields: BTreeSet<String>,
    pub field_lines: BTreeMap<String, u32>,
    pub action_lines: BTreeMap<String, u32>,
    pub action_params: BTreeMap<String, Option<String>>,
    pub local_struct_fields: BTreeMap<String, Vec<(String, String)>>,
}

/// Lightweight metadata extracted from a component's sibling `.rs` file without running `rustc`.
#[derive(Clone, Debug, Default)]
pub struct SiblingRsMeta {
    pub struct_name: Option<String>,
    pub scope_tag: Option<String>,
    pub field_types: BTreeMap<String, String>,
    pub prop_fields: Vec<String>,
    pub scalar_defaults: BTreeMap<String, SeedLiteral>,
    pub detected_theme: Option<BuiltInTheme>,
    pub actions: Vec<String>,
    pub use_imports: BTreeMap<String, String>,
    pub symbols: SiblingSymbolMeta,
}

/// Resolved files backing one `.htmlx` component or page template.
#[derive(Clone, Debug)]
pub struct ComponentFiles {
    pub htmlx_path: PathBuf,
    pub rs_path: Option<PathBuf>,
    pub scope_tag: String,
}

/// Normalizes a filesystem path for cross-platform case-insensitive Windows key comparison.
#[must_use]
pub fn normalize_path_key(raw: &Path) -> String {
    let mut s = raw.to_string_lossy().replace('\\', "/");
    if let Some(stripped) = s.strip_prefix("//?/UNC/") {
        s = format!("//{stripped}");
    } else if let Some(stripped) = s.strip_prefix("//?/") {
        s = stripped.to_string();
    }
    if cfg!(windows) || (s.len() >= 2 && s.as_bytes().get(1) == Some(&b':')) {
        s.make_ascii_lowercase();
    }
    collapse_dot_segments(&s)
}

fn collapse_dot_segments(s: &str) -> String {
    let (prefix, rest) = if let Some(after) = s.strip_prefix("//") {
        ("//", after)
    } else if s.as_bytes().get(1) == Some(&b':')
        && s.as_bytes().get(2) == Some(&b'/')
        && let (Some(p), Some(r)) = (s.get(..3), s.get(3..))
    {
        (p, r)
    } else if let Some(after) = s.strip_prefix('/') {
        ("/", after)
    } else {
        ("", s)
    };
    let mut parts: Vec<&str> = Vec::new();
    for seg in rest.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else if prefix.is_empty() {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    format!("{prefix}{}", parts.join("/"))
}

/// Reads UTF-8 text preferring unsaved IDE buffer contents when present.
pub fn read_with_virtual(path: &Path, vbufs: &VirtualBufferMap) -> Result<String, String> {
    let key = normalize_path_key(path);
    if let Some(text) = vbufs.get(&key) {
        return Ok(text.clone());
    }
    fs::read_to_string(path).map_err(|err| format!("failed to read `{}`: {err}", path.display()))
}

/// Finds the enclosing Cargo workspace root (falling back to the file's parent directory).
#[must_use]
pub fn find_workspace_root(file_path: &Path) -> PathBuf {
    let start = if file_path.is_file() {
        file_path.parent().unwrap_or(file_path)
    } else {
        file_path
    };
    for anc in start.ancestors().take(12) {
        if anc.join("crates/controls/Cargo.toml").is_file() && anc.join("Cargo.toml").is_file() {
            return anc.to_path_buf();
        }
    }
    for anc in start.ancestors().take(12) {
        if anc.join("Cargo.toml").is_file() {
            return anc.to_path_buf();
        }
    }
    start.to_path_buf()
}

/// Returns sibling `.htmlx`, `.rs`, and canonical `scope_tag` for `htmlx_path`.
#[must_use]
pub fn resolve_component_files(htmlx_path: &Path, vbufs: &VirtualBufferMap) -> ComponentFiles {
    let stem = htmlx_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("component");
    let dir = htmlx_path.parent().unwrap_or_else(|| Path::new("."));
    let rs_candidate = dir.join(format!("{stem}.rs"));
    let rs_path = (rs_candidate.is_file()
        || vbufs.contains_key(&normalize_path_key(&rs_candidate)))
    .then_some(rs_candidate);
    let scope_tag = rs_path
        .as_deref()
        .and_then(|p| read_with_virtual(p, vbufs).ok())
        .and_then(|src| parse_sibling_rs_meta(&src).scope_tag)
        .unwrap_or_else(|| stem.replace('_', "-"));
    ComponentFiles {
        htmlx_path: htmlx_path.to_path_buf(),
        rs_path,
        scope_tag,
    }
}

/// Resolves a custom `<kebab-tag>` reference from `parent_file` to its sibling component files.
#[must_use]
pub fn resolve_component_template(
    parent_file: &Path,
    kebab_tag: &str,
    workspace_root: &Path,
    parent_meta: &SiblingRsMeta,
    vbufs: &VirtualBufferMap,
) -> Option<ComponentFiles> {
    let pascal = kebab_to_pascal(kebab_tag);
    let snake = kebab_to_snake(kebab_tag);
    let parent_dir = parent_file.parent().unwrap_or_else(|| Path::new("."));

    // 1. Resolve via parent `.rs` `use` import paths.
    if let Some(import_path) = parent_meta.use_imports.get(&pascal)
        && let Some(hit) = resolve_from_use_path(import_path, parent_dir, workspace_root, vbufs)
    {
        return Some(hit);
    }

    // 2. Same directory and common sibling subdirs (`components`, `pages`, `widgets`).
    let mut local_candidates = Vec::with_capacity(8);
    local_candidates.push(parent_dir.join(format!("{snake}.htmlx")));
    for sub in ["components", "pages", "widgets", "ui"] {
        local_candidates.push(parent_dir.join(sub).join(format!("{snake}.htmlx")));
    }
    if let Some(gp) = parent_dir.parent() {
        local_candidates.push(gp.join(format!("{snake}.htmlx")));
        local_candidates.push(gp.join("components").join(format!("{snake}.htmlx")));
        local_candidates.push(gp.join("pages").join(format!("{snake}.htmlx")));
    }
    for cand in local_candidates {
        if path_exists_or_virtual(&cand, vbufs) {
            return Some(resolve_component_files(&cand, vbufs));
        }
    }

    // 3. Built-in `krui-controls` library (handling `ui-`, `m3-`, `tw-`, `lg-` prefixes).
    let controls_root = workspace_root.join("crates/controls/src");
    let stripped = strip_control_prefix(&snake);
    for group in ["standard", "material3", "tailwind", "liquid_glass"] {
        for stem in [stripped, snake.as_str()] {
            let cand = controls_root.join(group).join(format!("{stem}.htmlx"));
            if path_exists_or_virtual(&cand, vbufs) {
                return Some(resolve_component_files(&cand, vbufs));
            }
        }
    }
    None
}

/// Discovers optional ancestor shell CSS (such as `main_page.css` beside `common_page.htmlx`)
/// so isolated page previews inherit outer shell tokens cleanly.
#[must_use]
pub fn discover_shell_css_paths(target_htmlx: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Some(dir) = target_htmlx.parent() else {
        return out;
    };
    let stem = target_htmlx
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if !stem.eq_ignore_ascii_case("main_page") {
        let main_css = dir.join("main_page.css");
        if main_css.is_file() {
            out.push(main_css);
        }
    }
    out
}

/// Parses a sibling `.rs` file for component struct metadata, default field values, theme slots,
/// action method names, and child component `use` imports.
#[must_use]
pub fn parse_sibling_rs_meta(src: &str) -> SiblingRsMeta {
    let mut meta = SiblingRsMeta::default();
    let struct_bodies = extract_struct_bodies(src);
    let default_bodies = extract_default_impl_bodies(src);
    let mut struct_defaults: HashMap<String, BTreeMap<String, SeedLiteral>> = HashMap::new();
    for (name, body) in &default_bodies {
        struct_defaults.insert(name.clone(), parse_self_field_literals(body));
    }

    parse_use_imports(src, &mut meta.use_imports);
    if let Some((comp_name, body, body_start_line, kind)) =
        find_component_struct(src, &struct_bodies)
    {
        meta.struct_name = Some(comp_name.clone());
        meta.scope_tag = Some(pascal_to_kebab(comp_name));
        meta.symbols.component_kind = kind;
        parse_component_fields(
            comp_name,
            body,
            body_start_line,
            &struct_bodies,
            &struct_defaults,
            &mut meta,
        );
        parse_component_actions(src, comp_name, &mut meta);
        for (sname, sbody, _) in &struct_bodies {
            if sname == comp_name {
                continue;
            }
            let fields: Vec<(String, String)> = sbody
                .lines()
                .filter_map(parse_struct_field_line)
                .map(|(f, t)| (f.to_string(), t.to_string()))
                .collect();
            if !fields.is_empty() {
                meta.symbols
                    .local_struct_fields
                    .insert(sname.clone(), fields);
            }
        }
    }
    if meta.detected_theme.is_none() {
        meta.detected_theme = detect_theme_hint(src);
    }
    meta
}

fn path_exists_or_virtual(path: &Path, vbufs: &VirtualBufferMap) -> bool {
    path.is_file() || vbufs.contains_key(&normalize_path_key(path))
}

fn strip_control_prefix(snake: &str) -> &str {
    for prefix in ["ui_", "m3_", "tw_", "lg_"] {
        if let Some(rest) = snake.strip_prefix(prefix) {
            return rest;
        }
    }
    snake
}

fn resolve_from_use_path(
    import_path: &str,
    parent_dir: &Path,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
) -> Option<ComponentFiles> {
    let segs: Vec<&str> = import_path.split("::").map(str::trim).collect();
    if segs.len() < 2 {
        return None;
    }
    let last_mod = segs.get(segs.len() - 2)?;
    if let Some(pos) = segs.iter().position(|s| *s == "controls")
        && let Some(group) = segs.get(pos + 1)
    {
        let struct_name = segs.last().copied().unwrap_or("");
        let kebab_snake = pascal_to_kebab(struct_name).replace('-', "_");
        let stripped = strip_control_prefix(&kebab_snake);
        let mod_cand = workspace_root
            .join("crates/controls/src")
            .join(group)
            .join(format!("{last_mod}.htmlx"));
        if path_exists_or_virtual(&mod_cand, vbufs) {
            return Some(resolve_component_files(&mod_cand, vbufs));
        }
        let stem_cand = workspace_root
            .join("crates/controls/src")
            .join(group)
            .join(format!("{stripped}.htmlx"));
        if path_exists_or_virtual(&stem_cand, vbufs) {
            return Some(resolve_component_files(&stem_cand, vbufs));
        }
    }
    if segs.first() == Some(&"crate") {
        let crate_root = find_enclosing_crate_root(parent_dir, workspace_root)?;
        let mut rel = crate_root.join("src");
        for seg in segs.iter().skip(1).take(segs.len().saturating_sub(2)) {
            rel.push(seg);
        }
        rel.set_extension("htmlx");
        if path_exists_or_virtual(&rel, vbufs) {
            return Some(resolve_component_files(&rel, vbufs));
        }
    }
    None
}

pub(crate) fn find_enclosing_crate_root(dir: &Path, workspace_root: &Path) -> Option<PathBuf> {
    for anc in dir.ancestors() {
        if anc.join("Cargo.toml").is_file() {
            return Some(anc.to_path_buf());
        }
        if anc == workspace_root {
            break;
        }
    }
    None
}

fn parse_use_imports(src: &str, out: &mut BTreeMap<String, String>) {
    let mut stmt = String::new();
    let mut in_use = false;
    for line in src.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("use ") || trimmed.starts_with("pub use ") {
            in_use = true;
            stmt.clear();
        }
        if in_use {
            stmt.push(' ');
            stmt.push_str(trimmed);
            if stmt.contains(';') {
                expand_use_stmt(&stmt, out);
                in_use = false;
            }
        }
    }
}

fn expand_use_stmt(stmt: &str, out: &mut BTreeMap<String, String>) {
    let body = stmt
        .trim()
        .trim_start_matches("pub ")
        .trim_start_matches("use ")
        .trim_end_matches(';')
        .trim();
    if let (Some(open), Some(close)) = (body.find('{'), body.rfind('}')) {
        let prefix = body.get(..open).unwrap_or("").trim().trim_end_matches("::");
        for item in body.get(open + 1..close).unwrap_or("").split(',') {
            let clean = item.trim();
            if clean == "*" {
                out.insert("*".to_string(), prefix.to_string());
            } else if !clean.is_empty() && clean.starts_with(|c: char| c.is_ascii_uppercase()) {
                out.insert(clean.to_string(), format!("{prefix}::{clean}"));
            }
        }
    } else if let Some(last) = body.rsplit("::").next() {
        let clean = last.trim();
        if clean == "*" {
            out.insert("*".to_string(), body.to_string());
        } else if clean.starts_with(|c: char| c.is_ascii_uppercase()) {
            out.insert(clean.to_string(), body.to_string());
        }
    }
}

fn line_number_at_byte(src: &str, byte_pos: usize) -> u32 {
    let clamped = byte_pos.min(src.len());
    let newlines = src
        .as_bytes()
        .get(..clamped)
        .unwrap_or(&[])
        .iter()
        .filter(|&&b| b == b'\n')
        .count();
    u32::try_from(newlines.saturating_add(1)).unwrap_or(u32::MAX)
}

fn extract_struct_bodies(src: &str) -> Vec<(String, String, u32)> {
    let mut out = Vec::new();
    let mut search_from = 0_usize;
    while let Some(rel) = src.get(search_from..).and_then(|s| s.find("struct ")) {
        let idx = search_from + rel + "struct ".len();
        let rest = src.get(idx..).unwrap_or("");
        let name_len = rest
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        let name = rest.get(..name_len).unwrap_or("");
        let after = rest.get(name_len..).unwrap_or("").trim_start();
        if !name.is_empty()
            && after.starts_with('{')
            && let Some(brace_off) = rest.find('{')
            && let Some(body) = read_balanced_braces(rest.get(brace_off..).unwrap_or(""))
        {
            let start_line = line_number_at_byte(src, idx + brace_off + 1);
            out.push((name.to_string(), body.to_string(), start_line));
        }
        search_from = idx + name_len;
    }
    out
}

fn find_component_struct<'a>(
    src: &str,
    structs: &'a [(String, String, u32)],
) -> Option<(&'a String, &'a str, u32, Option<ComponentKindMeta>)> {
    for (name, body, start_line) in structs {
        let needle = format!("struct {name}");
        if let Some(pos) = src.find(&needle) {
            let prefix = src.get(pos.saturating_sub(160)..pos).unwrap_or("");
            if prefix.contains("derive(") {
                if prefix.contains("Widget") {
                    return Some((
                        name,
                        body.as_str(),
                        *start_line,
                        Some(ComponentKindMeta::Widget),
                    ));
                }
                if prefix.contains("View") {
                    return Some((
                        name,
                        body.as_str(),
                        *start_line,
                        Some(ComponentKindMeta::View),
                    ));
                }
            }
        }
    }
    structs.last().map(|(n, b, l)| (n, b.as_str(), *l, None))
}

fn parse_struct_field_line(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim().trim_end_matches(',');
    if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('#') {
        return None;
    }
    let (lhs, rhs) = trimmed.split_once(':')?;
    let field = lhs
        .trim()
        .trim_start_matches("pub(crate) ")
        .trim_start_matches("pub(super) ")
        .trim_start_matches("pub ")
        .trim();
    let ty = rhs.trim();
    (!field.is_empty()
        && field
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !ty.is_empty())
    .then_some((field, ty))
}

fn extract_default_impl_bodies(src: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let marker = "impl Default for ";
    let mut pos = 0_usize;
    while let Some(rel) = src.get(pos..).and_then(|s| s.find(marker)) {
        let idx = pos + rel + marker.len();
        let rest = src.get(idx..).unwrap_or("");
        let name_len = rest
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        let name = rest.get(..name_len).unwrap_or("");
        if let Some(brace_off) = rest.find('{')
            && let Some(body) = read_balanced_braces(rest.get(brace_off..).unwrap_or(""))
        {
            out.push((name.to_string(), body.to_string()));
        }
        pos = idx + name_len;
    }
    out
}

fn parse_self_field_literals(body: &str) -> BTreeMap<String, SeedLiteral> {
    let mut map = BTreeMap::new();
    for line in body.lines() {
        let trimmed = line.trim().trim_end_matches(',');
        let Some((lhs, rhs)) = trimmed.split_once(':') else {
            continue;
        };
        let key = lhs.trim();
        if !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || key.is_empty() {
            continue;
        }
        if let Some(lit) = parse_seed_literal(rhs.trim()) {
            map.insert(key.to_string(), lit);
        }
    }
    map
}

fn parse_seed_literal(raw: &str) -> Option<SeedLiteral> {
    let clean = raw
        .trim_end_matches(".to_string()")
        .trim_end_matches(".to_owned()")
        .trim_end_matches(".into()")
        .trim();
    if clean == "true" {
        return Some(SeedLiteral::Bool(true));
    }
    if clean == "false" {
        return Some(SeedLiteral::Bool(false));
    }
    if clean == "String::new()" {
        return Some(SeedLiteral::Str(String::new()));
    }
    if let Some(s) = clean.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
        return Some(SeedLiteral::Str(s.to_string()));
    }
    if let Ok(i) = clean.parse::<i64>() {
        return Some(SeedLiteral::Int(i));
    }
    if let Ok(f) = clean.parse::<f64>()
        && f.is_finite()
    {
        return Some(SeedLiteral::Float(f));
    }
    None
}

fn parse_component_fields(
    comp_name: &str,
    body: &str,
    body_start_line: u32,
    struct_bodies: &[(String, String, u32)],
    struct_defaults: &HashMap<String, BTreeMap<String, SeedLiteral>>,
    meta: &mut SiblingRsMeta,
) {
    if let Some(direct) = struct_defaults.get(comp_name) {
        for (k, v) in direct {
            meta.scalar_defaults.insert(k.clone(), v.clone());
        }
    }
    for (line_idx, line) in body.lines().enumerate() {
        let Some((field, ty)) = parse_struct_field_line(line) else {
            continue;
        };
        let line_no = body_start_line.saturating_add(u32::try_from(line_idx).unwrap_or(0));
        meta.field_types.insert(field.to_string(), ty.to_string());
        meta.symbols.field_lines.insert(field.to_string(), line_no);
        classify_symbol_field_role(field, ty, meta);
        if let Some(nested) = struct_defaults.get(ty) {
            for (sub_k, sub_v) in nested {
                meta.scalar_defaults
                    .entry(format!("{field}.{sub_k}"))
                    .or_insert_with(|| sub_v.clone());
            }
        } else if struct_bodies.iter().any(|(n, _, _)| n == ty) {
            meta.scalar_defaults
                .entry(format!("{field}.enabled"))
                .or_insert(SeedLiteral::Bool(true));
        }
    }
}

fn classify_symbol_field_role(field: &str, ty: &str, meta: &mut SiblingRsMeta) {
    let clean = ty.trim();
    if clean.starts_with("Prop<") || clean.starts_with("ui::Prop<") {
        meta.prop_fields.push(field.to_string());
    } else if let Some(inner) = strip_generic_wrapper(clean, "Emit") {
        meta.symbols
            .emit_fields
            .insert(field.to_string(), inner.to_string());
        meta.symbols.non_expr_fields.insert(field.to_string());
    } else if clean == "NodeRef" || clean == "ui::NodeRef" {
        meta.symbols.node_ref_fields.insert(field.to_string());
        meta.symbols.non_expr_fields.insert(field.to_string());
    } else if clean.starts_with("Use<")
        || clean.starts_with("ui::Use<")
        || clean.starts_with("Job<")
        || clean.starts_with("ui::Job<")
        || clean.contains("StylesheetSlot")
    {
        meta.symbols.non_expr_fields.insert(field.to_string());
        if clean.contains("StylesheetSlot") {
            meta.detected_theme = detect_theme_hint(clean).or(meta.detected_theme);
        }
    }
}

fn strip_generic_wrapper<'a>(ty: &'a str, wrapper: &str) -> Option<&'a str> {
    let prefix = format!("{wrapper}<");
    let ui_prefix = format!("ui::{wrapper}<");
    let rest = ty
        .strip_prefix(&prefix)
        .or_else(|| ty.strip_prefix(&ui_prefix))?;
    rest.strip_suffix('>').map(str::trim)
}

fn parse_component_actions(src: &str, comp_name: &str, meta: &mut SiblingRsMeta) {
    let marker = format!("impl {comp_name}");
    let Some(pos) = src.find(&marker) else {
        return;
    };
    let rest = src.get(pos..).unwrap_or("");
    let Some(brace_off) = rest.find('{') else {
        return;
    };
    let body_byte = pos + brace_off + 1;
    let body_start_line = line_number_at_byte(src, body_byte);
    let Some(body) = read_balanced_braces(rest.get(brace_off..).unwrap_or("")) else {
        return;
    };
    for (line_idx, line) in body.lines().enumerate() {
        let trimmed = line.trim();
        let after_fn = trimmed
            .strip_prefix("fn ")
            .or_else(|| trimmed.strip_prefix("pub fn "))
            .or_else(|| trimmed.strip_prefix("pub(crate) fn "))
            .or_else(|| trimmed.strip_prefix("pub(super) fn "));
        let Some(after_fn) = after_fn else {
            continue;
        };
        let name_len = after_fn
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        let name = after_fn.get(..name_len).unwrap_or("");
        if name.is_empty() {
            continue;
        }
        let line_no = body_start_line.saturating_add(u32::try_from(line_idx).unwrap_or(0));
        if !meta.actions.iter().any(|existing| existing == name) {
            meta.actions.push(name.to_string());
        }
        meta.symbols.action_lines.insert(name.to_string(), line_no);
        let sig_tail = body.get(line_offset_in_str(body, line_idx)..).unwrap_or("");
        meta.symbols
            .action_params
            .insert(name.to_string(), parse_action_extra_param(sig_tail));
    }
}

fn line_offset_in_str(text: &str, target_line_idx: usize) -> usize {
    if target_line_idx == 0 {
        return 0;
    }
    let mut seen = 0_usize;
    for (idx, b) in text.bytes().enumerate() {
        if b == b'\n' {
            seen += 1;
            if seen == target_line_idx {
                return idx + 1;
            }
        }
    }
    text.len()
}

fn parse_action_extra_param(sig_tail: &str) -> Option<String> {
    let rest = sig_tail.get(sig_tail.find('(')? + 1..)?;
    let mut depth = 1_usize;
    let close = rest.char_indices().find_map(|(idx, ch)| match ch {
        '(' => {
            depth += 1;
            None
        }
        ')' => {
            depth -= 1;
            (depth == 0).then_some(idx)
        }
        _ => None,
    })?;
    rest.get(..close)?.split(',').find_map(|part| {
        let p = part.trim();
        (!p.is_empty() && !p.ends_with("self"))
            .then(|| p.split_once(':').map(|(_, ty)| ty.trim().to_string()))
            .flatten()
    })
}

/// Extracts existing user CSS paths referenced via `include_str!("...css")` in `rs_path`,
/// excluding built-in `crates/controls/themes/*.css` files so they are never double-loaded.
pub(crate) fn extract_include_str_css_paths(
    rs_path: &Path,
    src: &str,
    vbufs: &VirtualBufferMap,
) -> Vec<PathBuf> {
    let Some(base_dir) = rs_path.parent() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut search_from = 0_usize;
    while let Some(rel) = src.get(search_from..).and_then(|s| s.find("include_str!")) {
        let after = search_from + rel + "include_str!".len();
        let rest = src.get(after..).unwrap_or("").trim_start();
        let Some(inner) = rest.strip_prefix('(') else {
            search_from = after;
            continue;
        };
        let inner = inner.trim_start();
        let Some(after_q) = inner.strip_prefix('"') else {
            search_from = after;
            continue;
        };
        let Some(end_q) = after_q.find('"') else {
            break;
        };
        let raw_lit = after_q.get(..end_q).unwrap_or("").trim();
        search_from = after + 1;
        if !Path::new(raw_lit)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("css"))
        {
            continue;
        }
        let resolved = base_dir.join(raw_lit);
        let norm = normalize_path_key(&resolved);
        if norm.contains("/controls/themes/") {
            continue;
        }
        if path_exists_or_virtual(&resolved, vbufs)
            && !out.iter().any(|p: &PathBuf| normalize_path_key(p) == norm)
        {
            out.push(resolved);
        }
    }
    out
}

fn detect_theme_hint(src: &str) -> Option<BuiltInTheme> {
    if src.contains("LiquidGlassTheme") || src.contains("SLOT_LIQUID_GLASS_DEDICATED") {
        Some(BuiltInTheme::LiquidGlass)
    } else if src.contains("TailwindTheme") || src.contains("SLOT_TAILWIND_DEDICATED") {
        Some(BuiltInTheme::TailwindCss)
    } else if src.contains("Material3Theme")
        || src.contains("CommonDefaultTheme")
        || src.contains("ActiveShowcaseTheme")
        || src.contains("SLOT_M3_DEDICATED")
        || src.contains("SLOT_COMMON_THEME")
    {
        Some(BuiltInTheme::Material3Expressive)
    } else {
        None
    }
}

fn read_balanced_braces(s: &str) -> Option<&str> {
    let mut depth = 0_usize;
    let mut start = None;
    for (idx, ch) in s.char_indices() {
        match ch {
            '{' => {
                if depth == 0 {
                    start = Some(idx + 1);
                }
                depth += 1;
            }
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return s.get(start?..idx);
                }
            }
            _ => {}
        }
    }
    None
}
