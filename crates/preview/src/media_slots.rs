//! Preview IR binding helpers for `<img>`, `<a href>`, and compiled `<svg>` elements.

use crate::eval::eval_interpolated_parts;
use crate::slots::interpolated::bind_interpolated;
use krui_compiler::{CompiledNode, CompiledTextPart};
use krui_core::{NodeId, RegistryRef, ViewTree};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

thread_local! {
    static PREVIEW_DOC_BASE_DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

struct BaseDirGuard(Option<PathBuf>);

impl Drop for BaseDirGuard {
    fn drop(&mut self) {
        let prev = self.0.take();
        PREVIEW_DOC_BASE_DIR.with(|slot| *slot.borrow_mut() = prev);
    }
}

/// Returns the active `.krui` document base directory during preview mounting, if any.
pub(crate) fn current_preview_doc_base_dir() -> Option<PathBuf> {
    PREVIEW_DOC_BASE_DIR.with(|slot| slot.borrow().clone())
}

/// Runs `f` with the current compiled `.krui` document's parent directory active for asset paths.
pub(crate) fn with_preview_doc_base_dir<R>(dir: Option<&Path>, f: impl FnOnce() -> R) -> R {
    let next = dir.map(Path::to_path_buf);
    let prev = PREVIEW_DOC_BASE_DIR.with(|slot| std::mem::replace(&mut *slot.borrow_mut(), next));
    let _guard = BaseDirGuard(prev);
    f()
}

/// Binds `<img>`, `<a href>`, and `<svg>` media slots onto `node_id` in preview mode.
pub(crate) fn bind_media_slots(
    tree: &mut ViewTree,
    node_id: NodeId,
    node: &CompiledNode,
    registry: &RegistryRef,
) {
    bind_img_src_slot(tree, node_id, node, registry);
    bind_interpolated(
        tree,
        node_id,
        &node.link_href,
        registry,
        |t, id, href| t.set_link_href(id, href),
        |t, id, f| t.bind_dynamic_link_href(id, f),
    );
    if let Some(svg) = &node.svg_data {
        tree.set_node_svg_template(node_id, svg.to_template());
    }
    bind_svg_src_slot(tree, node_id, node, registry);
}

fn bind_svg_src_slot(
    tree: &mut ViewTree,
    node_id: NodeId,
    node: &CompiledNode,
    registry: &RegistryRef,
) {
    if node.svg_src.is_empty() {
        return;
    }
    let base_dir = PREVIEW_DOC_BASE_DIR.with(|slot| slot.borrow().clone());
    let has_dyn = node
        .svg_src
        .iter()
        .any(|p| matches!(p, CompiledTextPart::Dynamic { .. }));
    if !has_dyn {
        let mut combined = String::new();
        for part in &node.svg_src {
            if let CompiledTextPart::Static(s) = part {
                combined.push_str(s);
            }
        }
        let trimmed = combined.trim();
        if krui_ui_types::is_remote_url(trimmed) || krui_ui_types::is_data_uri(trimmed) {
            tree.set_node_svg_src(node_id, trimmed);
            return;
        }
        let resolved = resolve_preview_svg_path(trimmed, base_dir.as_deref());
        if let Ok(svg_xml) = std::fs::read_to_string(&resolved) {
            if let Ok(tpl) = krui_ui_types::parse_svg_markup_to_template(&svg_xml) {
                tree.set_node_svg_template(node_id, tpl);
                return;
            }
        }
        tree.set_node_svg_src(node_id, trimmed);
        return;
    }
    let parts = node.svg_src.clone();
    let reg = registry.clone();
    match base_dir {
        Some(dir) => {
            tree.bind_dynamic_svg_src_in_dir(node_id, dir, move || {
                eval_interpolated_parts(&parts, reg.as_ref(), false)
            });
        }
        None => {
            tree.bind_dynamic_svg_src(node_id, move || {
                eval_interpolated_parts(&parts, reg.as_ref(), false)
            });
        }
    }
}

fn resolve_preview_svg_path(raw: &str, base_dir: Option<&Path>) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    if let Some(dir) = base_dir {
        for anc in dir.ancestors().take(4) {
            let candidate = anc.join(p);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    resolve_preview_asset_path(raw, base_dir)
}

fn bind_img_src_slot(
    tree: &mut ViewTree,
    node_id: NodeId,
    node: &CompiledNode,
    registry: &RegistryRef,
) {
    if node.img_src.is_empty() {
        return;
    }
    let base_dir = PREVIEW_DOC_BASE_DIR.with(|slot| slot.borrow().clone());
    let has_dyn = node
        .img_src
        .iter()
        .any(|p| matches!(p, CompiledTextPart::Dynamic { .. }));
    if !has_dyn {
        let mut combined = String::new();
        for part in &node.img_src {
            if let CompiledTextPart::Static(s) = part {
                combined.push_str(s);
            }
        }
        let trimmed = combined.trim();
        let path = resolve_preview_asset_path(trimmed, base_dir.as_deref());
        let _ = tree.set_node_image_file(node_id, path);
        return;
    }
    let parts = node.img_src.clone();
    let reg = registry.clone();
    match base_dir {
        Some(dir) => {
            tree.bind_dynamic_image_src_in_dir(node_id, dir, move || {
                eval_interpolated_parts(&parts, reg.as_ref(), false)
            });
        }
        None => {
            tree.bind_dynamic_image_src(node_id, move || {
                eval_interpolated_parts(&parts, reg.as_ref(), false)
            });
        }
    }
}

pub(crate) fn resolve_preview_asset_path(raw: &str, base_dir: Option<&Path>) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    if let Some(dir) = base_dir {
        let candidate = dir.join(p);
        if candidate.is_file() {
            return candidate;
        }
    }
    if let Some(manifest) = std::env::var_os("CARGO_MANIFEST_DIR") {
        let candidate = PathBuf::from(manifest).join(p);
        if candidate.is_file() {
            return candidate;
        }
    }
    if let Some(dir) = base_dir {
        return dir.join(p);
    }
    p.to_path_buf()
}
