//! Component root/child template loading, caching, default seeding, and markup change hashing.

use super::styles::{CrateStyleDiscovery, discover_crate_styles, record_markup_hash};
use crate::component_contract::{ComponentContract, build_component_contract};
use crate::eval_state::{PreviewStateStore, PreviewValue};
use crate::panel_wire::PreviewDiagnostic;
use crate::workspace_index::{
    SeedLiteral, SiblingRsMeta, VirtualBufferMap, find_workspace_root, normalize_path_key,
    parse_sibling_rs_meta, read_with_virtual, resolve_component_files, resolve_component_template,
};
use krui_htmlx_parser::{ParsedTemplate, parse_htmlx_standalone};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

pub(super) type CachedTemplate = (ParsedTemplate, SiblingRsMeta, PathBuf, String);

pub(crate) struct RootMountInputs {
    pub(crate) workspace_root: PathBuf,
    pub(crate) htmlx_path: PathBuf,
    pub(crate) rs_path: Option<PathBuf>,
    pub(crate) scope_tag: String,
    pub(crate) htmlx_src: String,
    pub(crate) parsed: ParsedTemplate,
    pub(crate) rs_meta: SiblingRsMeta,
    pub(crate) contract: ComponentContract,
    pub(crate) crate_disc: CrateStyleDiscovery,
    pub(crate) store: PreviewStateStore,
}

pub(super) struct ComponentLoadCtx<'a> {
    pub(super) workspace_root: &'a Path,
    pub(super) vbufs: &'a VirtualBufferMap,
    pub(super) tracked_files: &'a mut BTreeSet<PathBuf>,
    pub(super) template_cache: &'a mut HashMap<String, CachedTemplate>,
    pub(super) markup_sources: &'a mut BTreeMap<String, u64>,
}

pub(crate) fn load_root_inputs(
    target_htmlx: &Path,
    vbufs: &VirtualBufferMap,
    state_override: Option<&PreviewStateStore>,
) -> Result<RootMountInputs, PreviewDiagnostic> {
    let workspace_root = find_workspace_root(target_htmlx);
    let root_files = resolve_component_files(target_htmlx, vbufs);
    let htmlx_src =
        read_with_virtual(&root_files.htmlx_path, vbufs).map_err(|message| PreviewDiagnostic {
            file: root_files.htmlx_path.to_string_lossy().to_string(),
            line: 1,
            column: 1,
            message,
        })?;
    let parsed = parse_htmlx_standalone(&htmlx_src).map_err(|err| PreviewDiagnostic {
        file: root_files.htmlx_path.to_string_lossy().to_string(),
        line: err.span.line,
        column: err.span.column,
        message: err.message,
    })?;
    let (rs_src, rs_meta) = match root_files.rs_path.as_deref() {
        Some(p) => {
            let s = read_with_virtual(p, vbufs).ok();
            let m = s.as_deref().map(parse_sibling_rs_meta).unwrap_or_default();
            (s, m)
        }
        None => (None, SiblingRsMeta::default()),
    };
    let contract = build_component_contract(&crate::component_contract::ContractBuildInput {
        kebab_tag: &root_files.scope_tag,
        htmlx_path: &root_files.htmlx_path,
        rs_path: root_files.rs_path.as_deref(),
        meta: &rs_meta,
        declared_slots: &parsed.declared_slots,
        htmlx_src: Some(&htmlx_src),
        rs_src: rs_src.as_deref(),
        workspace_root: &workspace_root,
    });
    let crate_disc = discover_crate_styles(&root_files.htmlx_path, &workspace_root, vbufs);
    let store = state_override.cloned().unwrap_or_else(|| {
        PreviewStateStore::seed_with_contract(&parsed, &rs_meta, rs_src.as_deref(), Some(&contract))
    });
    Ok(RootMountInputs {
        workspace_root,
        htmlx_path: root_files.htmlx_path,
        rs_path: root_files.rs_path,
        scope_tag: root_files.scope_tag,
        htmlx_src,
        parsed,
        rs_meta,
        contract,
        crate_disc,
        store,
    })
}

