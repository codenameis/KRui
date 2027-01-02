//! Pure component contract extractor (SSOT for LSP intelligence, widget catalog, and Workbench).

mod rs_scan;
pub(crate) use rs_scan::extract_ui_prop_attrs;
use rs_scan::{extract_named_struct_fields, parse_default_seed_literal};

use crate::workspace_index::{
    SeedLiteral, SiblingRsMeta, VirtualBufferMap, find_enclosing_crate_root, normalize_path_key,
    read_with_virtual,
};
use krui_htmlx_parser::{
    BinOp, Expr, TemplateNode, TextPart, kebab_to_pascal, parse_htmlx_standalone,
};
use krui_widgets::icons::BUILTIN_ICON_NAMES;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Semantic value domain inferred for a component `Prop<T>` field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PropValueKind {
    Bool,
    StringUnion {
        literals: Vec<String>,
        has_empty_fallback: bool,
    },
    IconName,
    String,
    Number,
    Other,
}

/// Public binding metadata for one `Prop<T>` port on a component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropContract {
    pub field_name: String,
    pub kebab_name: String,
    pub rust_type: String,
    pub value_kind: PropValueKind,
    pub accepts_static_str: bool,
    pub default_literal: Option<String>,
    pub two_way_emit: Option<String>,
}

/// Public event metadata for one `Emit<T>` port on a component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmitContract {
    pub field_name: String,
    pub kebab_name: String,
    pub payload_type: String,
}

/// Shared component contract powering LSP completions/hover/diagnostics, `krui/widgetCatalog`,
/// and the Live Preview Component Workbench.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentContract {
    pub kebab_tag: String,
    pub struct_name: String,
    pub group_label: String,
    pub rust_import: Option<String>,
    pub htmlx_path: Option<String>,
    pub props: Vec<PropContract>,
    pub emits: Vec<EmitContract>,
    pub has_default_slot: bool,
    pub named_slots: Vec<String>,
}

/// Field-level `#[ui(...)]` metadata parsed from a component's sibling `.rs` file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct UiPropAttrMeta {
    pub(crate) default_literal: Option<String>,
    pub(crate) two_way_emit: Option<String>,
}

/// Inputs used to construct a canonical [`ComponentContract`].
pub(crate) struct ContractBuildInput<'a> {
    pub(crate) kebab_tag: &'a str,
    pub(crate) htmlx_path: &'a Path,
    pub(crate) rs_path: Option<&'a Path>,
    pub(crate) meta: &'a SiblingRsMeta,
    pub(crate) declared_slots: &'a BTreeSet<Option<String>>,
    pub(crate) htmlx_src: Option<&'a str>,
    pub(crate) rs_src: Option<&'a str>,
    pub(crate) workspace_root: &'a Path,
}

/// Returns the built-in semantic icon names registered by `krui-widgets`.
#[must_use]
pub(crate) fn builtin_icon_names() -> &'static [&'static str] {
    BUILTIN_ICON_NAMES
}

/// Builds a [`ComponentContract`] from sibling `.rs` metadata and `.htmlx` template AST.
#[must_use]
pub(crate) fn build_component_contract(input: &ContractBuildInput<'_>) -> ComponentContract {
    let struct_name = input
        .meta
        .struct_name
        .clone()
        .unwrap_or_else(|| kebab_to_pascal(input.kebab_tag));
    let ui_attrs = input.rs_src.map(extract_ui_prop_attrs).unwrap_or_default();
    let unions = input
        .htmlx_src
        .map(extract_string_unions)
        .unwrap_or_default();

    let props = input
        .meta
        .prop_fields
        .iter()
        .map(|field| {
            let raw_ty = input
                .meta
                .field_types
                .get(field)
                .map_or("Prop", String::as_str);
            let inner = unwrap_prop_type(raw_ty);
            let accepts_static_str = is_static_str_prop_type(inner);
            let attr_meta = ui_attrs.get(field);
            let value_kind =
                classify_prop_value_kind(input.kebab_tag, field, inner, unions.get(field));
            PropContract {
                field_name: field.clone(),
                kebab_name: field.replace('_', "-"),
                rust_type: inner.to_string(),
                value_kind,
                accepts_static_str,
                default_literal: attr_meta.and_then(|a| a.default_literal.clone()),
                two_way_emit: attr_meta.and_then(|a| a.two_way_emit.clone()),
            }
        })
        .collect();

    let emits = input
        .meta
        .symbols
        .emit_fields
        .iter()
        .map(|(field, payload)| EmitContract {
            field_name: field.clone(),
            kebab_name: field.replace('_', "-"),
            payload_type: payload.clone(),
        })
        .collect();

    let has_default_slot = input.declared_slots.contains(&None);
    let named_slots = input
        .declared_slots
        .iter()
        .filter_map(|s| s.clone())
        .collect();

    ComponentContract {
        kebab_tag: input.kebab_tag.to_string(),
        group_label: derive_group_label(input.htmlx_path, input.workspace_root),
        rust_import: derive_rust_import(input.rs_path, &struct_name, input.workspace_root),
        htmlx_path: Some(input.htmlx_path.to_string_lossy().to_string()),
        struct_name,
        props,
        emits,
        has_default_slot,
        named_slots,
    }
}

