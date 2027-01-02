//! Workspace custom component catalog, CSS symbol extraction, and shared position/fuzzy helpers.

use crate::component_contract::{
    ComponentContract, ContractBuildInput, PropValueKind, build_component_contract,
};
use crate::mounter::discover_crate_styles;
use crate::workspace_index::{
    SeedLiteral, SiblingRsMeta, VirtualBufferMap, discover_shell_css_paths,
    find_enclosing_crate_root, normalize_path_key, parse_sibling_rs_meta, read_with_virtual,
    resolve_component_files, resolve_component_template,
};
use krui_controls::themes::BuiltInTheme;
use krui_htmlx_parser::{is_valid_custom_tag, kebab_to_snake, parse_htmlx_standalone};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

const CONTROL_GROUPS: &[&str] = &["standard", "material3", "tailwind", "liquid_glass"];
const FRAMEWORK_CLASSES: &[&str] = &[
    "krui-shell",
    "krui-theme-dark",
    "krui-preview-stage",
    "krui-preview-stage-m3",
    "krui-preview-stage-tw",
    "krui-preview-stage-none",
    "krui-preview-stage-lg-inner",
    "krui-preview-slot-placeholder",
    "ui-stage-backdrop",
    "m3e-page",
    "tw-page",
    "lg-stage-bg",
];
const MAX_SCAN_DEPTH: usize = 8;

/// Indexed metadata for a custom `<kebab-tag>` component discovered in the workspace.
#[derive(Clone, Debug)]
pub(super) struct ComponentCatalogEntry {
    pub(super) kebab_tag: String,
    pub(super) htmlx_path: PathBuf,
    pub(super) rs_path: Option<PathBuf>,
    pub(super) meta: SiblingRsMeta,
    pub(super) contract: ComponentContract,
    pub(super) declared_slots: BTreeSet<Option<String>>,
    pub(super) slots_parsed: bool,
}

/// Extracted CSS class selectors and `--custom-property` names from active stylesheets.
#[derive(Clone, Debug, Default)]
pub(super) struct CssSymbolIndex {
    pub(super) classes: BTreeSet<String>,
    pub(super) custom_props: BTreeSet<String>,
    pub(super) has_sources: bool,
}

/// Reusable workspace cache invalidated whenever `.rs` or `.css` files change.
#[derive(Clone, Debug, Default)]
pub struct WorkspaceIntelCache {
    cached_root: Option<PathBuf>,
    cached_crate_root: Option<PathBuf>,
    components: BTreeMap<String, ComponentCatalogEntry>,
    css_by_htmlx: HashMap<String, CssSymbolIndex>,
    theme_css_union: Option<CssSymbolIndex>,
    pub(super) struct_fields_cache: BTreeMap<String, Vec<(String, String)>>,
}

impl WorkspaceIntelCache {
    /// Creates an empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears all cached component catalogs and CSS symbol indices.
    pub fn invalidate_all(&mut self) {
        self.cached_root = None;
        self.cached_crate_root = None;
        self.components.clear();
        self.css_by_htmlx.clear();
        self.struct_fields_cache.clear();
    }

    /// Invalidates cached data affected by a change at `path`.
    pub fn invalidate_path(&mut self, path: &Path) {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        match ext.as_deref() {
            Some("css") => self.css_by_htmlx.clear(),
            Some("rs") => self.invalidate_all(),
            Some("htmlx") => {
                let key = normalize_path_key(path);
                self.css_by_htmlx.remove(&key);
                self.components
                    .retain(|_, entry| normalize_path_key(&entry.htmlx_path) != key);
            }
            _ => {}
        }
    }

    pub(super) fn components_for(
        &mut self,
        htmlx_path: &Path,
        workspace_root: &Path,
        vbufs: &VirtualBufferMap,
    ) -> &BTreeMap<String, ComponentCatalogEntry> {
        let crate_root = htmlx_path
            .parent()
            .and_then(|d| find_enclosing_crate_root(d, workspace_root));
        if self.cached_root.as_deref() != Some(workspace_root)
            || self.cached_crate_root != crate_root
        {
            self.components.clear();
            self.cached_root = Some(workspace_root.to_path_buf());
            self.cached_crate_root.clone_from(&crate_root);
            scan_workspace_components(
                workspace_root,
                crate_root.as_deref(),
                vbufs,
                &mut self.components,
            );
        }
        &self.components
    }