pub(super) fn seed_missing_defaults(
    props: &mut BTreeMap<String, PreviewValue>,
    rs_meta: &SiblingRsMeta,
) {
    for (path, lit) in &rs_meta.scalar_defaults {
        let val = match lit {
            SeedLiteral::Bool(b) => PreviewValue::Bool(*b),
            SeedLiteral::Int(i) => PreviewValue::Int(*i),
            SeedLiteral::Float(f) => PreviewValue::Float(*f),
            SeedLiteral::Str(s) => PreviewValue::Str(s.clone()),
        };
        let segs: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
        let Some((first, rest)) = segs.split_first() else {
            continue;
        };
        if rest.is_empty() {
            props.entry((*first).to_string()).or_insert(val);
            continue;
        }
        let mut cur = props
            .entry((*first).to_string())
            .or_insert_with(|| PreviewValue::Object(BTreeMap::new()));
        for (idx, seg) in rest.iter().enumerate() {
            let PreviewValue::Object(map) = cur else {
                break;
            };
            if idx + 1 == rest.len() {
                map.entry((*seg).to_string()).or_insert(val);
                break;
            }
            cur = map
                .entry((*seg).to_string())
                .or_insert_with(|| PreviewValue::Object(BTreeMap::new()));
        }
    }
}

pub(super) fn load_cached_component(
    ctx: &mut ComponentLoadCtx<'_>,
    caller_file: &Path,
    kebab_tag: &str,
    caller_meta: &SiblingRsMeta,
) -> Result<Option<CachedTemplate>, PreviewDiagnostic> {
    let cache_key = format!("{}::{kebab_tag}", normalize_path_key(caller_file));
    if let Some(cached) = ctx.template_cache.get(&cache_key) {
        return Ok(Some(cached.clone()));
    }
    let Some(files) = resolve_component_template(
        caller_file,
        kebab_tag,
        ctx.workspace_root,
        caller_meta,
        ctx.vbufs,
    ) else {
        return Ok(None);
    };
    ctx.tracked_files.insert(files.htmlx_path.clone());
    if let Some(rs_p) = &files.rs_path {
        ctx.tracked_files.insert(rs_p.clone());
    }
    let file_str = files.htmlx_path.to_string_lossy().to_string();
    let src =
        read_with_virtual(&files.htmlx_path, ctx.vbufs).map_err(|message| PreviewDiagnostic {
            file: file_str.clone(),
            line: 1,
            column: 1,
            message,
        })?;
    let parsed = parse_htmlx_standalone(&src).map_err(|err| PreviewDiagnostic {
        file: file_str,
        line: err.span.line,
        column: err.span.column,
        message: err.message,
    })?;
    let rs_meta = files
        .rs_path
        .as_deref()
        .and_then(|p| read_with_virtual(p, ctx.vbufs).ok())
        .map(|s| parse_sibling_rs_meta(&s))
        .unwrap_or_default();
    record_markup_hash(ctx.markup_sources, &files.htmlx_path, &src);
    let entry = (parsed, rs_meta, files.htmlx_path, files.scope_tag);
    ctx.template_cache.insert(cache_key, entry.clone());
    Ok(Some(entry))
}

/// Returns `true` when every tracked `.htmlx` file matches `expected_hash`.
pub(crate) fn markup_is_unchanged(
    tracked_files: &[PathBuf],
    expected_hash: u64,
    vbufs: &VirtualBufferMap,
) -> bool {
    let mut sources = BTreeMap::new();
    for path in tracked_files {
        if !path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("htmlx"))
        {
            continue;
        }
        let Ok(src) = read_with_virtual(path, vbufs) else {
            return false;
        };
        let mut fh = std::collections::hash_map::DefaultHasher::new();
        src.hash(&mut fh);
        sources.insert(normalize_path_key(path), fh.finish());
    }
    if sources.is_empty() {
        return false;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for (k, v) in &sources {
        k.hash(&mut h);
        v.hash(&mut h);
    }
    h.finish() == expected_hash
}