/// Extracts `#[ui(default = <literal>)]` values as [`SeedLiteral`] for preview seeding.
#[must_use]
pub(crate) fn extract_ui_local_defaults(rs_src: &str) -> BTreeMap<String, SeedLiteral> {
    let mut out = BTreeMap::new();
    for (field, meta) in extract_ui_prop_attrs(rs_src) {
        if let Some(raw) = meta.default_literal
            && let Some(lit) = parse_default_seed_literal(&raw)
        {
            out.insert(field, lit);
        }
    }
    out
}

/// Extracts string-union equality comparisons (`variant == "primary"`) from `.htmlx` AST.
#[must_use]
pub(crate) fn extract_string_unions(htmlx_src: &str) -> BTreeMap<String, (Vec<String>, bool)> {
    let Ok(parsed) = parse_htmlx_standalone(htmlx_src) else {
        return BTreeMap::new();
    };
    let mut out: BTreeMap<String, (Vec<String>, bool)> = BTreeMap::new();
    collect_unions_element(&parsed.root, &mut out);
    out
}

/// Named struct fields (`(field_name, rust_type)`) paired with their defining `.rs` path.
pub(crate) struct ResolvedStructFields {
    pub(crate) fields: Vec<(String, String)>,
    pub(crate) source_rs: Option<PathBuf>,
}

/// Resolves struct fields for `type_name`, checking sibling `.rs`, `current_rs_path`, then `use` imports.
pub(crate) fn resolve_struct_fields_cross_file(
    type_name: &str,
    current_rs_path: Option<&Path>,
    meta: &SiblingRsMeta,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
    cache: &mut BTreeMap<String, Vec<(String, String)>>,
) -> Option<ResolvedStructFields> {
    let clean = type_name.trim_start_matches('&').trim();
    if clean.is_empty() {
        return None;
    }
    if let Some(rs_path) = current_rs_path {
        let same_key = format!("{}::{clean}", normalize_path_key(rs_path));
        if let Some(cached) = cache.get(&same_key) {
            return Some(ResolvedStructFields {
                fields: cached.clone(),
                source_rs: Some(rs_path.to_path_buf()),
            });
        }
        if let Ok(src) = read_with_virtual(rs_path, vbufs)
            && let Some(fields) = extract_named_struct_fields(&src, clean)
        {
            cache.insert(same_key, fields.clone());
            return Some(ResolvedStructFields {
                fields,
                source_rs: Some(rs_path.to_path_buf()),
            });
        }
    }
    if let Some(local) = meta.symbols.local_struct_fields.get(clean) {
        return Some(ResolvedStructFields {
            fields: local.clone(),
            source_rs: current_rs_path.map(Path::to_path_buf),
        });
    }
    let import_path = meta.use_imports.get(clean)?;
    let rs_path = current_rs_path?;
    let target_file = resolve_rust_type_file(import_path, rs_path, workspace_root, vbufs)?;
    let cache_key = format!("{}::{clean}", normalize_path_key(&target_file));
    if let Some(cached) = cache.get(&cache_key) {
        return Some(ResolvedStructFields {
            fields: cached.clone(),
            source_rs: Some(target_file),
        });
    }
    let src = read_with_virtual(&target_file, vbufs).ok()?;
    let fields = extract_named_struct_fields(&src, clean)?;
    cache.insert(cache_key, fields.clone());
    Some(ResolvedStructFields {
        fields,
        source_rs: Some(target_file),
    })
}

/// Unwraps `Prop<T>`, `ui::Prop<T>`, and leading `&`/`&'static ` references.
#[must_use]
pub(crate) fn unwrap_prop_or_ref_type(ty: &str) -> &str {
    let inner = unwrap_prop_type(ty).trim();
    if inner == "&str" || inner == "&'static str" {
        return inner;
    }
    inner.trim_start_matches('&').trim()
}