    pub(super) fn resolve_component(
        &mut self,
        htmlx_path: &Path,
        kebab_tag: &str,
        workspace_root: &Path,
        parent_meta: &SiblingRsMeta,
        vbufs: &VirtualBufferMap,
    ) -> Option<ComponentCatalogEntry> {
        if let Some(files) =
            resolve_component_template(htmlx_path, kebab_tag, workspace_root, parent_meta, vbufs)
        {
            return Some(load_component_entry(
                kebab_tag,
                &files.htmlx_path,
                workspace_root,
                vbufs,
            ));
        }
        let catalog = self.components_for(htmlx_path, workspace_root, vbufs);
        catalog.get(kebab_tag).cloned()
    }

    pub(super) fn css_index_for(
        &mut self,
        htmlx_path: &Path,
        workspace_root: &Path,
        parent_meta: &SiblingRsMeta,
        vbufs: &VirtualBufferMap,
    ) -> CssSymbolIndex {
        let key = normalize_path_key(htmlx_path);
        if let Some(cached) = self.css_by_htmlx.get(&key) {
            return cached.clone();
        }
        let built = build_css_symbol_index(
            htmlx_path,
            workspace_root,
            parent_meta,
            vbufs,
            &mut self.theme_css_union,
        );
        self.css_by_htmlx.insert(key, built.clone());
        built
    }
}

pub(super) fn load_sibling_rs(
    htmlx_path: &Path,
    vbufs: &VirtualBufferMap,
) -> (Option<PathBuf>, SiblingRsMeta) {
    let rs_path = htmlx_path.with_extension("rs");
    match read_with_virtual(&rs_path, vbufs) {
        Ok(src) => (Some(rs_path), parse_sibling_rs_meta(&src)),
        Err(_) if rs_path.is_file() => (Some(rs_path), SiblingRsMeta::default()),
        Err(_) => (None, SiblingRsMeta::default()),
    }
}

pub(super) fn format_component_hover(entry: &ComponentCatalogEntry) -> String {
    build_contract_hover(&entry.contract)
}

pub(super) fn build_contract_hover(contract: &ComponentContract) -> String {
    let mut md = format!(
        "**`<{}>`** (`{}` · {})",
        contract.kebab_tag, contract.struct_name, contract.group_label
    );
    if let Some(imp) = &contract.rust_import {
        md.push_str(&format!("\n\n```rust\nuse {imp};\n```"));
    }
    if !contract.props.is_empty() {
        md.push_str("\n\n**Props:**\n");
        for p in &contract.props {
            let syntax = if p.accepts_static_str {
                format!("{}=\"...\"", p.kebab_name)
            } else {
                format!("{}={{...}}", p.kebab_name)
            };
            let mut notes = Vec::new();
            if let Some(tw) = &p.two_way_emit {
                notes.push(format!("two-way ↔ @{}", tw.replace('_', "-")));
            }
            if let Some(def) = &p.default_literal {
                notes.push(format!("default `{def}`"));
            }
            if let PropValueKind::StringUnion { literals, .. } = &p.value_kind {
                notes.push(literals.join(" | "));
            }
            let suffix = if notes.is_empty() {
                String::new()
            } else {
                format!(" — {}", notes.join(" · "))
            };
            md.push_str(&format!("- `{syntax}` (`{}`){suffix}\n", p.rust_type));
        }
    }
    if !contract.emits.is_empty() {
        md.push_str("\n**Emits:** ");
        let items: Vec<String> = contract
            .emits
            .iter()
            .map(|e| format!("`@{}` (`Emit<{}>`)", e.kebab_name, e.payload_type))
            .collect();
        md.push_str(&items.join(", "));
    }
    if !contract.named_slots.is_empty() {
        md.push_str(&format!(
            "\n\n**Slots:** `{}`",
            contract.named_slots.join("`, `")
        ));
    }
    md
}

