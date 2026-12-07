//! Preview inspector metadata & live `Registry` introspection helpers.
//!
//! Exposes field schemas (`FieldMeta`), invokable actions (`ActionMeta`), live field mutation,
//! action invocation, and source/binding metadata from compiled `.krui` IR (`CompiledDocument`).

use crate::StructuralPathKey;
use krui_compiler::{CompiledDocument, CompiledNode, CompiledNodeKind, SourceSpan};
use krui_core::registry::{ActionMeta, FieldMeta, FieldRole, FieldValueKind};
use krui_core::{CallError, Registry, Value};
use std::collections::HashSet;

const MAX_REGISTRY_DEPTH: usize = 8;

/// Structural inspector metadata extracted from a [`CompiledNode`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectorNodeMeta {
    /// Structural template path key (`for_key = None`) matching mounted `ViewTree` nodes.
    pub path_key: String,
    /// HTML tag, `"#if"`, `"#for"`, or Rust component name (`"SuperCard"`).
    pub tag: String,
    /// Optional HTML `id` attribute.
    pub element_id: Option<String>,
    /// 1-based source line in the originating `.krui` document (`0` for virtual nodes).
    pub source_line: u32,
    /// 1-based source column in the originating `.krui` document (`0` for virtual nodes).
    pub source_column: u32,
    /// 1-based closing line covering `</tag>` or `/>` (`0` if unknown).
    pub end_line: u32,
    /// 1-based exclusive closing UTF-16 column after `>` (`0` if unknown).
    pub end_column: u32,
    /// Normalized originating `.krui` file path, when known.
    pub source_file: Option<String>,
    /// Caller `.krui` tag span when expanded from a `<Component />` invocation.
    pub call_site: Option<SourceSpan>,
    /// Enclosing component scope (`Some("SuperCard")`) if expanded/invoked inside a component.
    pub component_scope: Option<String>,
    /// Unique reactive binding paths referenced by this node's attributes, text, events, or props.
    pub binding_paths: Vec<String>,
    /// Child node metadata tree.
    pub children: Vec<InspectorNodeMeta>,
}

/// Collects all field descriptors exposed by `registry`, expanding nested `Value::Record`
/// entries into dotted paths (e.g. `"state.title"`).
pub fn inspect_registry_fields(registry: &dyn Registry) -> Vec<FieldMeta> {
    let mut out = Vec::new();
    collect_fields_recursive(registry, "", 0, &mut out);
    out
}

fn collect_fields_recursive(
    registry: &dyn Registry,
    prefix: &str,
    depth: usize,
    out: &mut Vec<FieldMeta>,
) {
    if depth >= MAX_REGISTRY_DEPTH {
        return;
    }
    for mut meta in registry.list_fields() {
        let local_name = meta.name.clone();
        let full_name = if prefix.is_empty() {
            local_name.clone()
        } else {
            format!("{prefix}.{local_name}")
        };
        let is_nested = meta.role == FieldRole::Nested || meta.value_kind == FieldValueKind::Record;
        meta.name = full_name.clone();
        out.push(meta);
        if is_nested {
            if let Some(Value::Record(sub)) = registry.get(&local_name) {
                collect_fields_recursive(sub.as_ref(), &full_name, depth + 1, out);
            }
        }
    }
}

/// Collects all invokable actions exposed by `registry` (including nested `Value::Record`
/// actions prefixed by their field path).
pub fn inspect_registry_actions(registry: &dyn Registry) -> Vec<ActionMeta> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    collect_actions_recursive(registry, "", 0, &mut seen, &mut out);
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn collect_actions_recursive(
    registry: &dyn Registry,
    prefix: &str,
    depth: usize,
    seen: &mut HashSet<String>,
    out: &mut Vec<ActionMeta>,
) {
    if depth >= MAX_REGISTRY_DEPTH {
        return;
    }
    for mut act in registry.list_actions() {
        let full_name = if prefix.is_empty() {
            act.name.clone()
        } else {
            format!("{prefix}.{}", act.name)
        };
        if seen.insert(full_name.clone()) {
            act.name = full_name;
            out.push(act);
        }
    }
    for field in registry.list_fields() {
        if field.role != FieldRole::Nested && field.value_kind != FieldValueKind::Record {
            continue;
        }
        let next_prefix = if prefix.is_empty() {
            field.name.clone()
        } else {
            format!("{prefix}.{}", field.name)
        };
        if let Some(Value::Record(sub)) = registry.get(&field.name) {
            collect_actions_recursive(sub.as_ref(), &next_prefix, depth + 1, seen, out);
        }
    }
}