/// Unwraps `Prop<T>` or `ui::Prop<T>` to `T`; leaves non-prop types untouched.
#[must_use]
pub(crate) fn unwrap_prop_type(ty: &str) -> &str {
    let clean = ty.trim();
    let rest = clean
        .strip_prefix("Prop<")
        .or_else(|| clean.strip_prefix("ui::Prop<"));
    rest.and_then(|r| r.strip_suffix('>'))
        .map_or(clean, str::trim)
}

/// Returns `true` when `ty` accepts static quoted `.htmlx` strings (`&'static str`, `&str`, `String`).
#[must_use]
pub(crate) fn is_static_str_prop_type(ty: &str) -> bool {
    let clean = ty.trim();
    matches!(
        clean,
        "String" | "std::string::String" | "&'static str" | "&str"
    )
}

/// Returns `true` for standard Rust scalar numeric types.
#[must_use]
pub(crate) fn is_numeric_rust_type(ty: &str) -> bool {
    matches!(
        ty.trim(),
        "i8" | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "f32"
            | "f64"
    )
}

/// Strips matching outer double quotes from a literal string when present.
#[must_use]
pub(crate) fn strip_literal_quotes(lit: &str) -> Option<&str> {
    lit.trim()
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
}

/// Returns a display group label derived from the component file location.
#[must_use]
pub(crate) fn derive_group_label(htmlx_path: &Path, workspace_root: &Path) -> String {
    let norm = normalize_path_key(htmlx_path);
    if norm.contains("/crates/widgets/src/standard/") {
        return "Standard".to_string();
    }
    if norm.contains("/crates/widgets/src/material3/") {
        return "Material 3".to_string();
    }
    if norm.contains("/crates/widgets/src/tailwind/") {
        return "Tailwind".to_string();
    }
    if norm.contains("/crates/widgets/src/liquid_glass/") {
        return "Liquid Glass".to_string();
    }
    if norm.contains("/crates/charts/") {
        return "Charts".to_string();
    }
    if norm.contains("/crates/bevy/") {
        return "3D".to_string();
    }
    htmlx_path
        .parent()
        .and_then(|d| find_enclosing_crate_root(d, workspace_root))
        .and_then(|cr| cr.file_name().and_then(|n| n.to_str()).map(String::from))
        .unwrap_or_else(|| "Local".to_string())
}

/// Derives a best-effort Rust `use` import path for a component struct.
#[must_use]
pub(crate) fn derive_rust_import(
    rs_path: Option<&Path>,
    struct_name: &str,
    workspace_root: &Path,
) -> Option<String> {
    let rs = rs_path?;
    let norm = normalize_path_key(rs);
    if let Some(pos) = norm.find("/crates/widgets/src/") {
        let rel = norm.get(pos + "/crates/widgets/src/".len()..)?;
        let no_ext = rel.strip_suffix(".rs")?;
        let mod_path = no_ext.replace('/', "::");
        return Some(format!("krui_widgets::{mod_path}::{struct_name}"));
    }
    let crate_root = rs
        .parent()
        .and_then(|d| find_enclosing_crate_root(d, workspace_root))?;
    let src_dir = crate_root.join("src");
    let rel = rs.strip_prefix(&src_dir).ok()?;
    let rel_str = rel.to_string_lossy().replace('\\', "/");
    let no_ext = rel_str.strip_suffix(".rs")?;
    let mod_path = no_ext.replace('/', "::");
    Some(format!("crate::{mod_path}::{struct_name}"))
}

/// Adapts `krui_widgets::...` imports to `krui::widgets::...` when the caller crate depends on `krui`.
pub(crate) fn adapt_rust_import_for_caller(
    import_path: &str,
    caller_rs: &Path,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
) -> String {
    if let Some(tail) = import_path.strip_prefix("krui_widgets::")
        && let Some(cr) = caller_rs
            .parent()
            .and_then(|d| find_enclosing_crate_root(d, workspace_root))
        && let Ok(toml) = read_with_virtual(&cr.join("Cargo.toml"), vbufs)
        && toml.contains("krui =")
        && !toml.contains("krui-widgets")
    {
        return format!("krui::widgets::{tail}");
    }
    import_path.to_string()
}

fn classify_prop_value_kind(
    kebab_tag: &str,
    field: &str,
    inner_ty: &str,
    union: Option<&(Vec<String>, bool)>,
) -> PropValueKind {
    if inner_ty == "bool" {
        return PropValueKind::Bool;
    }
    if field == "icon" || (kebab_tag == "ui-icon" && field == "name") {
        return PropValueKind::IconName;
    }
    if let Some((literals, has_empty)) = union
        && !literals.is_empty()
    {
        return PropValueKind::StringUnion {
            literals: literals.clone(),
            has_empty_fallback: *has_empty,
        };
    }
    if is_static_str_prop_type(inner_ty) {
        return PropValueKind::String;
    }
    if is_numeric_rust_type(inner_ty) {
        return PropValueKind::Number;
    }
    PropValueKind::Other
}