pub(super) fn format_seed_literal(lit: &SeedLiteral) -> String {
    match lit {
        SeedLiteral::Bool(b) => b.to_string(),
        SeedLiteral::Int(i) => i.to_string(),
        SeedLiteral::Float(f) => f.to_string(),
        SeedLiteral::Str(s) => format!("\"{s}\""),
    }
}

fn scan_workspace_components(
    workspace_root: &Path,
    crate_root: Option<&Path>,
    vbufs: &VirtualBufferMap,
    out: &mut BTreeMap<String, ComponentCatalogEntry>,
) {
    let controls_root = workspace_root.join("crates/controls/src");
    let mut files = Vec::new();
    for group in CONTROL_GROUPS {
        collect_htmlx_files(&controls_root.join(group), 0, &mut files);
    }
    if let Some(cr) = crate_root {
        collect_htmlx_files(&cr.join("src"), 0, &mut files);
    } else if workspace_root.is_dir() {
        collect_htmlx_files(workspace_root, 0, &mut files);
    }
    for path in files {
        let files_info = resolve_component_files(&path, vbufs);
        let entry = load_component_entry(
            &files_info.scope_tag,
            &files_info.htmlx_path,
            workspace_root,
            vbufs,
        );
        out.entry(entry.kebab_tag.clone()).or_insert(entry);
    }
}

fn collect_htmlx_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_SCAN_DEPTH || !dir.is_dir() {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if path.is_dir() {
            if !matches!(name_str.as_ref(), "target" | ".git" | "node_modules") {
                collect_htmlx_files(&path, depth + 1, out);
            }
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("htmlx"))
        {
            out.push(path);
        }
    }
}

fn load_component_entry(
    fallback_tag: &str,
    htmlx_path: &Path,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
) -> ComponentCatalogEntry {
    let rs_candidate = htmlx_path.with_extension("rs");
    let rs_src = read_with_virtual(&rs_candidate, vbufs).ok();
    let (rs_path, meta) = if let Some(src) = rs_src.as_deref() {
        (Some(rs_candidate), parse_sibling_rs_meta(src))
    } else if rs_candidate.is_file() {
        (Some(rs_candidate), SiblingRsMeta::default())
    } else {
        (None, SiblingRsMeta::default())
    };
    let kebab_tag = meta
        .scope_tag
        .clone()
        .unwrap_or_else(|| fallback_tag.to_string());
    let htmlx_src = read_with_virtual(htmlx_path, vbufs).ok();
    let (declared_slots, slots_parsed) = htmlx_src
        .as_deref()
        .and_then(|src| parse_htmlx_standalone(src).ok())
        .map_or_else(|| (BTreeSet::new(), false), |t| (t.declared_slots, true));
    let contract = build_component_contract(&ContractBuildInput {
        kebab_tag: &kebab_tag,
        htmlx_path,
        rs_path: rs_path.as_deref(),
        meta: &meta,
        declared_slots: &declared_slots,
        htmlx_src: htmlx_src.as_deref(),
        rs_src: rs_src.as_deref(),
        workspace_root,
    });
    ComponentCatalogEntry {
        kebab_tag,
        htmlx_path: htmlx_path.to_path_buf(),
        rs_path,
        meta,
        contract,
        declared_slots,
        slots_parsed,
    }
}

fn build_css_symbol_index(
    htmlx_path: &Path,
    workspace_root: &Path,
    parent_meta: &SiblingRsMeta,
    vbufs: &VirtualBufferMap,
    theme_union_cache: &mut Option<CssSymbolIndex>,
) -> CssSymbolIndex {
    let mut index = CssSymbolIndex::default();
    for cls in FRAMEWORK_CLASSES {
        index.classes.insert((*cls).to_string());
    }

    let mut css_paths = Vec::new();
    let sibling_css = htmlx_path.with_extension("css");
    if sibling_css.is_file() || vbufs.contains_key(&normalize_path_key(&sibling_css)) {
        css_paths.push(sibling_css);
    }
    css_paths.extend(discover_shell_css_paths(htmlx_path));
    let crate_styles = discover_crate_styles(htmlx_path, workspace_root, vbufs);
    css_paths.extend(crate_styles.user_css_paths);

    for css_path in css_paths {
        if let Ok(text) = read_with_virtual(&css_path, vbufs) {
            index.has_sources = true;
            extract_css_symbols(&text, &mut index);
        }
    }

    let active_theme = parent_meta.detected_theme.or(crate_styles.detected_theme);
    if let Some(theme) = active_theme {
        index.has_sources = true;
        extract_css_symbols(theme.css(), &mut index);
    } else if workspace_root.join("crates/controls/Cargo.toml").is_file() {
        let union = theme_union_cache.get_or_insert_with(|| {
            let mut u = CssSymbolIndex {
                has_sources: true,
                ..CssSymbolIndex::default()
            };
            for theme in [
                BuiltInTheme::Material3Expressive,
                BuiltInTheme::TailwindCss,
                BuiltInTheme::LiquidGlass,
            ] {
                extract_css_symbols(theme.css(), &mut u);
            }
            u
        });
        index.has_sources = true;
        index.classes.extend(union.classes.iter().cloned());
        index
            .custom_props
            .extend(union.custom_props.iter().cloned());
    }
    index
}