/// Writes a live inspector value into a writable reactive `Signal` addressed by `path`.
pub fn mutate_registry_field(
    registry: &dyn Registry,
    path: &str,
    value: Value,
) -> Result<(), CallError> {
    registry.set_field_value(path, value)
}

/// Invokes a named action (`Callback` or zero-arg/arg-passing method) on `registry`.
pub fn invoke_registry_action(
    registry: &dyn Registry,
    name: &str,
    args: &[Value],
) -> Result<Value, CallError> {
    registry.call(name, args)
}

/// Extracts node source locations, component scopes, and binding paths from `doc`.
pub fn collect_document_node_metadata(doc: &CompiledDocument) -> Vec<InspectorNodeMeta> {
    doc.roots
        .iter()
        .enumerate()
        .map(|(idx, node)| collect_node_meta(node, "root", idx))
        .collect()
}

fn template_path_key(
    parent_path: &str,
    tag: &str,
    element_id: Option<&str>,
    sibling_index: usize,
) -> String {
    StructuralPathKey {
        parent_path,
        tag,
        element_id,
        for_key: None,
        sibling_index,
    }
    .to_path_string()
}

fn collect_meta_children(nodes: &[CompiledNode], parent_path: &str) -> Vec<InspectorNodeMeta> {
    nodes
        .iter()
        .enumerate()
        .map(|(idx, ch)| collect_node_meta(ch, parent_path, idx))
        .collect()
}

fn collect_node_meta(
    node: &CompiledNode,
    parent_path: &str,
    sibling_index: usize,
) -> InspectorNodeMeta {
    let eid = node.id.as_deref();
    let (path_key, tag, component_scope, children) = match &node.kind {
        CompiledNodeKind::If(cif) => {
            let pk = template_path_key(parent_path, "#if", None, sibling_index);
            let mut ch_out = Vec::new();
            for (br_idx, br) in cif.branches.iter().enumerate() {
                ch_out.extend(collect_meta_children(
                    &br.children,
                    &format!("{pk}/branch[{br_idx}]"),
                ));
            }
            (pk, "#if".to_string(), node.component_scope.clone(), ch_out)
        }
        CompiledNodeKind::For(cfor) => {
            let pk = template_path_key(parent_path, "#for", None, sibling_index);
            let mut ch_out = collect_meta_children(&cfor.body, &pk);
            ch_out.extend(collect_meta_children(
                &cfor.empty_body,
                &format!("{pk}/empty"),
            ));
            (pk, "#for".to_string(), node.component_scope.clone(), ch_out)
        }
        CompiledNodeKind::ComponentCall(call) => {
            let pk = template_path_key(parent_path, &call.name, eid, sibling_index);
            let ch_out = collect_meta_children(&call.children, &pk);
            let scope = node
                .component_scope
                .clone()
                .or_else(|| Some(call.name.clone()));
            (pk, call.name.clone(), scope, ch_out)
        }
        CompiledNodeKind::Element => {
            let pk = template_path_key(parent_path, node.tag.as_str(), eid, sibling_index);
            let tag_name = node
                .custom_tag
                .clone()
                .unwrap_or_else(|| node.tag.as_str().to_string());
            let ch_out = collect_meta_children(&node.children, &pk);
            (pk, tag_name, node.component_scope.clone(), ch_out)
        }
    };
    InspectorNodeMeta {
        path_key,
        tag,
        element_id: node.id.clone(),
        source_line: node.source_line,
        source_column: node.source_column,
        end_line: node.end_line,
        end_column: node.end_column,
        source_file: node.source_file.clone(),
        call_site: node.call_site.clone(),
        component_scope,
        binding_paths: node.collect_binding_paths(),
        children,
    }
}
