//! Component file discovery, nesting guard, raw node counting, and CSS scoping helpers.

use crate::html::{AttrSyntax, RawHtmlNode};
use crate::source_loader::{
    lookup_virtual_buffer, read_text_with_virtual, resolve_path_with_virtual, VirtualBufferMap,
};
use crate::CompileError;
use std::path::{Path, PathBuf};

pub(super) const MAX_COMPONENT_EXPANSION_DEPTH: usize = 64;

pub(super) fn validate_component_nesting(
    caller_source: &str,
    tag_offset: usize,
    name: &str,
    active_stack: &[String],
) -> Result<(), CompileError> {
    if active_stack.iter().any(|s| s == name) {
        let mut chain = active_stack.join(" -> ");
        chain.push_str(" -> ");
        chain.push_str(name);
        return Err(CompileError::at_offset(
            caller_source,
            tag_offset,
            format!("Recursive component cycle detected: `{chain}`"),
        ));
    }
    if active_stack.len() >= MAX_COMPONENT_EXPANSION_DEPTH {
        return Err(CompileError::at_offset(
            caller_source,
            tag_offset,
            format!("Component nesting exceeded maximum depth of {MAX_COMPONENT_EXPANSION_DEPTH}"),
        ));
    }
    Ok(())
}

pub(super) fn count_raw_nodes_bounded(nodes: &[RawHtmlNode], limit: usize) -> usize {
    let mut stack: Vec<&RawHtmlNode> = nodes.iter().collect();
    let mut count = 0_usize;
    while let Some(node) = stack.pop() {
        count += 1;
        if count > limit {
            return count;
        }
        match node {
            RawHtmlNode::Element { children, .. } | RawHtmlNode::Component { children, .. } => {
                stack.extend(children.iter())
            }
            RawHtmlNode::Slot { fallback, .. } => stack.extend(fallback.iter()),
            RawHtmlNode::If { branches, .. } => {
                for br in branches {
                    stack.extend(br.children.iter());
                }
            }
            RawHtmlNode::For {
                body, empty_body, ..
            } => {
                stack.extend(body.iter());
                stack.extend(empty_body.iter());
            }
            RawHtmlNode::TextRun { .. } => {}
        }
    }
    count
}

pub(super) fn stamp_component_scope_on_nodes(nodes: &mut [RawHtmlNode], scope: &str) {
    for node in nodes {
        match node {
            RawHtmlNode::Element {
                attributes,
                children,
                ..
            } => {
                if let Some((_, val, _, _)) = attributes
                    .iter_mut()
                    .find(|(k, _, _, _)| k.eq_ignore_ascii_case("data-krui-scope"))
                {
                    if !val.split_whitespace().any(|t| t == scope) {
                        val.push(' ');
                        val.push_str(scope);
                    }
                } else {
                    attributes.push((
                        "data-krui-scope".to_string(),
                        scope.to_string(),
                        AttrSyntax::Quoted,
                        0,
                    ));
                }
                stamp_component_scope_on_nodes(children, scope);
            }
            RawHtmlNode::If { branches, .. } => {
                for br in branches {
                    stamp_component_scope_on_nodes(&mut br.children, scope);
                }
            }
            RawHtmlNode::For {
                body, empty_body, ..
            } => {
                stamp_component_scope_on_nodes(body, scope);
                stamp_component_scope_on_nodes(empty_body, scope);
            }
            RawHtmlNode::Component { .. }
            | RawHtmlNode::Slot { .. }
            | RawHtmlNode::TextRun { .. } => {}
        }
    }
}

pub(super) fn read_component_source(
    caller_source: &str,
    tag_offset: usize,
    comp_path: &Path,
    virtual_buffers: Option<&VirtualBufferMap>,
) -> Result<(PathBuf, String), CompileError> {
    let canonical = resolve_path_with_virtual(comp_path, virtual_buffers).map_err(|e| {
        CompileError::at_offset(
            caller_source,
            tag_offset,
            format!("Failed to resolve component `{}`: {e}", comp_path.display()),
        )
    })?;
    let comp_src = read_text_with_virtual(&canonical, virtual_buffers).map_err(|e| {
        CompileError::at_offset(
            caller_source,
            tag_offset,
            format!("Failed to read component `{}`: {e}", canonical.display()),
        )
    })?;
    Ok((canonical, comp_src))
}

pub(super) fn component_file_exists(
    path: &Path,
    virtual_buffers: Option<&VirtualBufferMap>,
) -> bool {
    path.is_file() || lookup_virtual_buffer(virtual_buffers, path).is_some()
}

pub(super) fn find_external_component_file(
    name: &str,
    cur_dir: Option<&Path>,
    root_dir: Option<&Path>,
    virtual_buffers: Option<&VirtualBufferMap>,
) -> Option<PathBuf> {
    let filename = format!("{name}.krui");
    let mut dirs: Vec<&Path> = Vec::with_capacity(4);
    for dir in [cur_dir, root_dir].into_iter().flatten() {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
        let is_sub = dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| matches!(n, "components" | "icons" | "pages"));
        if is_sub {
            if let Some(parent) = dir.parent() {
                if !dirs.contains(&parent) {
                    dirs.push(parent);
                }
            }
        }
    }
    for dir in dirs {
        let direct = dir.join(&filename);
        if component_file_exists(&direct, virtual_buffers) {
            return Some(direct);
        }
        for sub_name in ["components", "icons"] {
            let sub = dir.join(sub_name).join(&filename);
            if component_file_exists(&sub, virtual_buffers) {
                return Some(sub);
            }
        }
    }
    None
}