/// Scans CSS text (ignoring comments and quoted strings) for `.class` selectors and `--vars`.
pub(super) fn extract_css_symbols(css: &str, out: &mut CssSymbolIndex) {
    let stripped = strip_css_comments_and_strings(css);
    let bytes = stripped.as_bytes();
    let mut i = 0_usize;
    while i < bytes.len() {
        let Some(&b) = bytes.get(i) else {
            break;
        };
        if b == b'.' && is_class_dot_boundary(bytes, i) {
            let start = i + 1;
            if let Some(&first) = bytes.get(start)
                && (first.is_ascii_alphabetic() || first == b'_' || first == b'-')
            {
                let mut end = start + 1;
                while bytes.get(end).is_some_and(|&c| is_css_ident_char(c)) {
                    end += 1;
                }
                if let Some(cls) = stripped.get(start..end)
                    && cls.len() >= 2
                    && !cls.starts_with("--")
                    && !is_css_url_extension(bytes, i, cls)
                {
                    out.classes.insert(cls.to_string());
                }
                i = end;
                continue;
            }
        }
        if b == b'-' && bytes.get(i + 1) == Some(&b'-') && is_var_dash_boundary(bytes, i) {
            let mut end = i + 2;
            while bytes.get(end).is_some_and(|&c| is_css_ident_char(c)) {
                end += 1;
            }
            if end > i + 2
                && let Some(prop) = stripped.get(i..end)
            {
                out.custom_props.insert(prop.to_string());
            }
            i = end;
            continue;
        }
        i += 1;
    }
}