fn collect_unions_element(
    el: &krui_htmlx_parser::ElementIr,
    out: &mut BTreeMap<String, (Vec<String>, bool)>,
) {
    for (_, expr) in &el.attrs.bound_attrs {
        collect_unions_expr(expr, out);
    }
    for (_, expr) in &el.attrs.class_toggles {
        collect_unions_expr(expr, out);
    }
    for (_, expr) in &el.attrs.css_vars {
        collect_unions_expr(expr, out);
    }
    if let Some(parts) = &el.inline_text {
        for p in parts {
            if let TextPart::Expr(e) = p {
                collect_unions_expr(e, out);
            }
        }
    }
    collect_unions_nodes(&el.children, out);
}

fn collect_unions_nodes(nodes: &[TemplateNode], out: &mut BTreeMap<String, (Vec<String>, bool)>) {
    for node in nodes {
        match node {
            TemplateNode::Element(el) => collect_unions_element(el, out),
            TemplateNode::Component(comp) => {
                for (_, expr) in &comp.attrs.bound_attrs {
                    collect_unions_expr(expr, out);
                }
                for (_, expr) in &comp.attrs.class_toggles {
                    collect_unions_expr(expr, out);
                }
                for (_, slot_nodes) in &comp.slots {
                    collect_unions_nodes(slot_nodes, out);
                }
            }
            TemplateNode::If {
                cond,
                then_children,
                else_children,
                ..
            } => {
                collect_unions_expr(cond, out);
                collect_unions_nodes(then_children, out);
                collect_unions_nodes(else_children, out);
            }
            TemplateNode::Each {
                list_expr,
                key_expr,
                children,
                ..
            } => {
                collect_unions_expr(list_expr, out);
                collect_unions_expr(key_expr, out);
                collect_unions_nodes(children, out);
            }
            TemplateNode::Text(parts, _) => {
                for p in parts {
                    if let TextPart::Expr(e) = p {
                        collect_unions_expr(e, out);
                    }
                }
            }
            TemplateNode::Slot { .. } => {}
        }
    }
}

fn collect_unions_expr(expr: &Expr, out: &mut BTreeMap<String, (Vec<String>, bool)>) {
    match expr {
        Expr::Not(inner) => collect_unions_expr(inner, out),
        Expr::Binary { op, lhs, rhs } => {
            if matches!(op, BinOp::Eq | BinOp::Ne) {
                match (lhs.as_ref(), rhs.as_ref()) {
                    (Expr::Path(parts), Expr::Str(lit)) | (Expr::Str(lit), Expr::Path(parts))
                        if parts.len() == 1 =>
                    {
                        let entry = out.entry(parts[0].clone()).or_default();
                        if lit.is_empty() {
                            entry.1 = true;
                        } else if !entry.0.iter().any(|existing| existing == lit) {
                            entry.0.push(lit.clone());
                        }
                    }
                    _ => {}
                }
            }
            collect_unions_expr(lhs, out);
            collect_unions_expr(rhs, out);
        }
        Expr::Bool(_) | Expr::Int(_) | Expr::Float(_) | Expr::Str(_) | Expr::Path(_) => {}
    }
}

fn resolve_rust_type_file(
    import_path: &str,
    current_rs: &Path,
    workspace_root: &Path,
    vbufs: &VirtualBufferMap,
) -> Option<PathBuf> {
    let segs: Vec<&str> = import_path.split("::").map(str::trim).collect();
    if segs.len() < 2 {
        return None;
    }
    let dir = current_rs.parent()?;
    let module_segs = &segs[1..segs.len() - 1];
    let candidate = match segs.first().copied() {
        Some("crate") => {
            let crate_root = find_enclosing_crate_root(dir, workspace_root)?;
            build_module_rs_path(crate_root.join("src"), module_segs)
        }
        Some("super") => {
            let parent = dir.parent()?;
            build_module_rs_path(parent.to_path_buf(), module_segs)
        }
        Some("self") => build_module_rs_path(dir.to_path_buf(), module_segs),
        _ => None,
    }?;
    (candidate.is_file() || vbufs.contains_key(&normalize_path_key(&candidate)))
        .then_some(candidate)
}

fn build_module_rs_path(mut base: PathBuf, segs: &[&str]) -> Option<PathBuf> {
    if segs.is_empty() {
        let lib = base.join("lib.rs");
        return lib.is_file().then_some(lib);
    }
    for seg in segs {
        base.push(seg);
    }
    base.set_extension("rs");
    Some(base)
}