fn strip_css_comments_and_strings(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let bytes = css.as_bytes();
    let mut i = 0_usize;
    while i < bytes.len() {
        let Some(&b) = bytes.get(i) else {
            break;
        };
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i < bytes.len() {
                if bytes.get(i) == Some(&b'*') && bytes.get(i + 1) == Some(&b'/') {
                    i += 2;
                    break;
                }
                i += 1;
            }
            out.push(' ');
            continue;
        }
        if b == b'"' || b == b'\'' {
            let quote = b;
            i += 1;
            while i < bytes.len() {
                let Some(&c) = bytes.get(i) else {
                    break;
                };
                i += if c == b'\\' { 2 } else { 1 };
                if c == quote {
                    break;
                }
            }
            out.push(' ');
            continue;
        }
        let ch = css.get(i..).and_then(|s| s.chars().next()).unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_css_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

fn is_class_dot_boundary(bytes: &[u8], dot_idx: usize) -> bool {
    if dot_idx == 0 {
        return true;
    }
    let prev = bytes.get(dot_idx - 1).copied().unwrap_or(b' ');
    !prev.is_ascii_alphanumeric() && prev != b'_' && prev != b'-'
}

fn is_var_dash_boundary(bytes: &[u8], idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    let prev = bytes.get(idx - 1).copied().unwrap_or(b' ');
    !prev.is_ascii_alphanumeric() && prev != b'_' && prev != b'-'
}

fn is_css_url_extension(bytes: &[u8], dot_idx: usize, ident: &str) -> bool {
    matches!(
        ident,
        "png" | "jpg" | "jpeg" | "svg" | "webp" | "woff" | "woff2" | "ttf" | "css"
    ) && bytes
        .get(dot_idx.saturating_sub(1))
        .is_some_and(u8::is_ascii_alphanumeric)
}

/// Converts a 0-based LSP `(line, utf16_col)` position into a clamped UTF-8 byte offset.
#[must_use]
pub(super) fn utf16_pos_to_byte_offset(src: &str, line_0: u32, col_utf16_0: u32) -> usize {
    let mut cur_line = 0_u32;
    let mut line_start = 0_usize;
    for (idx, b) in src.bytes().enumerate() {
        if cur_line == line_0 {
            break;
        }
        if b == b'\n' {
            cur_line += 1;
            line_start = idx + 1;
        }
    }
    if cur_line < line_0 {
        return src.len();
    }
    let tail = src.get(line_start..).unwrap_or("");
    let line_end_rel = tail.find('\n').unwrap_or(tail.len());
    let line_str = tail
        .get(..line_end_rel)
        .unwrap_or("")
        .trim_end_matches('\r');
    let mut units = 0_u32;
    for (rel, ch) in line_str.char_indices() {
        if units >= col_utf16_0 {
            return line_start + rel;
        }
        units = units.saturating_add(u32::try_from(ch.len_utf16()).unwrap_or(1));
    }
    line_start + line_str.len()
}

/// Finds the closest candidate within `max_dist` Levenshtein edits (deterministic tie-break).
pub(super) fn levenshtein_best<'a>(
    needle: &str,
    candidates: impl Iterator<Item = &'a str>,
    max_dist: usize,
) -> Option<&'a str> {
    let mut best: Option<(&'a str, usize)> = None;
    for cand in candidates {
        if cand == needle {
            return None;
        }
        let dist = levenshtein_distance(needle, cand);
        if dist > 0 && dist <= max_dist {
            match best {
                Some((_, best_d)) if dist >= best_d => {}
                _ => best = Some((cand, dist)),
            }
        }
    }
    best.map(|(s, _)| s)
}

fn levenshtein_distance(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    if a_chars.is_empty() {
        return b_chars.len();
    }
    if b_chars.is_empty() {
        return a_chars.len();
    }
    let mut prev: Vec<usize> = (0..=b_chars.len()).collect();
    let mut curr = vec![0_usize; b_chars.len() + 1];
    for (i, &ac) in a_chars.iter().enumerate() {
        if let Some(first) = curr.first_mut() {
            *first = i + 1;
        }
        for (j, &bc) in b_chars.iter().enumerate() {
            let cost = usize::from(ac != bc);
            let del = prev
                .get(j + 1)
                .copied()
                .unwrap_or(usize::MAX)
                .saturating_add(1);
            let ins = curr.get(j).copied().unwrap_or(usize::MAX).saturating_add(1);
            let sub = prev
                .get(j)
                .copied()
                .unwrap_or(usize::MAX)
                .saturating_add(cost);
            if let Some(slot) = curr.get_mut(j + 1) {
                *slot = del.min(ins).min(sub);
            }
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev.last().copied().unwrap_or(0)
}

/// Extracts inner type parameter from wrappers like `Vec<RowItem>`, `Option<String>`, `Prop<bool>`.
#[must_use]
pub(super) fn extract_inner_generic(ty: &str) -> Option<&str> {
    let open = ty.find('<')?;
    let close = ty.rfind('>')?;
    (close > open)
        .then(|| ty.get(open + 1..close).map(str::trim))
        .flatten()
}

pub(super) fn format_prop_hover(entry: &ComponentCatalogEntry, prop_kebab: &str) -> String {
    let Some(prop) = entry
        .contract
        .props
        .iter()
        .find(|p| p.kebab_name == prop_kebab)
    else {
        return format!("**`{prop_kebab}`** on `<{}>`", entry.contract.kebab_tag);
    };
    let mut md = format!(
        "**`{}`** on `<{}>`\n\n```rust\n{}: Prop<{}>\n```",
        prop.kebab_name, entry.contract.kebab_tag, prop.field_name, prop.rust_type
    );
    if let Some(tw) = &prop.two_way_emit {
        md.push_str(&format!("\n\nTwo-way sync ↔ `@{}`", tw.replace('_', "-")));
    }
    if let Some(def) = &prop.default_literal {
        md.push_str(&format!("\n\nDefault: `{def}`"));
    }
    if let PropValueKind::StringUnion { literals, .. } = &prop.value_kind {
        md.push_str(&format!("\n\nVariants: `{}`", literals.join("`, `")));
    }
    md
}

pub(super) fn format_emit_hover(entry: &ComponentCatalogEntry, emit_kebab: &str) -> String {
    let Some(emit) = entry
        .contract
        .emits
        .iter()
        .find(|e| e.kebab_name == emit_kebab)
    else {
        return format!("**`@{emit_kebab}`** on `<{}>`", entry.contract.kebab_tag);
    };
    format!(
        "**`@{}`** on `<{}>`\n\n```rust\n{}: Emit<{}>\n```\n\nAuto-dispatch: `@{}={{handler}}`",
        emit.kebab_name,
        entry.contract.kebab_tag,
        emit.field_name,
        emit.payload_type,
        emit.kebab_name
    )
}

/// Maps a kebab-case custom attribute/emit name to its snake_case Rust struct field name.
#[must_use]
pub(super) fn kebab_field_match(kebab: &str, snake_name: &str) -> bool {
    kebab_to_snake(kebab) == snake_name
}

/// Finds the byte offset immediately after the closing `>` of an opening tag,
/// respecting quoted strings and brace-balanced `{...}` attribute expressions.
#[must_use]
pub(super) fn opening_tag_end(src: &str, start_byte: usize) -> usize {
    let rest = src.get(start_byte..).unwrap_or("");
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut brace_depth = 0_usize;
    for (idx, b) in rest.bytes().enumerate() {
        match quote {
            Some(q) => {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == q {
                    quote = None;
                }
            }
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'{' => brace_depth += 1,
            None if b == b'}' => brace_depth = brace_depth.saturating_sub(1),
            None if b == b'>' && brace_depth == 0 => return start_byte + idx + 1,
            None => {}
        }
    }
    src.len()
}

pub(super) fn active_each_bindings(src: &str, cursor: usize) -> Vec<(String, String)> {
    let before = src.get(..cursor).unwrap_or("");
    let mut stack: Vec<Option<(String, String)>> = Vec::new();
    let mut i = 0_usize;
    while let Some(rel) = before.get(i..).and_then(|s| s.find("<template")) {
        let open_start = i + rel;
        if let Some(c_rel) = before.get(i..).and_then(|s| s.find("</template>"))
            && i + c_rel < open_start
        {
            stack.pop();
            i += c_rel + "</template>".len();
            continue;
        }
        let end = opening_tag_end(before, open_start);
        let tag_str = before.get(open_start..end).unwrap_or("");
        let binding = tag_str
            .split_once("each={")
            .and_then(|(_, r)| r.split_once('}'))
            .and_then(|(v, _)| v.split_once(" in "))
            .map(|(item, list)| (item.trim().to_string(), list.trim().to_string()));
        stack.push(binding);
        i = end;
    }
    while let Some(c_rel) = before.get(i..).and_then(|s| s.find("</template>")) {
        stack.pop();
        i += c_rel + "</template>".len();
    }
    stack.into_iter().flatten().collect()
}

pub(super) fn find_enclosing_custom_tag(src: &str, before_pos: usize) -> Option<String> {
    let before = src.get(..before_pos)?;
    let mut stack: Vec<String> = Vec::new();
    let mut i = 0_usize;
    while let Some(rel) = before.get(i..).and_then(|s| s.find('<')) {
        let pos = i + rel;
        let end = opening_tag_end(before, pos);
        let raw = before.get(pos + 1..end.saturating_sub(1)).unwrap_or("");
        if let Some(closing) = raw.strip_prefix('/') {
            let name = closing.trim();
            if stack.last().is_some_and(|t| t == name) {
                stack.pop();
            }
        } else if !raw.starts_with('!') && !raw.ends_with('/') {
            let name_len = raw
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b':')
                .count();
            let name = raw.get(..name_len).unwrap_or("");
            if is_valid_custom_tag(name) {
                stack.push(name.to_string());
            }
        }
        i = end.max(pos + 1);
    }
    stack.pop()
}
